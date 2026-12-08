//! Least fixed point of `errors(f) = pragma_f(direct(f) ∪ ⋃ mask_e(errors(g)))` (spec 4.9).
//!
//! Strongly connected components are found with an iterative Tarjan (no recursion: call chains can be long), and
//! Tarjan completes components in reverse topological order, so each component is solved exactly once, after
//! everything it calls. Error sets are rows of `words` `u64`s in one contiguous block; inside a component the
//! members are swept until nothing changes (masks and pragmas can give members different sets, so a component
//! cannot share one row).

use crate::graph::Graph;
use crate::pipeline::Budget;
use crate::scan::facts::NONE;

/// Error-set rows, `words` per node.
#[derive(Debug, Default)]
pub(crate) struct Rows {
    pub(crate) words: usize,
    pub(crate) bits: Vec<u64>,
}

impl Rows {
    pub(crate) fn row(&self, node: u32) -> &[u64] {
        let start = node as usize * self.words;
        self.bits.get(start..start + self.words).unwrap_or(&[])
    }

    pub(crate) fn contains(&self, node: u32, error: u32) -> bool {
        self.row(node).get(error as usize / 64).is_some_and(|word| word & (1 << (error % 64)) != 0)
    }
}

/// Solve the graph. `mask_bits` holds one row per interned mask. `None` when the budget ran out.
pub(crate) fn solve(graph: &Graph, words: usize, mask_bits: &[u64], budget: &Budget) -> Option<Rows> {
    let count = graph.nodes.len();
    let mut rows = Rows { words, bits: vec![0; count * words] };
    if words == 0 || count == 0 {
        return Some(rows);
    }
    for (node, direct) in graph.direct.iter().enumerate() {
        for &error in direct {
            rows.bits[node * words + error as usize / 64] |= 1 << (error % 64);
        }
    }

    // Compressed adjacency, edges grouped by source.
    let mut offsets = vec![0u32; count + 1];
    for edge in &graph.edges {
        offsets[edge.from as usize + 1] += 1;
    }
    for index in 0..count {
        offsets[index + 1] += offsets[index];
    }
    let mut targets = vec![(0u32, 0u32); graph.edges.len()];
    let mut fill = offsets.clone();
    for edge in &graph.edges {
        let slot = &mut fill[edge.from as usize];
        targets[*slot as usize] = (edge.to, edge.mask);
        *slot += 1;
    }
    let direct_rows = rows.bits.clone();
    let mut scratch = vec![0u64; words];

    let mut solve_node = |node: usize, rows: &mut Rows| -> bool {
        scratch.copy_from_slice(&direct_rows[node * words..(node + 1) * words]);
        for &(to, mask) in &targets[offsets[node] as usize..offsets[node + 1] as usize] {
            let source = &rows.bits[to as usize * words..(to as usize + 1) * words];
            let mask_row = &mask_bits[mask as usize * words..(mask as usize + 1) * words];
            for word in 0..words {
                scratch[word] |= source[word] & !mask_row[word];
            }
        }
        let pragma = graph.pragma[node] as usize;
        if pragma != 0 {
            let mask_row = &mask_bits[pragma * words..(pragma + 1) * words];
            for word in 0..words {
                scratch[word] &= !mask_row[word];
            }
        }
        let current = &mut rows.bits[node * words..(node + 1) * words];
        if current == scratch.as_slice() {
            false
        } else {
            current.copy_from_slice(&scratch);
            true
        }
    };

    let mut stopped = false;
    components(count, &offsets, &targets, |component| {
        if stopped || budget.expired() {
            stopped = true;
            return;
        }
        let single = component.len() == 1 && {
            let member = component[0] as usize;
            !targets[offsets[member] as usize..offsets[member + 1] as usize]
                .iter()
                .any(|&(to, _)| to as usize == member)
        };
        if single {
            solve_node(component[0] as usize, &mut rows);
        } else {
            loop {
                let mut changed = false;
                for &member in component {
                    if budget.expired() {
                        stopped = true;
                        return;
                    }
                    changed |= solve_node(member as usize, &mut rows);
                }
                if !changed {
                    break;
                }
            }
        }
    });
    (!stopped).then_some(rows)
}

