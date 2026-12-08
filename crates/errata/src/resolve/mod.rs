//! Name resolution (spec 4.3) and expression typing for receivers (spec 4.6).
//!
//! [`Resolver::eval`] turns a lowered expression into a small set of [`Target`]s: what the expression may denote.
//! Unions are flow-insensitive; every recursion is bounded by [`MAX_DEPTH`].
//!
//! Resolution is memoised and cycle-cut per scope and name (spec 5): module attributes, function locals and
//! parameters, class-body names and class members are each evaluated once per context, and a lookup that reaches
//! itself again (`q = q.where(…)`, `a = b` / `b = a`) contributes nothing on the inner visit instead of
//! re-evaluating. So no input makes resolution superlinear in the number of bindings: a function that reassigns a
//! name k times costs O(k), not O(2^k). Subclass expansion of typed receivers is memoised per (class, attribute),
//! and large target sets are de-duplicated through a hash set rather than by linear search.

pub(crate) mod classes;
mod hierarchy;
pub(crate) mod intern;
pub(crate) mod link;
mod names;
mod typing;

use std::rc::Rc;

use rustc_hash::{FxHashMap, FxHashSet};
use smallvec::SmallVec;

use crate::config::Config;
use crate::resolve::intern::{Interner, Sym};
use crate::resolve::link::{ClassId, FuncId, Program};
use crate::scan::facts::{NONE, Node, NodeId};

/// Bound on resolution recursion (imports of imports, aliases of aliases, nested expressions). Memoisation and
/// cycle cuts already make every name cost one evaluation; this bound only keeps the recursion, which runs on the
/// caller's thread, shallow (a resolution step is about four frames, so chains of about 16 aliases resolve).
pub(crate) const MAX_DEPTH: u32 = 64;
/// Bound on the depth of a class hierarchy: linearizations (and so subclass lists) stop this many bases up.
const MAX_HIERARCHY: u32 = 32;
/// External dotted paths longer than this are not extended further.
const MAX_EXTERNAL_PATH: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Target {
    /// A scanned module (its file).
    Module(u32),
    /// A package prefix without its own file.
    Namespace(Sym),
    Class(ClassId),
    /// An instance of a scanned class. `exact` for `self`: no subclass expansion.
    Instance {
        class: ClassId,
        exact: bool,
    },
    /// What an annotation declares: an instance of the class or a subclass (`x: C`), or with `is_type` the class
    /// or a subclass itself (`x: type[C]`). Used to type receivers; never counted as a raised error class, since
    /// it states what a value may be, not what it is.
    Declared {
        class: ClassId,
        is_type: bool,
    },
    /// A scanned function in a context class. `bound`: the first parameter is already supplied.
    Func {
        func: FuncId,
        ctx: ClassId,
        bound: bool,
    },
    /// Something outside the scanned tree, by dotted path (`fastapi.HTTPException`; builtins by bare name).
    External(Sym),
    Str(Sym),
    Int(i32),
    /// A parameter of a scanned function.
    Param {
        func: FuncId,
        index: u16,
    },
    /// `super()` inside a method of `after`, analysed in context `ctx`.
    Super {
        ctx: ClassId,
        after: ClassId,
    },
    /// A name bound to an annotation-shaped value (`Alias = Annotated[Service, …]`, `Alias = A | B`,
    /// `type Alias = …`): a type alias, read only by [`Resolver::annotation`]. `class_body` is the class whose body
    /// binds it, or [`NONE`] at module level.
    Alias {
        file: u32,
        class_body: ClassId,
        node: NodeId,
    },
}

pub(crate) type Targets = SmallVec<[Target; 4]>;

/// Where an expression is evaluated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Scope {
    pub(crate) file: u32,
    /// Innermost function, or [`NONE`] at module or class level.
    pub(crate) func: FuncId,
    /// Class whose body is being evaluated, or [`NONE`].
    pub(crate) class_body: ClassId,
    /// Context class: what `self` / `cls` denote.
    pub(crate) ctx: ClassId,
}

