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

use std::rc::Rc;

use rustc_hash::{FxHashMap, FxHashSet};
use smallvec::SmallVec;

use crate::config::Config;
use crate::model::{DiagnosticKind, Stats};
use crate::patterns::Pattern;
use crate::pipeline::{Budget, Diagnostics, Stop};
use crate::resolve::classes::{self, ErrorTable};
use crate::resolve::intern::Sym;
use crate::resolve::link::{ClassId, FuncId};
use crate::resolve::{Callee, MAX_DEPTH, Resolver, Scope, Target, Targets};
use crate::scan::facts::{Bind, CallRec, FLAG_STATIC, GuardKind, NONE, Node, NodeId, ParamKind, Pragma};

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

impl Builder<'_, '_> {
    // ---------------------------------------------------------------------------------------------------------
    // Nodes.

    fn node(&mut self, func: FuncId, ctx: ClassId) -> u32 {
        let owner = self.resolver.program.owner[func as usize];
        let ctx = if ctx == NONE { owner } else { ctx };
        if let Some(&index) = self.graph.node_index.get(&(func, ctx)) {
            return index;
        }
        let emit = ctx == owner || {
            let defining = self.resolver.program.defining_class(func);
            defining != NONE
                && ctx != NONE
                && self.resolver.find_method(ctx, self.resolver.program.func(func).name) == Some(func)
        };
        let index = self.graph.nodes.len() as u32;
        if self.graph.nodes.len() >= max_nodes() && self.stop.is_none() {
            self.stop = Some(Stop::Limit(format!(
                "the call graph has more than {} functions (methods × the classes that expose them)",
                max_nodes()
            )));
        }
        self.graph.nodes.push(GraphNode { func, ctx, emit });
        self.graph.direct.push(SmallVec::new());
        self.graph.pragma.push(0);
        if let Some(sources) = &mut self.graph.sources {
            sources.push(Vec::new());
        }
        self.graph.node_index.insert((func, ctx), index);
        index
    }

    /// Every function in its own class, then every inherited method in each class that exposes it.
    fn roots(&mut self) {
        let program = self.resolver.program;
        for func in 0..program.funcs.len() as FuncId {
            self.node(func, program.owner[func as usize]);
        }
        for class in 0..program.classes.len() as ClassId {
            if self.stop.is_some() || self.budget.expired() {
                self.stop.get_or_insert(Stop::Timeout);
                return;
            }
            let lin = self.resolver.lin[class as usize].clone();
            let mut seen: FxHashSet<Sym> = FxHashSet::default();
            for &ancestor in &lin[1..] {
                let file = program.class_file(ancestor);
                for &(name, bind) in &program.class(ancestor).members {
                    if let Bind::Func(local) = bind
                        && seen.insert(name)
                    {
                        let func = program.global_func(file, local);
                        if self.resolver.find_method(class, name) == Some(func) {
                            self.node(func, class);
                        }
                    }
                }
            }
        }
    }

    // ---------------------------------------------------------------------------------------------------------
    // Masks.

    fn intern_mask(&mut self, spec: MaskSpec) -> u32 {
        if spec.is_empty() {
            return 0;
        }
        if let Some(&id) = self.mask_index.get(&spec) {
            return id;
        }
        let id = self.graph.masks.len() as u32;
        self.graph.masks.push(spec.clone());
        self.mask_index.insert(spec, id);
        id
    }

    fn pragma_spec(&mut self, file: u32, line: u32) -> Option<MaskSpec> {
        match self.resolver.program.files[file as usize].pragma_at(line)? {
            Pragma::All => Some(MaskSpec { all: true, ..MaskSpec::default() }),
            Pragma::Patterns(patterns) => {
                let id = if let Some(&id) = self.pattern_set_index.get(&(file, line)) {
                    id
                } else {
                    let id = self.graph.pattern_sets.len() as u32;
                    self.graph.pattern_sets.push(patterns.clone());
                    self.pattern_set_index.insert((file, line), id);
                    id
                };
                Some(MaskSpec { patterns: smallvec::smallvec![id], ..MaskSpec::default() })
            }
        }
    }

    /// Mask specs of a function's guard frames, index `0` being "no guard".
    fn frame_specs(&mut self, scope: Scope) -> Vec<MaskSpec> {
        let program = self.resolver.program;
        let facts = program.func(scope.func);
        let mut specs = vec![MaskSpec::default(); facts.guards.len() + 1];
        for (index, frame) in facts.guards.iter().enumerate() {
            let own = match &frame.kind {
                GuardKind::Try(handlers) => {
                    let handlers: Vec<(Catch, bool)> =
                        handlers.iter().map(|&(node, swallows)| (self.catch_of(scope, node), swallows)).collect();
                    MaskSpec::frame(handlers)
                }
                GuardKind::Suppress(call) => {
                    let file = &program.files[scope.file as usize];
                    let mut catch = Catch::default();
                    if let Some(record) = file.call(*call).copied() {
                        let mut callee = Targets::new();
                        self.resolver.eval(scope, record.callee, 0, &mut callee);
                        if callee.contains(&Target::External(self.suppress_sym)) {
                            for arg in file.call_args(&record) {
                                if arg.keyword.is_none() {
                                    self.catch_into(scope, arg.value, &mut catch);
                                }
                            }
                        }
                    }
                    MaskSpec::frame([(catch, true)])
                }
            };
            let parent = frame.parent as usize;
            let parent_spec = specs.get(parent).cloned().unwrap_or_default();
            specs[index + 1] = parent_spec.union(&own);
        }
        specs
    }

    /// What a handler catching the type expression `node` includes; [`NONE`] is a bare `except:`.
    fn catch_of(&mut self, scope: Scope, node: NodeId) -> Catch {
        let mut catch = Catch::default();
        if node == NONE {
            catch.all = true;
        } else {
            self.catch_into(scope, node, &mut catch);
        }
        catch
    }

