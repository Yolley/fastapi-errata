//! Call graph construction (spec 4.5–4.8).
//!
//! A graph node is a function analysed in one context class (spec 4.6 "context classes"); a method is a node once
//! per class that exposes it. Nodes are created from a worklist: every function in its own class, every
//! inherited method in each subclass, and whatever (function, context) pairs calls reach. Each node gets its
//! direct error set (raise sites and raising-parameter arguments, already filtered by their own masks) and edges
//! to its callees, each carrying the mask of the call site (`try` handlers, `contextlib.suppress`, line pragma).
//! A node's own mask (function pragma, swallowing decorators) applies to everything that leaves it.
//!
//! Construction stops at [`MAX_NODES`] nodes or [`MAX_EDGES`] edges (a `limit`), and when the budget runs out.

pub mod explain;
pub(crate) mod propagate;

mod mask;
mod nodes;
mod params;
mod raises;

use std::rc::Rc;

use rustc_hash::{FxHashMap, FxHashSet};
use smallvec::SmallVec;

use crate::config::Config;
use crate::model::Stats;
use crate::patterns::Pattern;
use crate::pipeline::{Budget, Diagnostics, Stop};
use crate::resolve::Resolver;
use crate::resolve::classes::ErrorTable;
use crate::resolve::intern::Sym;
use crate::resolve::link::{ClassId, FuncId};

/// Cap on graph nodes (function × context class). About 60 bytes each plus their rows; real services have tens
/// of thousands. A class hierarchy that multiplies methods by subclasses beyond this stops with a `limit`.
pub(crate) const MAX_NODES: usize = 500_000;
/// Cap on call edges (16 bytes each): a typed receiver with thousands of subclasses called from thousands of
/// sites multiplies them.
pub(crate) const MAX_EDGES: usize = 5_000_000;

#[cfg(test)]
thread_local! {
    /// Tests lower the node cap to exercise it without building half a million nodes.
    pub(crate) static TEST_NODE_CAP: std::cell::Cell<usize> = const { std::cell::Cell::new(MAX_NODES) };
}

fn max_nodes() -> usize {
    #[cfg(test)]
    return TEST_NODE_CAP.with(std::cell::Cell::get);
    #[cfg(not(test))]
    MAX_NODES
}

/// What one `except` clause (or a `contextlib.suppress`, or a swallowing decorator) includes (spec 4.7 table).
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct Catch {
    /// Every error: one of `base-classes`, `Exception`, `BaseException`, a bare `except:`.
    pub(crate) all: bool,
    /// Scanned error classes, with their subclasses.
    pub(crate) classes: SmallVec<[ClassId; 2]>,
}

impl Catch {
    fn is_empty(&self) -> bool {
        !self.all && self.classes.is_empty()
    }
}

/// The handlers of one `try` in order, each with whether it swallows. An error is decided by the first handler
/// that includes it: masked when that handler swallows, let through when it re-raises (or when none includes it).
pub(crate) type Frame = SmallVec<[(Catch, bool); 2]>;

/// What a mask removes: every error, errors masked by any of the (independent, nested) handler frames, or errors
/// matching pattern sets (pragmas).
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub(crate) struct MaskSpec {
    pub(crate) all: bool,
    pub(crate) frames: SmallVec<[Frame; 1]>,
    pub(crate) patterns: SmallVec<[u32; 1]>,
}

impl MaskSpec {
    /// A mask of one handler frame, normalised: handlers that include nothing are dropped, and so are the trailing
    /// re-raising ones (no swallowing handler follows them, so they decide nothing).
    fn frame(handlers: impl IntoIterator<Item = (Catch, bool)>) -> MaskSpec {
        let mut frame: Frame = handlers.into_iter().filter(|(catch, _)| !catch.is_empty()).collect();
        while frame.last().is_some_and(|(_, swallows)| !swallows) {
            frame.pop();
        }
        match frame.first() {
            None => MaskSpec::default(),
            Some((catch, true)) if catch.all => MaskSpec { all: true, ..MaskSpec::default() },
            Some(_) => MaskSpec { frames: smallvec::smallvec![frame], ..MaskSpec::default() },
        }
    }

    fn union(&self, other: &MaskSpec) -> MaskSpec {
        if self.all || other.all {
            return MaskSpec { all: true, ..MaskSpec::default() };
        }
        let mut merged = self.clone();
        for frame in &other.frames {
            if !merged.frames.contains(frame) {
                merged.frames.push(frame.clone());
            }
        }
        for &pattern in &other.patterns {
            if !merged.patterns.contains(&pattern) {
                merged.patterns.push(pattern);
            }
        }
        merged.frames.sort_unstable();
        merged.patterns.sort_unstable();
        merged
    }

