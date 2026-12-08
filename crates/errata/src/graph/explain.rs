//! "Why is this error documented?": one call chain from a function to a raise site of each of its errors.
//!
//! Only computed on request ([`crate::why`]): the scan then keeps the provenance of direct errors, which a
//! normal scan does not. The chain is a breadth-first search over call edges whose callee's set contains the
//! error and whose mask lets it through, so it is a shortest explanation, not the only one.

use std::collections::VecDeque;

use rustc_hash::FxHashMap;

use crate::emit;
use crate::graph::Graph;
use crate::graph::propagate::Rows;
use crate::model::ErrorEntry;
use crate::patterns::Pattern;
use crate::pipeline::Budget;
use crate::resolve::Resolver;
use crate::resolve::classes::{self, ErrorTable};
use crate::scan::facts::NONE;

/// What to explain.
#[derive(Debug, Clone, Default)]
pub struct Query {
    /// `"<module>:<qualname>"`, as in the map.
    pub function: String,
    /// Restrict to errors matching this pattern (spec 4.8 grammar); `None` explains every error.
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct Explanation {
    /// The function is in the map (it has at least one error).
    pub found: bool,
    /// The error pattern could not be parsed.
    pub invalid_pattern: bool,
    pub chains: Vec<Chain>,
}

#[derive(Debug, Clone)]
pub struct Chain {
    pub error: ErrorEntry,
    /// From the queried function to the raise site.
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    /// Map key of the function, or its qualname with the context class for internal nodes.
    pub function: String,
    /// File of the function, relative to the project root.
    pub path: String,
    /// The call to the next step, or the raise site on the last step.
    pub line: u32,
    pub kind: StepKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StepKind {
    Call,
    Raise,
    /// The error is an argument passed for a parameter the callee raises.
    RaisingArgument {
        callee: String,
    },
}

fn label(resolver: &Resolver<'_>, graph: &Graph, node: u32) -> String {
    if let Some(key) = emit::node_key(resolver, graph, node) {
        return key;
    }
    let entry = graph.nodes[node as usize];
    let program = resolver.program;
    let module = resolver.strings.get(program.files[program.func_file(entry.func) as usize].module);
    let qualname = resolver.strings.get(program.func(entry.func).qualname);
    if entry.ctx == NONE {
        format!("{module}:{qualname}")
    } else {
        format!("{module}:{qualname} (as {})", resolver.strings.get(program.class(entry.ctx).qualname))
    }
}

fn func_label(resolver: &Resolver<'_>, func: u32) -> String {
    let program = resolver.program;
    let module = resolver.strings.get(program.files[program.func_file(func) as usize].module);
    format!("{module}:{}", resolver.strings.get(program.func(func).qualname))
}

/// One chain per error of `query.function`. `None` when the budget ran out.
#[allow(clippy::too_many_arguments)] // The solved analysis, piece by piece; bundling them would only rename them.
pub(crate) fn explain(
    resolver: &Resolver<'_>,
    table: &ErrorTable,
    graph: &Graph,
    rows: &Rows,
    mask_bits: &[u64],
    ignore: &[u64],
    query: &Query,
    budget: &Budget,
) -> Option<Explanation> {
    let mut explanation = Explanation::default();
    let pattern = if let Some(text) = &query.error {
        let Some(pattern) = Pattern::parse(text) else {
            explanation.invalid_pattern = true;
            return Some(explanation);
        };
        Some(pattern)
    } else {
        None
    };
    let mut start = None;
    for node in 0..graph.nodes.len() as u32 {
        if budget.expired() {
            return None;
        }
        if emit::node_key(resolver, graph, node).as_deref() == Some(&query.function) {
            start = Some(node);
            break;
        }
    }
    let Some(start) = start else {
        return Some(explanation);
    };
    let words = rows.words;
    let ignored = |error: u32| ignore.get(error as usize / 64).is_some_and(|word| word & (1 << (error % 64)) != 0);
    let errors: Vec<u32> = (0..table.errors.len() as u32)
        .filter(|&error| rows.contains(start, error) && !ignored(error))
        .filter(|&error| {
            pattern.as_ref().is_none_or(|pattern| classes::pattern_matches(resolver, table, error, pattern))
        })
        .collect();
    explanation.found = (0..table.errors.len() as u32).any(|error| rows.contains(start, error) && !ignored(error));
    let mut adjacency: Vec<Vec<usize>> = vec![Vec::new(); graph.nodes.len()];
    for (index, edge) in graph.edges.iter().enumerate() {
        adjacency[edge.from as usize].push(index);
    }
    let masked = |mask: u32, error: u32| {
        mask_bits.get(mask as usize * words + error as usize / 64).is_some_and(|word| word & (1 << (error % 64)) != 0)
    };
    let sources = graph.sources.as_deref().unwrap_or(&[]);
    for error in errors {
        let mut previous: FxHashMap<u32, (u32, u32)> = FxHashMap::default();
        let mut queue = VecDeque::from([start]);
        previous.insert(start, (NONE, 0));
        let mut found = None;
        while let Some(node) = queue.pop_front() {
            if budget.expired() {
                return None;
            }
            if let Some(source) =
                sources.get(node as usize).and_then(|list| list.iter().find(|source| source.error == error))
            {
                found = Some((node, *source));
                break;
            }
            for &edge in &adjacency[node as usize] {
                let edge = graph.edges[edge];
                if rows.contains(edge.to, error) && !masked(edge.mask, error) && !previous.contains_key(&edge.to) {
                    previous.insert(edge.to, (node, edge.line));
                    queue.push_back(edge.to);
                }
            }
        }
        let Some((last, source)) = found else { continue };
        let program = resolver.program;
        let path_of = |node: u32| program.paths[program.func_file(graph.nodes[node as usize].func) as usize].clone();
        let kind = if source.via_parameter_of == NONE {
            StepKind::Raise
        } else {
            StepKind::RaisingArgument { callee: func_label(resolver, source.via_parameter_of) }
        };
        let mut steps =
            vec![Step { function: label(resolver, graph, last), path: path_of(last), line: source.line, kind }];
        let mut node = last;
        while let Some(&(parent, line)) = previous.get(&node) {
            if parent == NONE {
                break;
            }
            steps.push(Step {
                function: label(resolver, graph, parent),
                path: path_of(parent),
                line,
                kind: StepKind::Call,
            });
            node = parent;
        }
        steps.reverse();
        if let Some(entry) = emit::error_entry(resolver, table, error) {
            explanation.chains.push(Chain { error: entry, steps });
        }
    }
    explanation.chains.sort_by(|left, right| left.error.cmp(&right.error));
    Some(explanation)
}