impl Scope {
    pub(crate) fn module(file: u32) -> Self {
        Self { file, func: NONE, class_body: NONE, ctx: NONE }
    }
}

/// Interned names the analysis looks for.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Names {
    pub(crate) init: Sym,
    pub(crate) call: Sym,
    pub(crate) status_code: Sym,
    pub(crate) detail: Sym,
}

pub(crate) fn push_unique(out: &mut Targets, target: Target) {
    if !out.contains(&target) {
        out.push(target);
    }
}

/// Below this many targets a linear search de-duplicates faster than hashing.
const LINEAR_DEDUP: usize = 32;

/// `out ∪= items`, in order, without duplicates; linear for small sets, hashed for large ones (subclass fan-out
/// can reach thousands of methods).
pub(crate) fn extend_unique(out: &mut Targets, items: &[Target]) {
    if out.len() + items.len() <= LINEAR_DEDUP {
        for &item in items {
            push_unique(out, item);
        }
        return;
    }
    let mut seen: FxHashSet<Target> = out.iter().copied().collect();
    for &item in items {
        if seen.insert(item) {
            out.push(item);
        }
    }
}

/// What a memoised lookup is about. Each key is evaluated once; while it is being evaluated, reaching it again
/// yields nothing (the cycle cut).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum MemoKey {
    /// A function's parameters and local bindings of a name, in a context class.
    Local { func: FuncId, name: Sym, ctx: ClassId },
    /// A class body's bindings of a name, in a context class.
    ClassBody { class: ClassId, name: Sym, ctx: ClassId },
    /// An attribute looked up along a class's linearization.
    Member { class: ClassId, attr: Sym, instance: bool, ctx: ClassId },
}

#[derive(Debug, Clone)]
enum Memo {
    InProgress,
    Done(Rc<[Target]>),
}

#[derive(Debug)]
pub(crate) struct Resolver<'p> {
    pub(crate) program: &'p Program,
    pub(crate) strings: Interner,
    pub(crate) names: Names,
    module_attrs: FxHashMap<(u32, Sym), Targets>,
    /// Scanned direct bases of each class, in order.
    pub(crate) bases: Vec<SmallVec<[ClassId; 2]>>,
    /// External direct bases of each class (dotted paths).
    pub(crate) external_bases: Vec<SmallVec<[Sym; 1]>>,
    /// Depth-first, left-to-right linearization of each class, itself first, duplicates dropped.
    pub(crate) lin: Vec<Vec<ClassId>>,
    /// Transitive scanned subclasses of each class, sorted by id.
    pub(crate) descendants: Vec<Vec<ClassId>>,
    /// The configured `base-classes`, interned.
    pub(crate) base_class_syms: FxHashSet<Sym>,
    /// Scanned classes that are themselves one of the configured `base-classes`.
    pub(crate) is_base_class: Vec<bool>,
    /// The configured `call-through` callables, interned.
    pub(crate) call_through_syms: FxHashSet<Sym>,
    call_through_funcs: FxHashSet<FuncId>,
    scratch: String,
    memo: FxHashMap<MemoKey, Memo>,
    /// Methods named `attr` along every scanned subclass of a class: independent of the call site.
    expansions: FxHashMap<(ClassId, Sym, bool), Rc<[Target]>>,
    /// Classes listing `typing.Protocol` (or `typing_extensions.Protocol`) among their direct bases.
    pub(crate) is_protocol: Vec<bool>,
    /// Non-protocol classes that define or inherit every method a protocol declares, per protocol.
    implementers: FxHashMap<ClassId, Rc<[ClassId]>>,
}