    /// Add what catching `node` (a type or a tuple written in place) includes. A name bound to a tuple is not
    /// followed.
    fn catch_into(&mut self, scope: Scope, node: NodeId, catch: &mut Catch) {
        let file = &self.resolver.program.files[scope.file as usize];
        let nodes: SmallVec<[NodeId; 4]> = if let Node::Tuple(start, len) = file.node(node) {
            file.list(start, len).iter().copied().collect()
        } else {
            smallvec::smallvec![node]
        };
        for node in nodes {
            let mut targets = Targets::new();
            self.resolver.eval(scope, node, 0, &mut targets);
            for target in targets {
                if self.resolver.is_base_class_target(target) {
                    catch.all = true;
                }
                match target {
                    Target::External(path) if self.exception_syms.contains(&path) => catch.all = true,
                    Target::Class(class)
                        if self.table.is_error_class[class as usize] && !catch.classes.contains(&class) =>
                    {
                        catch.classes.push(class);
                    }
                    _ => {}
                }
            }
        }
        catch.classes.sort_unstable();
    }

    /// The mask of the swallowing decorators of `func` (spec 4.7), evaluated where the decorators are.
    fn decorator_spec(&mut self, func: FuncId, ctx: ClassId) -> MaskSpec {
        let program = self.resolver.program;
        let decorators = &program.func(func).decorators;
        if decorators.is_empty() || (self.swallowing_syms.is_empty() && self.swallowing_funcs.is_empty()) {
            return MaskSpec::default();
        }
        let scope = self.resolver.annotation_scope(func, ctx);
        let mut spec = MaskSpec::default();
        for decorator in decorators {
            let mut targets = Targets::new();
            self.resolver.eval(scope, decorator.callee, 0, &mut targets);
            let swallowing = targets.iter().any(|target| match *target {
                Target::External(path) => self.swallowing_syms.contains(&path),
                Target::Func { func, .. } => self.swallowing_funcs.contains(&func),
                _ => false,
            });
            if swallowing {
                let catch = if decorator.catches == NONE {
                    Catch { all: true, ..Catch::default() }
                } else {
                    self.catch_of(scope, decorator.catches)
                };
                spec = spec.union(&MaskSpec::frame([(catch, true)]));
            }
        }
        spec
    }

    fn masked(&self, spec: &MaskSpec, error: u32) -> bool {
        masks(self.resolver, self.table, &self.graph.pattern_sets, spec, error)
    }

    // ---------------------------------------------------------------------------------------------------------
    // Raise sites.

    fn own_param(&self, func: FuncId, name: Sym) -> Option<u16> {
        if func == NONE {
            return None;
        }
        let facts = self.resolver.program.func(func);
        let skip_self = facts.class != NONE && !facts.has(FLAG_STATIC);
        facts
            .params
            .iter()
            .enumerate()
            .find(|(index, param)| param.name == name && !(skip_self && *index == 0))
            .map(|(index, _)| index as u16)
    }