/// Iterative Tarjan: calls `on_component` for every strongly connected component, callees before callers.
fn components(count: usize, offsets: &[u32], targets: &[(u32, u32)], mut on_component: impl FnMut(&[u32])) {
    let mut index = vec![NONE; count];
    let mut low = vec![0u32; count];
    let mut on_stack = vec![false; count];
    let mut stack: Vec<u32> = Vec::new();
    let mut calls: Vec<(u32, u32)> = Vec::new();
    let mut next_index = 0u32;
    let mut component: Vec<u32> = Vec::new();
    for root in 0..count as u32 {
        if index[root as usize] != NONE {
            continue;
        }
        calls.push((root, offsets[root as usize]));
        index[root as usize] = next_index;
        low[root as usize] = next_index;
        next_index += 1;
        stack.push(root);
        on_stack[root as usize] = true;
        while let Some(&mut (node, ref mut cursor)) = calls.last_mut() {
            if *cursor < offsets[node as usize + 1] {
                let (to, _) = targets[*cursor as usize];
                *cursor += 1;
                if index[to as usize] == NONE {
                    index[to as usize] = next_index;
                    low[to as usize] = next_index;
                    next_index += 1;
                    stack.push(to);
                    on_stack[to as usize] = true;
                    calls.push((to, offsets[to as usize]));
                } else if on_stack[to as usize] {
                    low[node as usize] = low[node as usize].min(index[to as usize]);
                }
                continue;
            }
            calls.pop();
            if let Some(&(parent, _)) = calls.last() {
                low[parent as usize] = low[parent as usize].min(low[node as usize]);
            }
            if low[node as usize] == index[node as usize] {
                component.clear();
                while let Some(member) = stack.pop() {
                    on_stack[member as usize] = false;
                    component.push(member);
                    if member == node {
                        break;
                    }
                }
                on_component(&component);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use smallvec::smallvec;

    use super::*;
    use crate::graph::{Edge, GraphNode, MaskSpec};

    fn graph(nodes: usize, direct: &[(u32, u32)], edges: &[(u32, u32, u32)]) -> Graph {
        let mut graph = Graph {
            nodes: vec![GraphNode { func: 0, ctx: NONE, emit: true }; nodes],
            direct: vec![smallvec![]; nodes],
            pragma: vec![0; nodes],
            masks: vec![MaskSpec::default(), MaskSpec { all: true, ..MaskSpec::default() }],
            ..Graph::default()
        };
        for &(node, error) in direct {
            graph.direct[node as usize].push(error);
        }
        for &(from, to, mask) in edges {
            graph.edges.push(Edge { from, to, mask, line: 0 });
        }
        graph
    }

    #[test]
    fn chains_cycles_and_masks() {
        // 0 → 1 → 2 → 1 (cycle), 2 raises error 0; 3 → 2 through a mask that removes everything.
        let graph = graph(4, &[(2, 0), (0, 70)], &[(0, 1, 0), (1, 2, 0), (2, 1, 0), (3, 2, 1)]);
        let words = 2;
        let masks = vec![0, 0, u64::MAX, u64::MAX];
        let rows = solve(&graph, words, &masks, &Budget::unlimited()).unwrap();
        assert!(rows.contains(0, 0) && rows.contains(0, 70));
        assert!(rows.contains(1, 0) && rows.contains(2, 0));
        assert!(!rows.contains(1, 70));
        assert!(!rows.contains(3, 0));
    }

    #[test]
    fn pragma_masks_a_node() {
        let mut graph = graph(2, &[(1, 3)], &[(0, 1, 0)]);
        graph.pragma[0] = 1;
        let rows = solve(&graph, 1, &[0, u64::MAX], &Budget::unlimited()).unwrap();
        assert!(!rows.contains(0, 3));
        assert!(rows.contains(1, 3));
    }

    #[test]
    fn long_chains_do_not_recurse() {
        let count = 200_000u32;
        let edges: Vec<(u32, u32, u32)> = (0..count - 1).map(|node| (node, node + 1, 0)).collect();
        let graph = graph(count as usize, &[(count - 1, 5)], &edges);
        let rows = solve(&graph, 1, &[0, u64::MAX], &Budget::unlimited()).unwrap();
        assert!(rows.contains(0, 5));
    }
}