    fn is_empty(&self) -> bool {
        !self.all && self.frames.is_empty() && self.patterns.is_empty()
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct GraphNode {
    pub(crate) func: FuncId,
    pub(crate) ctx: ClassId,
    /// Listed in the output map (a function in its own class, or a method a subclass exposes).
    pub(crate) emit: bool,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Edge {
    pub(crate) from: u32,
    pub(crate) to: u32,
    pub(crate) mask: u32,
    pub(crate) line: u32,
}

/// Where each direct error of a node comes from (only kept when provenance is requested).
#[derive(Debug, Clone, Copy)]
pub(crate) struct DirectSource {
    pub(crate) error: u32,
    pub(crate) line: u32,
    /// The error is an argument passed for a raising parameter of `callee`.
    pub(crate) via_parameter_of: FuncId,
}

#[derive(Debug, Default)]
pub(crate) struct Graph {
    pub(crate) nodes: Vec<GraphNode>,
    pub(crate) direct: Vec<SmallVec<[u32; 2]>>,
    pub(crate) edges: Vec<Edge>,
    /// Function pragma mask of each node (`0`: none).
    pub(crate) pragma: Vec<u32>,
    /// Interned masks; `0` is the empty mask.
    pub(crate) masks: Vec<MaskSpec>,
    pub(crate) pattern_sets: Vec<Vec<Pattern>>,
    pub(crate) sources: Option<Vec<Vec<DirectSource>>>,
    pub(crate) node_index: FxHashMap<(FuncId, ClassId), u32>,
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Options {
    pub(crate) provenance: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RaiseItem {
    Error(u32),
    /// A parameter of the enclosing function: the error belongs to each caller (handled at call sites).
    Param,
}

type RaiseItems = SmallVec<[RaiseItem; 2]>;

/// A `raise` of a parameter inside a function: which parameter, and where (for the masks that apply there).
#[derive(Debug, Clone, Copy)]
struct ParamRaise {
    index: u16,
    guard: u32,
    line: u32,
}

struct Builder<'b, 'p> {
    resolver: &'b mut Resolver<'p>,
    table: &'b mut ErrorTable,
    diagnostics: &'b mut Diagnostics,
    graph: Graph,
    mask_index: FxHashMap<MaskSpec, u32>,
    pattern_set_index: FxHashMap<(u32, u32), u32>,
    /// Raising parameters of each function (bit per parameter index, first 64 parameters).
    raising: Vec<u64>,
    /// The `raise` sites of each raising parameter, per function.
    param_raises: FxHashMap<FuncId, SmallVec<[ParamRaise; 1]>>,
    /// Per function with raising parameters: (parameter, mask that filters what it contributes) per raise site.
    param_masks: FxHashMap<FuncId, Rc<[(u16, u32)]>>,
    /// What a local name raises, per (function, name, context); cycle-cut like name resolution.
    local_raises: FxHashMap<(FuncId, Sym, ClassId), Option<RaiseItems>>,
    reported: FxHashSet<(u32, u32)>,
    exception_syms: [Sym; 4],
    suppress_sym: Sym,
    /// The base classes whose inline errors default to the standard reason phrase: FastAPI's and Starlette's.
    framework_bases: [Sym; 3],
    swallowing_syms: FxHashSet<Sym>,
    swallowing_funcs: FxHashSet<FuncId>,
    budget: &'b Budget,
    stop: Option<Stop>,
}

pub(crate) fn build(
    resolver: &mut Resolver<'_>,
    table: &mut ErrorTable,
    config: &Config,
    diagnostics: &mut Diagnostics,
    stats: &mut Stats,
    options: Options,
    budget: &Budget,
) -> Result<Graph, Stop> {
    let exception_syms = [
        resolver.strings.intern("Exception"),
        resolver.strings.intern("BaseException"),
        resolver.strings.intern("builtins.Exception"),
        resolver.strings.intern("builtins.BaseException"),
    ];
    let suppress_sym = resolver.strings.intern("contextlib.suppress");
    let framework_bases = [
        resolver.strings.intern("fastapi.HTTPException"),
        resolver.strings.intern("fastapi.exceptions.HTTPException"),
        resolver.strings.intern("starlette.exceptions.HTTPException"),
    ];
    let swallowing_syms: FxHashSet<Sym> =
        config.swallowing_decorators.iter().map(|path| resolver.strings.intern(path)).collect();
    let swallowing_funcs = resolver.scanned_functions_named(&swallowing_syms);
    let function_count = resolver.program.funcs.len();
    let mut builder = Builder {
        resolver,
        table,
        diagnostics,
        graph: Graph {
            masks: vec![MaskSpec::default()],
            sources: options.provenance.then(Vec::new),
            ..Graph::default()
        },
        mask_index: FxHashMap::default(),
        pattern_set_index: FxHashMap::default(),
        raising: vec![0; function_count],
        param_raises: FxHashMap::default(),
        param_masks: FxHashMap::default(),
        local_raises: FxHashMap::default(),
        reported: FxHashSet::default(),
        exception_syms,
        suppress_sym,
        framework_bases,
        swallowing_syms,
        swallowing_funcs,
        budget,
        stop: None,
    };
    builder.mask_index.insert(MaskSpec::default(), 0);
    builder.raising_parameters();
    builder.roots();
    let mut next = 0;
    while next < builder.graph.nodes.len() && builder.stop.is_none() {
        if budget.expired() {
            return Err(Stop::Timeout);
        }
        builder.process(next as u32, stats);
        next += 1;
    }
    match builder.stop {
        Some(stop) => Err(stop),
        None => Ok(builder.graph),
    }
}

pub(crate) use mask::mask_bits;

#[cfg(test)]
mod tests;

/// Diagnostic tool, not a test: `ERRATA_UNRESOLVED_ROOT=… ERRATA_UNRESOLVED_CONFIG=… cargo test -p errata
/// --release unresolved_categories -- --ignored --nocapture` prints what the unresolved call sites of a tree are.
#[cfg(test)]
mod unresolved {
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    use crate::config::Config;
    use crate::pipeline::{Diagnostics, parse_all};
    use crate::resolve::intern::Interner;
    use crate::resolve::link::Program;
    use crate::resolve::{Resolver, Scope, Target, Targets};
    use crate::scan::facts::{NONE, Node};

    #[test]
    #[ignore = "diagnostic tool for real trees"]
    fn unresolved_categories() {
        let Some(root) = std::env::var_os("ERRATA_UNRESOLVED_ROOT").map(PathBuf::from) else { return };
        let config_file = std::env::var_os("ERRATA_UNRESOLVED_CONFIG").map(PathBuf::from);
        let mut raw = Vec::new();
        let config = Config::resolve(&root, config_file.as_deref(), None, &mut raw);
        let mut diagnostics = Diagnostics::default();
        let budget = crate::pipeline::Budget::unlimited();
        let Ok(discovered) = crate::scan::discover::discover(&root, &config, &mut diagnostics, &budget) else { return };
        let parsed = parse_all(&discovered.files, &config, None);
        let mut files = Vec::new();
        let mut paths = Vec::new();
        for (index, outcome) in parsed.outcomes.into_iter().enumerate() {
            if let Some(facts) = outcome.and_then(|outcome| outcome.facts) {
                files.push(facts);
                paths.push(discovered.files[index].display.clone());
            }
        }
        let mut strings = Interner::default();
        let program = Program::merge(files, paths, &mut strings);
        let mut resolver = Resolver::new(&program, strings, &config);
        let mut categories: BTreeMap<String, usize> = BTreeMap::new();
        let mut examples: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for func in 0..program.funcs.len() as u32 {
            let file = program.func_file(func);
            let scope = Scope { file, func, class_body: NONE, ctx: program.owner[func as usize] };
            for site in &program.func(func).calls {
                let Some(record) = program.files[file as usize].call(site.call).copied() else { continue };
                let mut callees = smallvec::SmallVec::new();
                if resolver.callees(scope, record.callee, &mut callees).resolved {
                    *categories.entry("resolved".into()).or_default() += 1;
                    continue;
                }
                let mut targets = Targets::new();
                resolver.eval(scope, record.callee, 0, &mut targets);
                let category = match targets.first() {
                    Some(Target::External(path)) => {
                        let text = resolver.strings.get(*path);
                        match text.split_once('.') {
                            Some((root, _)) => format!("external {root}"),
                            None => "builtin".to_owned(),
                        }
                    }
                    Some(Target::Param { .. }) => "parameter (untyped callable)".to_owned(),
                    Some(other) => format!("other {other:?}").chars().take(24).collect(),
                    None => match program.files[file as usize].node(record.callee) {
                        Node::Attr(base, _) => {
                            let mut bases = Targets::new();
                            resolver.eval(scope, base, 0, &mut bases);
                            match (program.files[file as usize].node(base), bases.first()) {
                                (_, Some(Target::Instance { .. } | Target::Declared { .. })) => {
                                    "method not found on scanned class (inherited from external?)".to_owned()
                                }
                                (_, Some(Target::Param { .. })) => "attribute of untyped parameter".to_owned(),
                                (Node::Call(_), _) => "attribute of call result".to_owned(),
                                (Node::Subscript(..), _) => "attribute of subscript".to_owned(),
                                (_, Some(Target::Module(_))) => "missing module attribute".to_owned(),
                                (_, None) => "attribute of untyped value".to_owned(),
                                (_, Some(other)) => format!("attribute of {other:?}").chars().take(30).collect(),
                            }
                        }
                        Node::Name(_) => "unknown name".to_owned(),
                        Node::Call(_) => "call of call result".to_owned(),
                        Node::Subscript(..) => "call of subscript".to_owned(),
                        _ => "other expression".to_owned(),
                    },
                };
                *categories.entry(category.clone()).or_default() += 1;
                let list = examples.entry(category).or_default();
                if list.len() < 4 {
                    list.push(format!("{}:{}", program.paths[file as usize], record.line));
                }
            }
        }
        let mut sorted: Vec<_> = categories.into_iter().collect();
        sorted.sort_by_key(|entry| std::cmp::Reverse(entry.1));
        for (category, count) in sorted {
            println!("{count:6}  {category}  {:?}", examples.get(&category));
        }
    }
}