    fn raise_items(&mut self, scope: Scope, node: NodeId, line: u32, depth: u32, out: &mut RaiseItems) {
        if node == NONE || depth > MAX_DEPTH {
            return;
        }
        let file = &self.resolver.program.files[scope.file as usize];
        match file.node(node) {
            Node::Name(name) => {
                if self.own_param(scope.func, name).is_some() {
                    out.push(RaiseItem::Param);
                    return;
                }
                if self.resolver.is_local(scope.func, name) {
                    self.local_raise_items(scope, name, line, depth, out);
                    return;
                }
                self.classes_of(scope, node, out);
            }
            Node::Attr(..) => self.classes_of(scope, node, out),
            Node::Call(call) => {
                let Some(record) = file.call(call).copied() else { return };
                if let Node::Name(name) = file.node(record.callee)
                    && self.own_param(scope.func, name).is_some()
                {
                    out.push(RaiseItem::Param);
                    return;
                }
                let mut callees = Targets::new();
                self.resolver.eval(scope, record.callee, 0, &mut callees);
                let mut inline_done = false;
                for callee in callees {
                    if self.resolver.is_base_class_target(callee) {
                        if !inline_done {
                            inline_done = true;
                            if let Some(error) = self.inline_error(scope, &record, callee, line) {
                                out.push(RaiseItem::Error(error));
                            }
                        }
                        continue;
                    }
                    match callee {
                        Target::Class(class) => self.push_class(class, out),
                        Target::Func { func, ctx, .. } => {
                            let returns = self.resolver.program.func(func).returns;
                            if returns != NONE {
                                let annotation_scope = self.resolver.annotation_scope(func, ctx);
                                let mut types = Targets::new();
                                self.resolver.annotation(annotation_scope, returns, 0, &mut types);
                                for target in types {
                                    if let Target::Declared { class, .. }
                                    | Target::Instance { class, .. }
                                    | Target::Class(class) = target
                                    {
                                        self.push_class(class, out);
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            Node::Alt(start, len) => {
                let items: SmallVec<[NodeId; 4]> = file.list(start, len).iter().copied().collect();
                for item in items {
                    self.raise_items(scope, item, line, depth + 1, out);
                }
            }
            Node::Await(value) => self.raise_items(scope, value, line, depth + 1, out),
            _ => {}
        }
    }

    /// What raising local `name` raises: the union over its assigned values, memoised per (function, name,
    /// context) and cycle-cut, so chains of reassignments cost one evaluation each.
    fn local_raise_items(&mut self, scope: Scope, name: Sym, line: u32, depth: u32, out: &mut RaiseItems) {
        let key = (scope.func, name, scope.ctx);
        match self.local_raises.get(&key) {
            Some(Some(items)) => {
                for &item in items {
                    if !out.contains(&item) {
                        out.push(item);
                    }
                }
                return;
            }
            Some(None) => return,
            None => {}
        }
        self.local_raises.insert(key, None);
        let facts = self.resolver.program.func(scope.func);
        let values: SmallVec<[NodeId; 2]> = crate::scan::facts::bindings_of(&facts.locals, name)
            .iter()
            .filter_map(|(_, bind)| match bind {
                Bind::Value(value) => Some(*value),
                _ => None,
            })
            .collect();
        let mut items = RaiseItems::new();
        for value in values {
            self.raise_items(scope, value, line, depth + 1, &mut items);
        }
        for &item in &items {
            if !out.contains(&item) {
                out.push(item);
            }
        }
        self.local_raises.insert(key, Some(items));
    }

    fn classes_of(&mut self, scope: Scope, node: NodeId, out: &mut RaiseItems) {
        let mut targets = Targets::new();
        self.resolver.eval(scope, node, 0, &mut targets);
        for target in targets {
            if let Target::Class(class) | Target::Instance { class, .. } = target {
                self.push_class(class, out);
            }
        }
    }

    /// What an argument bound to a raising parameter contributes (spec 4.6): an error class, a call of an error
    /// class (`NotFound()`), or an inline call of a base class. A local variable contributes nothing.
    fn argument_errors(&mut self, scope: Scope, node: NodeId, line: u32, out: &mut RaiseItems) {
        let file = &self.resolver.program.files[scope.file as usize];
        match file.node(node) {
            Node::Name(name) if self.resolver.is_local(scope.func, name) => {}
            Node::Name(_) | Node::Attr(..) => {
                let mut targets = Targets::new();
                self.resolver.eval(scope, node, 0, &mut targets);
                for target in targets {
                    if let Target::Class(class) = target {
                        self.push_class(class, out);
                    }
                }
            }
            Node::Call(call) => {
                let Some(record) = file.call(call).copied() else { return };
                let mut callees = Targets::new();
                self.resolver.eval(scope, record.callee, 0, &mut callees);
                if let Some(&base) = callees.iter().find(|&&callee| self.resolver.is_base_class_target(callee)) {
                    if let Some(error) = self.inline_error(scope, &record, base, line) {
                        out.push(RaiseItem::Error(error));
                    }
                    return;
                }
                for callee in callees {
                    if let Target::Class(class) = callee {
                        self.push_class(class, out);
                    }
                }
            }
            _ => {}
        }
    }

    fn push_class(&self, class: ClassId, out: &mut RaiseItems) {
        let error = self.table.class_error.get(class as usize).copied().unwrap_or(NONE);
        if error != NONE {
            out.push(RaiseItem::Error(error));
        }
    }

    /// `HTTPException(status_code=…, detail=…)` (or the first two positional arguments).
    fn inline_error(&mut self, scope: Scope, record: &CallRec, callee: Target, line: u32) -> Option<u32> {
        let file = &self.resolver.program.files[scope.file as usize];
        let args = file.call_args(record);
        let pick = |keyword: Sym, position: usize| {
            args.iter()
                .find(|arg| arg.keyword == keyword)
                .map(|arg| arg.value)
                .or_else(|| args.iter().filter(|arg| arg.keyword.is_none()).nth(position).map(|arg| arg.value))
        };
        let status_node = pick(self.resolver.names.status_code, 0);
        let detail_node = pick(self.resolver.names.detail, 1);
        let status = status_node.and_then(|node| classes::eval_status(self.resolver, scope, node));
        let framework = matches!(callee, Target::External(path) if self.framework_bases.contains(&path));
        let Some(status) = status else {
            if self.reported.insert((scope.file, line)) {
                self.diagnostics.push(
                    DiagnosticKind::UnresolvedStatus,
                    Some(self.resolver.program.paths[scope.file as usize].clone()),
                    Some(line),
                    "raised HTTP error has no constant status code; left out".to_owned(),
                );
            }
            return None;
        };
        // An omitted detail is the reason phrase for FastAPI's and Starlette's exceptions (spec 4.5).
        let detail = match detail_node {
            Some(node) => classes::eval_string(self.resolver, scope, node),
            None if framework => {
                crate::status::reason_phrase(status).map_or(Sym::NONE, |phrase| self.resolver.strings.intern(phrase))
            }
            None => Sym::NONE,
        };
        Some(self.table.inline(status, detail))
    }

    // ---------------------------------------------------------------------------------------------------------
    // Raising parameters.

    /// The argument a call binds to parameter `index` of `callee`, if passed explicitly.
    fn bound_argument(&self, file: u32, record: &CallRec, callee: Callee, index: usize) -> Option<NodeId> {
        let facts = self.resolver.program.func(callee.func);
        let param = facts.params.get(index)?;
        let args = self.resolver.program.files[file as usize].call_args(record);
        if let Some(arg) = args.iter().find(|arg| arg.keyword == param.name) {
            return Some(arg.value);
        }
        if !matches!(param.kind, ParamKind::PositionalOnly | ParamKind::Regular) {
            return None;
        }
        let offset = usize::from(callee.bound);
        let position = index.checked_sub(offset)?;
        args.iter().filter(|arg| arg.keyword.is_none()).nth(position).map(|arg| arg.value)
    }

    /// Raising parameters: `raise p`, `raise p(…)` (also inside `A if c else B`, `A or B`, `await`), with where
    /// each is raised. A caller forwarding its own parameter is not a raising function itself (spec 8).
    fn raising_parameters(&mut self) {
        let program = self.resolver.program;
        for func in 0..program.funcs.len() as FuncId {
            let facts = program.func(func);
            let file = &program.files[program.func_file(func) as usize];
            for site in &facts.raises {
                if site.reraise {
                    continue;
                }
                let mut stack: SmallVec<[(NodeId, u32); 4]> = smallvec::smallvec![(site.expr, 0)];
                while let Some((node, depth)) = stack.pop() {
                    if depth > 4 {
                        continue;
                    }
                    let name = match file.node(node) {
                        Node::Name(name) => Some(name),
                        Node::Call(call) => file.call(call).and_then(|record| match file.node(record.callee) {
                            Node::Name(name) => Some(name),
                            _ => None,
                        }),
                        Node::Alt(start, len) => {
                            stack.extend(file.list(start, len).iter().map(|&item| (item, depth + 1)));
                            None
                        }
                        Node::Await(value) => {
                            stack.push((value, depth + 1));
                            None
                        }
                        _ => None,
                    };
                    if let Some(name) = name
                        && let Some(index) = self.own_param(func, name)
                        && index < 64
                    {
                        self.raising[func as usize] |= 1 << index;
                        self.param_raises.entry(func).or_default().push(ParamRaise {
                            index,
                            guard: site.guard,
                            line: site.line,
                        });
                    }
                }
            }
        }
    }

    // ---------------------------------------------------------------------------------------------------------
    // One node.

    fn add_direct(&mut self, node: u32, error: u32, line: u32, via: FuncId) {
        let direct = &mut self.graph.direct[node as usize];
        if !direct.contains(&error) {
            direct.push(error);
        }
        if let Some(sources) = &mut self.graph.sources {
            sources[node as usize].push(DirectSource { error, line, via_parameter_of: via });
        }
    }

    /// For each `raise` of a parameter inside `func`: the parameter and the mask there (the guards around the
    /// `raise`, a pragma on its line, the function's def-line pragma and swallowing decorators). What the
    /// parameter contributes to a caller must get through at least one of its raise sites (spec 4.6).
    fn param_masks(&mut self, func: FuncId) -> Rc<[(u16, u32)]> {
        if let Some(found) = self.param_masks.get(&func) {
            return found.clone();
        }
        let raises = self.param_raises.get(&func).cloned().unwrap_or_default();
        let program = self.resolver.program;
        let file = program.func_file(func);
        let ctx = program.owner[func as usize];
        let scope = Scope { file, func, class_body: NONE, ctx };
        let specs = self.frame_specs(scope);
        let mut function_spec = self.decorator_spec(func, ctx);
        if let Some(pragma) = self.pragma_spec(file, program.func(func).line) {
            function_spec = function_spec.union(&pragma);
        }
        let mut list = Vec::with_capacity(raises.len());
        for raise in raises {
            let mut spec = specs.get(raise.guard as usize).cloned().unwrap_or_default().union(&function_spec);
            if let Some(pragma) = self.pragma_spec(file, raise.line) {
                spec = spec.union(&pragma);
            }
            list.push((raise.index, self.intern_mask(spec)));
        }
        let list: Rc<[(u16, u32)]> = Rc::from(list);
        self.param_masks.insert(func, list.clone());
        list
    }

    /// Raising parameters of `callee`: the argument bound to each (or its default) is raised on behalf of the
    /// caller `node`, under the call site's `mask` and the masks at the parameter's raise sites.
    fn raising_arguments(&mut self, node: u32, scope: Scope, record: &CallRec, callee: Callee, mask: u32) {
        let bits = self.raising[callee.func as usize];
        if bits == 0 {
            return;
        }
        let param_masks = self.param_masks(callee.func);
        for index in 0..64usize {
            if bits & (1 << index) == 0 {
                continue;
            }
            let mut items = SmallVec::new();
            if let Some(argument) = self.bound_argument(scope.file, record, callee, index) {
                self.argument_errors(scope, argument, record.line, &mut items);
            } else {
                let default =
                    self.resolver.program.func(callee.func).params.get(index).map_or(NONE, |param| param.default);
                if default != NONE {
                    let defining = self.resolver.annotation_scope(callee.func, callee.ctx);
                    self.argument_errors(defining, default, record.line, &mut items);
                }
            }
            for item in items {
                let RaiseItem::Error(error) = item else { continue };
                let through_callee = param_masks
                    .iter()
                    .filter(|&&(param, _)| usize::from(param) == index)
                    .any(|&(_, site_mask)| !self.masked(&self.graph.masks[site_mask as usize], error));
                if through_callee && !self.masked(&self.graph.masks[mask as usize], error) {
                    self.add_direct(node, error, record.line, callee.func);
                }
            }
        }
    }

    fn process(&mut self, node: u32, stats: &mut Stats) {
        let GraphNode { func, ctx, .. } = self.graph.nodes[node as usize];
        let program = self.resolver.program;
        let file = program.func_file(func);
        let facts = program.func(func);
        let scope = Scope { file, func, class_body: NONE, ctx };
        let is_default = ctx == program.owner[func as usize];
        let specs = self.frame_specs(scope);
        let frame_masks: SmallVec<[u32; 8]> = specs.iter().map(|spec| self.intern_mask(spec.clone())).collect();

        let mut own = self.decorator_spec(func, ctx);
        if let Some(spec) = self.pragma_spec(file, facts.line) {
            own = own.union(&spec);
        }
        self.graph.pragma[node as usize] = self.intern_mask(own);

        for site in &facts.raises {
            if site.reraise {
                continue;
            }
            let pragma = self.pragma_spec(file, site.line);
            if pragma.as_ref().is_some_and(|spec| spec.all) {
                continue;
            }
            let mut spec = specs.get(site.guard as usize).cloned().unwrap_or_default();
            if let Some(pragma) = pragma {
                spec = spec.union(&pragma);
            }
            let mut items = SmallVec::new();
            self.raise_items(scope, site.expr, site.line, 0, &mut items);
            for item in items {
                if let RaiseItem::Error(error) = item
                    && !self.masked(&spec, error)
                {
                    self.add_direct(node, error, site.line, NONE);
                }
            }
        }

        let files = &program.files;
        for site in &facts.calls {
            if self.budget.expired() {
                self.stop.get_or_insert(Stop::Timeout);
                return;
            }
            let Some(record) = files[file as usize].call(site.call).copied() else { continue };
            let mut callees: SmallVec<[Callee; 4]> = SmallVec::new();
            let resolution = self.resolver.callees(scope, record.callee, &mut callees);
            let mut resolved = resolution.resolved;
            let mut through: SmallVec<[Callee; 4]> = SmallVec::new();
            if resolution.call_through {
                let first = files[file as usize].call_args(&record).iter().find(|arg| arg.keyword.is_none()).copied();
                if let Some(first) = first {
                    resolved |= self.resolver.callees(scope, first.value, &mut through).resolved;
                }
            }
            if is_default && !site.implied {
                stats.call_sites += 1;
                stats.call_sites_resolved += u32::from(resolved);
            }
            let pragma = self.pragma_spec(file, record.line);
            if pragma.as_ref().is_some_and(|spec| spec.all) {
                continue;
            }
            if callees.is_empty() && through.is_empty() {
                continue;
            }
            let frame_mask = frame_masks.get(site.guard as usize).copied().unwrap_or(0);
            let mask = match &pragma {
                None => frame_mask,
                Some(pragma) => {
                    let spec = specs.get(site.guard as usize).cloned().unwrap_or_default().union(pragma);
                    self.intern_mask(spec)
                }
            };
            for callee in callees.iter().chain(&through) {
                let to = self.node(callee.func, callee.ctx);
                self.graph.edges.push(Edge { from: node, to, mask, line: record.line });
            }
            if self.graph.edges.len() > MAX_EDGES {
                self.stop.get_or_insert(Stop::Limit(format!("the call graph has more than {MAX_EDGES} call edges")));
                return;
            }
            for &callee in &callees {
                self.raising_arguments(node, scope, &record, callee, mask);
            }
        }

        // A function is assumed to call every function defined directly inside it.
        for &nested in &program.nested[func as usize] {
            let to = self.node(nested, ctx);
            self.graph.edges.push(Edge { from: node, to, mask: 0, line: program.func(nested).line });
        }
    }
}

/// Does `spec` remove `error`?
pub(crate) fn masks(
    resolver: &Resolver<'_>,
    table: &ErrorTable,
    pattern_sets: &[Vec<Pattern>],
    spec: &MaskSpec,
    error: u32,
) -> bool {
    if spec.all {
        return true;
    }
    if !spec.frames.is_empty() {
        let class = table.errors.get(error as usize).map_or(NONE, |info| info.class);
        let includes = |catch: &Catch| {
            catch.all
                || (class != NONE && catch.classes.iter().any(|caught| resolver.lin[class as usize].contains(caught)))
        };
        let swallowed = spec
            .frames
            .iter()
            .any(|frame| frame.iter().find(|(catch, _)| includes(catch)).is_some_and(|&(_, swallows)| swallows));
        if swallowed {
            return true;
        }
    }
    spec.patterns.iter().any(|&set| {
        pattern_sets.get(set as usize).is_some_and(|patterns| {
            patterns.iter().any(|pattern| classes::pattern_matches(resolver, table, error, pattern))
        })
    })
}

/// Every interned mask as a bit set over the error table, `words` `u64`s each. `None` when the budget ran out.
pub(crate) fn mask_bits(
    resolver: &Resolver<'_>,
    table: &ErrorTable,
    graph: &Graph,
    words: usize,
    budget: &Budget,
) -> Option<Vec<u64>> {
    let mut bits = vec![0u64; graph.masks.len() * words];
    for (index, spec) in graph.masks.iter().enumerate().skip(1) {
        let row = &mut bits[index * words..(index + 1) * words];
        if spec.all {
            row.fill(u64::MAX);
            continue;
        }
        for error in 0..table.errors.len() {
            if budget.expired() {
                return None;
            }
            if masks(resolver, table, &graph.pattern_sets, spec, error as u32) {
                row[error / 64] |= 1 << (error % 64);
            }
        }
    }
    Some(bits)
}

#[cfg(test)]
mod tests {
    use crate::config::PartialConfig;
    use crate::model::DiagnosticKind;
    use crate::testing::{ERRORS, scan_default, scan_files};

    fn scan_module(source: &str) -> crate::testing::Scanned {
        scan_default(&[("app/__init__.py", ""), ("app/errors.py", ERRORS), ("app/mod.py", source)])
    }

    /// Spec 4.5: every row of the raise-site table.
    #[test]
    fn raise_sites() {
        let scanned = scan_module(
            r#"
from fastapi import HTTPException, status
from app.errors import NotFound, Conflict, BadRequest
from app import errors

DETAIL = "Constant detail"

def class_itself():
    raise NotFound

def called_with_cause():
    try:
        pass
    except KeyError as exc:
        raise errors.Conflict() from exc

def branches(flag):
    raise (NotFound() if flag else Conflict()) from None

def alternatives(flag):
    raise flag or BadRequest

def inline_keywords():
    raise HTTPException(status_code=status.HTTP_400_BAD_REQUEST, detail="Invalid input")

def inline_positional():
    raise HTTPException(404, DETAIL)

def inline_dynamic_detail(name):
    raise HTTPException(status_code=400, detail=f"bad {name}")

def inline_dynamic_status(code):
    raise HTTPException(status_code=code, detail="x")

def local_variable(flag):
    error = NotFound()
    if flag:
        error = HTTPException(status_code=409, detail="Local inline")
    raise error

def make_error() -> Conflict:
    return Conflict()

def factory():
    raise make_error()

def reraise():
    try:
        class_itself()
    except NotFound as exc:
        raise exc

def bare_reraise():
    try:
        class_itself()
    except NotFound:
        raise

def builtin():
    raise ValueError("nope")

def unknown():
    raise something_undefined()
"#,
        );
        scanned.expect("app.mod:class_itself", &["NotFound"]);
        scanned.expect("app.mod:called_with_cause", &["Conflict"]);
        scanned.expect("app.mod:branches", &["Conflict", "NotFound"]);
        scanned.expect("app.mod:alternatives", &["BadRequest"]);
        scanned.expect("app.mod:inline_keywords", &["400:Invalid input"]);
        scanned.expect("app.mod:inline_positional", &["404:Constant detail"]);
        scanned.expect("app.mod:inline_dynamic_detail", &["400:?"]);
        scanned.expect("app.mod:inline_dynamic_status", &[]);
        scanned.expect("app.mod:local_variable", &["409:Local inline", "NotFound"]);
        scanned.expect("app.mod:factory", &["Conflict"]);
        scanned.expect("app.mod:reraise", &["NotFound"]);
        scanned.expect("app.mod:bare_reraise", &["NotFound"]);
        scanned.expect("app.mod:builtin", &[]);
        scanned.expect("app.mod:unknown", &[]);
        assert_eq!(scanned.diagnostics(DiagnosticKind::UnresolvedStatus), 1);
        assert_eq!(scanned.entry("400:?").detail, None);
    }

    /// Spec 4.6: the callee table.
    #[test]
    fn callee_resolution() {
        let scanned = scan_module(
            r"
from app.errors import NotFound, Conflict, BadRequest, ListingNotFound

def helper():
    raise NotFound()

class Base:
    def __init__(self):
        raise BadRequest()

    def run(self):
        self.step()

    def step(self):
        raise NotFound()

    @classmethod
    def build(cls):
        return cls.make()

    @classmethod
    def make(cls):
        raise Conflict()

    @staticmethod
    def static():
        raise Conflict()

class Sub(Base):
    def step(self):
        raise ListingNotFound()

    def parent(self):
        super().step()

def plain():
    helper()

def construct():
    Base()

def class_method():
    Base.step(None)

def static_call():
    Sub.static()

def nested():
    def inner():
        helper()
    return 1

def in_lambda_and_comprehension(items):
    f = lambda: helper()
    return [helper() for _ in items]

def decorator_and_default(x=helper()):
    @decorate(helper())
    def inner():
        pass
    return x
",
        );
        scanned.expect("app.mod:plain", &["NotFound"]);
        scanned.expect("app.mod:construct", &["BadRequest"]);
        scanned.expect("app.mod:class_method", &["NotFound"]);
        scanned.expect("app.mod:static_call", &["Conflict"]);
        scanned.expect("app.mod:Base.run", &["NotFound"]);
        // Context classes: `Sub.run` resolves `self.step` along `Sub`'s bases.
        scanned.expect("app.mod:Sub.run", &["ListingNotFound"]);
        scanned.expect("app.mod:Sub.parent", &["NotFound"]);
        scanned.expect("app.mod:Base.build", &["Conflict"]);
        scanned.expect("app.mod:Sub.build", &["Conflict"]);
        scanned.expect("app.mod:nested", &["NotFound"]);
        scanned.expect("app.mod:in_lambda_and_comprehension", &["NotFound"]);
        scanned.expect("app.mod:decorator_and_default", &[]);
    }

    /// Spec 4.6: types of expressions for receivers, and subclass expansion for typed receivers.
    #[test]
    fn receiver_types() {
        let files = [
            ("app/__init__.py", ""),
            ("app/errors.py", ERRORS),
            (
                "app/repo.py",
                r#"
from typing import Optional, Annotated, Union
from app.errors import NotFound, Conflict, BadRequest

class Repo:
    def get(self):
        raise NotFound()

class CachedRepo(Repo):
    def get(self):
        raise Conflict()

class Other:
    def get(self):
        raise BadRequest()

class Service:
    repo: Repo

    def __init__(self, other: "Other"):
        self.other = other
        self.made = Other()

    @property
    def current(self) -> Repo:
        return self.repo

    def via_class_annotation(self):
        self.repo.get()

    def via_init_assignment(self):
        self.made.get()

    def via_property(self):
        self.current.get()

shared = Other()

def make() -> Optional[Repo]:
    return None
"#,
            ),
            (
                "app/api.py",
                r#"
from typing import Annotated, Optional, Union
from app.repo import Repo, Other, Service, shared, make

def annotated(repo: Annotated[Repo, "dep"]):
    repo.get()

def optional(repo: Optional["Other"] = None):
    repo.get()

def union(repo: Union[Other, None]):
    repo.get()

def pipe(repo: Other | None):
    repo.get()

def assigned():
    repo = Other()
    repo.get()

def with_statement():
    with Other() as repo:
        repo.get()

def module_instance():
    shared.get()

def return_annotation():
    make().get()

async def awaited(service: Service):
    other = await service_factory()
    (await other).get()

def call_result():
    Other().get()
"#,
            ),
        ];
        let scanned = scan_default(&files);
        // A typed receiver is the class and every scanned subclass.
        scanned.expect("app.api:annotated", &["Conflict", "NotFound"]);
        scanned.expect("app.api:optional", &["BadRequest"]);
        scanned.expect("app.api:union", &["BadRequest"]);
        scanned.expect("app.api:pipe", &["BadRequest"]);
        scanned.expect("app.api:assigned", &["BadRequest"]);
        scanned.expect("app.api:with_statement", &["BadRequest"]);
        scanned.expect("app.api:module_instance", &["BadRequest"]);
        scanned.expect("app.api:return_annotation", &["Conflict", "NotFound"]);
        scanned.expect("app.api:call_result", &["BadRequest"]);
        scanned.expect("app.repo:Service.via_class_annotation", &["Conflict", "NotFound"]);
        scanned.expect("app.repo:Service.via_init_assignment", &["BadRequest"]);
        scanned.expect("app.repo:Service.via_property", &["Conflict", "NotFound"]);
    }

    /// Spec 4.6: raising parameters belong to the call site; defaults apply when the argument is omitted.
    #[test]
    fn raising_parameters() {
        let scanned = scan_module(
            r#"
from app.errors import NotFound, Conflict, BadRequest

async def get_one(query, allow_none=True, not_found_error=NotFound):
    if not allow_none:
        raise not_found_error()

def read(data, *, too_large, invalid):
    if data:
        raise too_large
    raise invalid()

class Finder:
    def find(self, error=BadRequest):
        raise error()

async def default_caller():
    return await get_one(1)

async def keyword_caller():
    return await get_one(1, not_found_error=Conflict)

async def positional_caller():
    return await get_one(1, False, BadRequest)

def both():
    read(b"", too_large=Conflict, invalid=BadRequest)

def method_caller(finder: Finder):
    finder.find(NotFound)

def method_default(finder: Finder):
    finder.find()

def forwards(error=Conflict):
    return get_one(1, not_found_error=error)

def forwarded():
    forwards(BadRequest)

def instance_argument():
    read(b"", too_large=Conflict(), invalid=BadRequest)

def swallowed_inside(error):
    try:
        raise error
    except Exception:
        pass

def filtered_inside(error):
    raise error  # errata: ignore[Conflict]

def guarded_callee():
    swallowed_inside(NotFound)
    filtered_inside(Conflict)
    filtered_inside(BadRequest)
"#,
        );
        scanned.expect("app.mod:get_one", &[]);
        scanned.expect("app.mod:read", &[]);
        scanned.expect("app.mod:default_caller", &["NotFound"]);
        scanned.expect("app.mod:keyword_caller", &["Conflict"]);
        scanned.expect("app.mod:positional_caller", &["BadRequest"]);
        scanned.expect("app.mod:both", &["BadRequest", "Conflict"]);
        scanned.expect("app.mod:method_caller", &["NotFound"]);
        scanned.expect("app.mod:method_default", &["BadRequest"]);
        // Spec 4.6: an error class, a call of an error class or an inline base-class call counts; forwarding a
        // parameter contributes nothing (spec 8).
        scanned.expect("app.mod:forwards", &[]);
        scanned.expect("app.mod:forwarded", &[]);
        scanned.expect("app.mod:instance_argument", &["BadRequest", "Conflict"]);
        // What filters the `raise` inside the callee (a swallowing handler, a pragma on its line) filters what the
        // parameter contributes to every caller.
        scanned.expect("app.mod:guarded_callee", &["BadRequest"]);
    }

    /// Spec 4.6: call-through for configured callables; other function references are not calls.
    #[test]
    fn call_through_and_references() {
        let scanned = scan_module(
            r"
import asyncio
from fastapi import BackgroundTasks
from starlette.concurrency import run_in_threadpool
from app.errors import NotFound

def blocking():
    raise NotFound()

async def threaded():
    await asyncio.to_thread(blocking)

async def pooled():
    await run_in_threadpool(blocking, 1)

def background(tasks: BackgroundTasks):
    tasks.add_task(blocking)

class Dependency:
    def __call__(self):
        raise NotFound()

dependency = Dependency()

def calls_instance():
    dependency()
",
        );
        scanned.expect("app.mod:threaded", &["NotFound"]);
        scanned.expect("app.mod:pooled", &["NotFound"]);
        scanned.expect("app.mod:background", &[]);
        scanned.expect("app.mod:calls_instance", &["NotFound"]);
        scanned.expect("app.mod:Dependency.__call__", &["NotFound"]);
    }

    /// Annotations type receivers but never count as raised classes; call-through may name a scanned function
    /// and keeps the ordinary edge; `contextlib.suppress` is recognised under an alias.
    #[test]
    fn declared_types_call_through_and_suppress_alias() {
        let files = [
            ("app/__init__.py", ""),
            ("app/errors.py", ERRORS),
            (
                "app/utils.py",
                "from app.errors import Conflict\n\ndef retry(fn, *args):\n    if not args:\n        raise Conflict()\n    return fn(*args)\n",
            ),
            (
                "app/mod.py",
                r"
from contextlib import suppress as ignoring
from app.errors import AppError, NotFound, BadRequest
from app.utils import retry
from app import utils

OVERRIDE: type[AppError] | None = None

def declared_module_level():
    raise (OVERRIDE or BadRequest)()

def declared_local(flag):
    error: type[AppError] = NotFound
    raise error()

def fetch():
    raise NotFound()

def via_retry():
    return retry(fetch, 1)

def via_module():
    return utils.retry(fetch)

def aliased_suppress():
    with ignoring(NotFound):
        fetch()
",
            ),
        ];
        let overrides =
            PartialConfig { call_through: Some(vec!["app.utils.retry".into()]), ..PartialConfig::default() };
        let scanned = scan_files(&files, overrides);
        scanned.expect("app.mod:declared_module_level", &["BadRequest"]);
        scanned.expect("app.mod:declared_local", &["NotFound"]);
        scanned.expect("app.mod:via_retry", &["Conflict", "NotFound"]);
        scanned.expect("app.mod:via_module", &["Conflict", "NotFound"]);
        scanned.expect("app.mod:aliased_suppress", &[]);
    }

    /// Spec 4.7: masking by `try` handlers and `contextlib.suppress`.
    #[test]
    fn try_except_masking() {
        let scanned = scan_module(
            r#"
import contextlib
from contextlib import suppress
from fastapi import HTTPException
from app.errors import NotFound, ListingNotFound, Conflict, BadRequest

def raises_all(kind):
    if kind == 1: raise ListingNotFound()
    if kind == 2: raise Conflict()
    raise HTTPException(status_code=400, detail="Inline")

def by_class():
    try:
        raises_all(1)
    except NotFound:
        return None

def by_base_class():
    try:
        raises_all(1)
    except HTTPException:
        return None

def by_exception():
    try:
        raises_all(1)
    except Exception:
        pass

def bare():
    try:
        raises_all(1)
    except:
        pass

def unrelated():
    try:
        raises_all(1)
    except (KeyError, ValueError):
        pass

def tuple_of_classes():
    try:
        raises_all(1)
    except (NotFound, Conflict):
        pass

def reraising_handler():
    try:
        raises_all(1)
    except NotFound as exc:
        if exc:
            raise exc
        return None

def handler_raise():
    try:
        raises_all(1)
    except NotFound:
        raise BadRequest()

def nested_guards():
    try:
        try:
            raises_all(1)
        except Conflict:
            pass
    except NotFound:
        pass

def else_and_finally():
    try:
        pass
    except Exception:
        pass
    else:
        raise Conflict()
    finally:
        raises_all(1)

def raise_in_body():
    try:
        raise Conflict()
    except Conflict:
        pass

def suppressed():
    with contextlib.suppress(NotFound):
        raises_all(1)

def suppressed_imported():
    with suppress(Exception):
        raises_all(1)
"#,
        );
        scanned.expect("app.mod:by_class", &["400:Inline", "Conflict"]);
        scanned.expect("app.mod:by_base_class", &[]);
        scanned.expect("app.mod:by_exception", &[]);
        scanned.expect("app.mod:bare", &[]);
        scanned.expect("app.mod:unrelated", &["400:Inline", "Conflict", "ListingNotFound"]);
        scanned.expect("app.mod:tuple_of_classes", &["400:Inline"]);
        scanned.expect("app.mod:reraising_handler", &["400:Inline", "Conflict", "ListingNotFound"]);
        scanned.expect("app.mod:handler_raise", &["400:Inline", "BadRequest", "Conflict"]);
        scanned.expect("app.mod:nested_guards", &["400:Inline"]);
        scanned.expect("app.mod:else_and_finally", &["400:Inline", "Conflict", "ListingNotFound"]);
        scanned.expect("app.mod:raise_in_body", &[]);
        scanned.expect("app.mod:suppressed", &["400:Inline", "Conflict"]);
        scanned.expect("app.mod:suppressed_imported", &[]);
    }

    /// Spec 4.8: line pragmas, function pragmas and the `ignore` setting.
    #[test]
    fn pragmas_and_ignore() {
        let source = r##"
from fastapi import HTTPException
from app.errors import NotFound, ListingNotFound, Conflict, BadRequest

def raises_all(kind):
    if kind == 1: raise ListingNotFound()
    if kind == 2: raise Conflict()
    raise HTTPException(status_code=500, detail="Inline")

def raise_line():
    raise NotFound()  # errata: ignore

def call_line():
    raises_all(1)  # errata: ignore[NotFound+, 5xx]

def call_line_multiline():
    raises_all(  # errata: ignore[Conflict]
        2,
    )

def function_pragma():  # errata: ignore[409]
    raises_all(1)

def function_all():  # errata: ignore
    raises_all(1)

def caller():
    function_pragma()

def not_a_pragma():
    text = "# errata: ignore"
    raises_all(1)

def bad_pattern():
    raises_all(1)  # errata: ignore[not a pattern]
"##;
        let files = [("app/__init__.py", ""), ("app/errors.py", ERRORS), ("app/mod.py", source)];
        let scanned = scan_default(&files);
        scanned.expect("app.mod:raise_line", &[]);
        scanned.expect("app.mod:call_line", &["Conflict"]);
        scanned.expect("app.mod:call_line_multiline", &["500:Inline", "ListingNotFound"]);
        scanned.expect("app.mod:function_pragma", &["500:Inline", "ListingNotFound"]);
        scanned.expect("app.mod:function_all", &[]);
        scanned.expect("app.mod:caller", &["500:Inline", "ListingNotFound"]);
        scanned.expect("app.mod:not_a_pragma", &["500:Inline", "Conflict", "ListingNotFound"]);
        scanned.expect("app.mod:bad_pattern", &["500:Inline", "Conflict", "ListingNotFound"]);
        assert_eq!(scanned.diagnostics(DiagnosticKind::Pattern), 1);

        let ignore = |patterns: &[&str]| {
            let overrides = PartialConfig {
                ignore: Some(patterns.iter().map(|&pattern| pattern.to_owned()).collect()),
                ..PartialConfig::default()
            };
            scan_files(&files, overrides)
        };
        ignore(&["5xx"]).expect("app.mod:raises_all", &["Conflict", "ListingNotFound"]);
        ignore(&["409", "ListingNotFound"]).expect("app.mod:raises_all", &["500:Inline"]);
        ignore(&["app.errors.NotFound+"]).expect("app.mod:raises_all", &["500:Inline", "Conflict"]);
        ignore(&["app.errors:Conflict"]).expect("app.mod:raises_all", &["500:Inline", "ListingNotFound"]);
        // Spec 4.8: a configured base class is not an error; its name matches nothing, with or without `+`.
        ignore(&["HTTPException"]).expect("app.mod:raises_all", &["500:Inline", "Conflict", "ListingNotFound"]);
        ignore(&["HTTPException+"]).expect("app.mod:raises_all", &["500:Inline", "Conflict", "ListingNotFound"]);
        ignore(&["AppError+"]).expect("app.mod:raises_all", &["500:Inline"]);
        let broken = ignore(&["not a pattern"]);
        broken.expect("app.mod:raises_all", &["500:Inline", "Conflict", "ListingNotFound"]);
        assert_eq!(broken.diagnostics(DiagnosticKind::Pattern), 2);
    }

    /// Spec 4.8: patterns also match codes (screaming-snake).
    #[test]
    fn ignore_by_code() {
        let files = [
            ("app/__init__.py", ""),
            ("app/errors.py", ERRORS),
            (
                "app/mod.py",
                "from app.errors import Conflict, NotFound\n\ndef f(x):\n    if x:\n        raise Conflict()\n    raise NotFound()\n",
            ),
        ];
        let overrides = PartialConfig {
            ignore: Some(vec!["CONFLICT".into()]),
            code_style: Some(crate::config::CodeStyle::ScreamingSnake),
            ..PartialConfig::default()
        };
        scan_files(&files, overrides).expect("app.mod:f", &["NotFound"]);
    }

    /// Spec 4.9: recursion and mutual recursion are ordinary cycles; masks inside cycles still apply.
    #[test]
    fn cycles() {
        let scanned = scan_module(
            r"
from app.errors import NotFound, Conflict

def even(n):
    if n == 0:
        raise NotFound()
    return odd(n - 1)

def odd(n):
    if n == 0:
        raise Conflict()
    return even(n - 1)

def recursive(n):
    return recursive(n - 1)

def guarded(n):
    try:
        return cycle_back(n)
    except NotFound:
        return None

def cycle_back(n):
    if n:
        return guarded(n)
    raise NotFound()
",
        );
        scanned.expect("app.mod:even", &["Conflict", "NotFound"]);
        scanned.expect("app.mod:odd", &["Conflict", "NotFound"]);
        scanned.expect("app.mod:recursive", &[]);
        scanned.expect("app.mod:guarded", &[]);
        scanned.expect("app.mod:cycle_back", &["NotFound"]);
    }
}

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
