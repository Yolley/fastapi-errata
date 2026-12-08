//! Final map (spec 3): keys, error entries, deterministic order.

use std::collections::BTreeMap;

use crate::graph::Graph;
use crate::model::{ErrorEntry, ErrorMap};
use crate::pipeline::{Budget, Stop};
use crate::resolve::classes::ErrorTable;
use crate::scan::facts::NONE;

/// Cap on (function, error) pairs in the map. Each costs 4 bytes in memory and about 7 in the JSON, so the cap
/// keeps the map under ~50 MiB; real services have tens of thousands. A hierarchy that multiplies methods by
/// subclasses by errors beyond it stops with a `limit` instead of writing a map of hundreds of MiB.
pub(crate) const MAX_PAIRS: u64 = 4_000_000;
use crate::graph::propagate::Rows;
use crate::resolve::Resolver;

/// `"<module>:<qualname>"` of a graph node: the function's own key in its class, or `Sub.method` for a method
/// a subclass exposes. `None` for internal nodes (nested functions analysed in another context).
pub(crate) fn node_key(resolver: &Resolver<'_>, graph: &Graph, node: u32) -> Option<String> {
    let entry = graph.nodes.get(node as usize)?;
    if !entry.emit {
        return None;
    }
    let program = resolver.program;
    let strings = &resolver.strings;
    let func = program.func(entry.func);
    if entry.ctx == program.owner[entry.func as usize] {
        let module = strings.get(program.files[program.func_file(entry.func) as usize].module);
        return Some(format!("{module}:{}", strings.get(func.qualname)));
    }
    let class = program.class(entry.ctx);
    let module = strings.get(program.files[program.class_file(entry.ctx) as usize].module);
    Some(format!("{module}:{}.{}", strings.get(class.qualname), strings.get(func.name)))
}

pub(crate) fn error_entry(resolver: &Resolver<'_>, table: &ErrorTable, error: u32) -> Option<ErrorEntry> {
    let info = table.errors.get(error as usize)?;
    let strings = &resolver.strings;
    let detail = (!info.detail.is_none()).then(|| strings.get(info.detail).to_owned());
    let detail_hint = (!info.detail_hint.is_none()).then(|| strings.get(info.detail_hint).to_owned());
    if info.class == NONE {
        return Some(ErrorEntry {
            status: info.status,
            module: None,
            name: None,
            detail,
            detail_hint: None,
            code: None,
            bases: Vec::new(),
        });
    }
    let program = resolver.program;
    let class_key = |class: u32| {
        let module = strings.get(program.files[program.class_file(class) as usize].module);
        (module.to_owned(), strings.get(program.class(class).qualname).to_owned())
    };
    let (module, name) = class_key(info.class);
    let bases = resolver.lin[info.class as usize]
        .iter()
        .skip(1)
        .map(|&class| {
            let (module, name) = class_key(class);
            format!("{module}:{name}")
        })
        .collect();
    Some(ErrorEntry {
        status: info.status,
        module: Some(module),
        name: Some(name),
        detail,
        detail_hint,
        code: info.code.clone(),
        bases,
    })
}

/// Build the map from solved rows, leaving out errors in `ignore` (a row over the error table).
pub(crate) fn emit(
    resolver: &Resolver<'_>,
    table: &ErrorTable,
    graph: &Graph,
    rows: &Rows,
    ignore: &[u64],
    budget: &Budget,
) -> Result<ErrorMap, Stop> {
    let words = rows.words;
    let mut pairs = 0u64;
    for node in 0..graph.nodes.len() as u32 {
        if budget.expired() {
            return Err(Stop::Timeout);
        }
        if graph.nodes[node as usize].emit {
            let row = rows.row(node);
            pairs +=
                row.iter().zip(ignore).map(|(word, ignored)| u64::from((word & !ignored).count_ones())).sum::<u64>();
        }
    }
    if pairs > MAX_PAIRS {
        return Err(Stop::Limit(format!("the map would list {pairs} function-error pairs (limit {MAX_PAIRS})")));
    }
    let mut functions: BTreeMap<String, Vec<u32>> = BTreeMap::new();
    let mut used = vec![false; table.errors.len()];
    for node in 0..graph.nodes.len() as u32 {
        if budget.expired() {
            return Err(Stop::Timeout);
        }
        let row = rows.row(node);
        if row.iter().zip(ignore).all(|(word, ignored)| word & !ignored == 0) {
            continue;
        }
        let Some(key) = node_key(resolver, graph, node) else { continue };
        let errors = functions.entry(key).or_default();
        for (word, &value) in row.iter().enumerate().take(words) {
            let mut bits = value & !ignore.get(word).copied().unwrap_or(0);
            while bits != 0 {
                let bit = bits.trailing_zeros();
                bits &= bits - 1;
                let error = word as u32 * 64 + bit;
                if (error as usize) < used.len() {
                    used[error as usize] = true;
                    errors.push(error);
                }
            }
        }
    }
    let mut entries: Vec<(ErrorEntry, u32)> = used
        .iter()
        .enumerate()
        .filter(|(_, used)| **used)
        .filter_map(|(error, _)| error_entry(resolver, table, error as u32).map(|entry| (entry, error as u32)))
        .collect();
    entries.sort();
    let mut position = vec![NONE; table.errors.len()];
    for (index, (_, error)) in entries.iter().enumerate() {
        position[*error as usize] = index as u32;
    }
    for errors in functions.values_mut() {
        for error in errors.iter_mut() {
            *error = position[*error as usize];
        }
        errors.retain(|&error| error != NONE);
        errors.sort_unstable();
        errors.dedup();
    }
    functions.retain(|_, errors| !errors.is_empty());
    let mut map = ErrorMap::empty();
    map.errors = entries.into_iter().map(|(entry, _)| entry).collect();
    map.functions = functions;
    Ok(map)
}