impl<'p> Resolver<'p> {
    pub(crate) fn new(program: &'p Program, mut strings: Interner, config: &Config) -> Self {
        let names = Names {
            init: strings.intern("__init__"),
            call: strings.intern("__call__"),
            status_code: strings.intern("status_code"),
            detail: strings.intern("detail"),
        };
        let base_class_syms = config.base_classes.iter().map(|path| strings.intern(path)).collect();
        let call_through_syms = config.call_through.iter().map(|path| strings.intern(path)).collect();
        let class_count = program.classes.len();
        let mut resolver = Resolver {
            program,
            strings,
            names,
            module_attrs: FxHashMap::default(),
            bases: Vec::new(),
            external_bases: Vec::new(),
            lin: (0..class_count as ClassId).map(|class| vec![class]).collect(),
            descendants: vec![Vec::new(); class_count],
            base_class_syms,
            is_base_class: vec![false; class_count],
            call_through_syms,
            call_through_funcs: FxHashSet::default(),
            scratch: String::new(),
            memo: FxHashMap::default(),
            expansions: FxHashMap::default(),
            is_protocol: vec![false; class_count],
            implementers: FxHashMap::default(),
        };
        resolver.build_hierarchy();
        resolver.find_call_through_funcs();
        resolver
    }

    fn node(&self, file: u32, node: NodeId) -> Node {
        self.program.files.get(file as usize).map_or(Node::Other, |facts| facts.node(node))
    }

    /// `module.qualname` of a scanned class or function, interned (for `base-classes` / `call-through`).
    pub(crate) fn dotted_path(&mut self, file: u32, qualname: Sym) -> Sym {
        self.scratch.clear();
        self.scratch.push_str(self.strings.get(self.program.files[file as usize].module));
        self.scratch.push('.');
        self.scratch.push_str(self.strings.get(qualname));
        let text = std::mem::take(&mut self.scratch);
        let sym = self.strings.intern(&text);
        self.scratch = text;
        sym
    }

    fn join(&mut self, prefix: Sym, attr: Sym) -> Option<Sym> {
        let prefix_text = self.strings.get(prefix);
        if prefix_text.len() > MAX_EXTERNAL_PATH {
            return None;
        }
        self.scratch.clear();
        self.scratch.push_str(prefix_text);
        self.scratch.push('.');
        self.scratch.push_str(self.strings.get(attr));
        let text = std::mem::take(&mut self.scratch);
        let sym = self.strings.intern(&text);
        self.scratch = text;
        Some(sym)
    }

    /// The last dotted segment of an external path.
    pub(crate) fn last_segment(&self, path: Sym) -> &str {
        let text = self.strings.get(path);
        text.rsplit('.').next().unwrap_or(text)
    }

    pub(crate) fn eval(&mut self, scope: Scope, node: NodeId, depth: u32, out: &mut Targets) {
        if depth > MAX_DEPTH || node == NONE {
            return;
        }
        match self.node(scope.file, node) {
            Node::Name(name) => self.lookup_name(scope, name, depth + 1, out),
            Node::Attr(base, attr) => {
                let mut bases = Targets::new();
                self.eval(scope, base, depth + 1, &mut bases);
                for target in bases {
                    self.member(target, attr, depth + 1, out);
                }
            }
            Node::Call(call) => {
                let Some(record) = self.program.files[scope.file as usize].call(call).copied() else { return };
                let mut callees = Targets::new();
                self.eval(scope, record.callee, depth + 1, &mut callees);
                for callee in callees {
                    self.call_result(scope, callee, call, depth + 1, out);
                }
            }
            Node::Str(text) => push_unique(out, Target::Str(text)),
            Node::Int(value) => push_unique(out, Target::Int(value)),
            Node::Alt(start, len) => {
                let items: SmallVec<[NodeId; 4]> =
                    self.program.files[scope.file as usize].list(start, len).iter().copied().collect();
                for item in items {
                    self.eval(scope, item, depth + 1, out);
                }
            }
            Node::Await(value) => self.eval(scope, value, depth + 1, out),
            Node::Tuple(..) | Node::Subscript(..) | Node::BitOr(..) | Node::NoneLit | Node::Other => {}
        }
    }

    /// Is a target one of the configured `base-classes`?
    pub(crate) fn is_base_class_target(&self, target: Target) -> bool {
        match target {
            Target::External(path) => self.base_class_syms.contains(&path),
            Target::Class(class) => self.is_base_class[class as usize],
            _ => false,
        }
    }

    /// Callables a call site resolves to (spec 4.6 callee table).
    pub(crate) fn callees(&mut self, scope: Scope, callee: NodeId, out: &mut SmallVec<[Callee; 4]>) -> Resolution {
        let mut targets = Targets::new();
        self.eval(scope, callee, 0, &mut targets);
        let mut resolution = Resolution::default();
        for target in targets {
            match target {
                Target::Func { func, ctx, bound } => {
                    resolution.resolved = true;
                    resolution.call_through |= self.call_through_funcs.contains(&func);
                    push_callee(out, Callee { func, ctx, bound });
                }
                Target::Class(class) | Target::Declared { class, is_type: true } => {
                    resolution.resolved = true;
                    if let Some(init) = self.find_method(class, self.names.init) {
                        push_callee(out, Callee { func: init, ctx: class, bound: true });
                    }
                }
                Target::Instance { .. } | Target::Declared { is_type: false, .. } => {
                    let mut methods = Targets::new();
                    self.member(target, self.names.call, 0, &mut methods);
                    for method in methods {
                        if let Target::Func { func, ctx, bound } = method {
                            resolution.resolved = true;
                            push_callee(out, Callee { func, ctx, bound });
                        }
                    }
                }
                Target::External(path) => resolution.call_through |= self.call_through_syms.contains(&path),
                _ => {}
            }
        }
        if out.len() > LINEAR_DEDUP {
            let mut seen: FxHashSet<Callee> = FxHashSet::default();
            out.retain(|callee| seen.insert(*callee));
        }
        resolution
    }

    /// Scanned functions named by `call-through` (by `module.qualname`).
    fn find_call_through_funcs(&mut self) {
        let paths = self.call_through_syms.clone();
        self.call_through_funcs = self.scanned_functions_named(&paths);
    }

    /// Scanned functions whose dotted path (`module.qualname`) is in `paths`.
    pub(crate) fn scanned_functions_named(&mut self, paths: &FxHashSet<Sym>) -> FxHashSet<FuncId> {
        let mut found = FxHashSet::default();
        if paths.is_empty() {
            return found;
        }
        let last_segments: FxHashSet<String> = paths.iter().map(|&path| self.last_segment(path).to_owned()).collect();
        for func in 0..self.program.funcs.len() as FuncId {
            let facts = self.program.func(func);
            if !last_segments.contains(self.strings.get(facts.name)) {
                continue;
            }
            let qualname = facts.qualname;
            let path = self.dotted_path(self.program.func_file(func), qualname);
            if paths.contains(&path) {
                found.insert(func);
            }
        }
        found
    }
}

/// How a call site resolved.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Resolution {
    /// To at least one scanned function or class.
    pub(crate) resolved: bool,
    /// To one of the `call-through` callables.
    pub(crate) call_through: bool,
}

/// A resolved callee.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Callee {
    pub(crate) func: FuncId,
    pub(crate) ctx: ClassId,
    /// The first parameter (`self` / `cls`) is supplied by the receiver.
    pub(crate) bound: bool,
}

/// Linear de-duplication for the usual handful of callees; past [`LINEAR_DEDUP`] (subclass fan-out), duplicates
/// are removed once at the end of [`Resolver::callees`].
fn push_callee(out: &mut SmallVec<[Callee; 4]>, callee: Callee) {
    if out.len() >= LINEAR_DEDUP || !out.contains(&callee) {
        out.push(callee);
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod builtin_tests {
    use crate::testing::{ERRORS, scan_default};

    /// A module-level name bound to something untracked is not mistaken for the builtin of the same name.
    #[test]
    fn bound_names_are_not_builtins() {
        let source = r"
import logging
from app.errors import NotFound

Exception = make_exception_type()

def f():
    try:
        raise NotFound()
    except Exception:
        pass
";
        let scanned = scan_default(&[("app/errors.py", ERRORS), ("app/mod.py", source)]);
        scanned.expect("app.mod:f", &["NotFound"]);
    }
}
