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
pub(crate) mod intern;
pub(crate) mod link;

use std::rc::Rc;

use rustc_hash::{FxHashMap, FxHashSet};
use smallvec::SmallVec;

use crate::config::Config;
use crate::resolve::intern::{Interner, Sym};
use crate::resolve::link::{ClassId, FuncId, Program};
use crate::scan::facts::{
    Bind, FLAG_CLASSMETHOD, FLAG_PROPERTY, FLAG_STATIC, NONE, Node, NodeId, ParamKind, bindings_of,
};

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

    // ---------------------------------------------------------------------------------------------------------
    // Class hierarchy.

    fn build_hierarchy(&mut self) {
        let count = self.program.classes.len();
        self.bases = vec![SmallVec::new(); count];
        self.external_bases = vec![SmallVec::new(); count];
        for class in 0..count as ClassId {
            let file = self.program.class_file(class);
            let facts = self.program.class(class);
            let scope =
                Scope { file, func: self.program.global_func(file, facts.parent_func), class_body: NONE, ctx: NONE };
            let base_nodes: SmallVec<[NodeId; 4]> = facts.bases.iter().copied().collect();
            for base in base_nodes {
                let mut targets = Targets::new();
                self.eval_base(scope, base, &mut targets);
                for target in targets {
                    match target {
                        Target::Class(base) if base != class => {
                            if !self.bases[class as usize].contains(&base) {
                                self.bases[class as usize].push(base);
                            }
                        }
                        Target::External(path) if !self.external_bases[class as usize].contains(&path) => {
                            self.external_bases[class as usize].push(path);
                        }
                        _ => {}
                    }
                }
            }
            let qualname = facts.qualname;
            let path = self.dotted_path(file, qualname);
            self.is_base_class[class as usize] = self.base_class_syms.contains(&path);
        }
        for class in 0..count {
            let mut order = Vec::new();
            let mut seen = FxHashSet::default();
            self.linearize(class as ClassId, &mut order, &mut seen, 0);
            self.lin[class] = order;
        }
        // Subclasses are the inverse of the (depth-bounded) linearizations, so `descendants` agrees with `lin` and
        // costs O(classes × MAX_DEPTH) even for a pathological chain. Classes are visited in id order, so every
        // list comes out sorted.
        for class in 0..count {
            let mut position = 1;
            while let Some(&ancestor) = self.lin[class].get(position) {
                position += 1;
                self.descendants[ancestor as usize].push(class as ClassId);
            }
        }
        let protocol_paths =
            [self.strings.intern("typing.Protocol"), self.strings.intern("typing_extensions.Protocol")];
        for class in 0..count {
            self.is_protocol[class] = self.external_bases[class].iter().any(|path| protocol_paths.contains(path));
        }
    }

    /// A base expression: `C`, `mod.C`, `C[T]` (generic), `Generic[T]`, `Protocol[T]`.
    fn eval_base(&mut self, scope: Scope, node: NodeId, out: &mut Targets) {
        match self.node(scope.file, node) {
            Node::Subscript(value, _) => self.eval(scope, value, 0, out),
            _ => self.eval(scope, node, 0, out),
        }
    }

    /// Method names a protocol declares or inherits from parent protocols (data members do not count).
    fn protocol_methods(&self, protocol: ClassId) -> SmallVec<[Sym; 8]> {
        let mut names: SmallVec<[Sym; 8]> = SmallVec::new();
        for &ancestor in &self.lin[protocol as usize] {
            if !self.is_protocol[ancestor as usize] {
                continue;
            }
            for &(name, bind) in &self.program.class(ancestor).members {
                if matches!(bind, Bind::Func(_)) && !names.contains(&name) {
                    names.push(name);
                }
            }
        }
        names
    }

    /// Scanned non-protocol classes that define or inherit every method `protocol` declares (spec 4.6).
    fn implementers(&mut self, protocol: ClassId) -> Rc<[ClassId]> {
        if let Some(found) = self.implementers.get(&protocol) {
            return found.clone();
        }
        let methods = self.protocol_methods(protocol);
        let list: Rc<[ClassId]> = if methods.is_empty() {
            Rc::from(Vec::new())
        } else {
            (0..self.program.classes.len() as ClassId)
                .filter(|&class| !self.is_protocol[class as usize])
                .filter(|&class| methods.iter().all(|&name| self.find_method(class, name).is_some()))
                .collect()
        };
        self.implementers.insert(protocol, list.clone());
        list
    }

    fn linearize(&self, class: ClassId, order: &mut Vec<ClassId>, seen: &mut FxHashSet<ClassId>, depth: u32) {
        if depth > MAX_HIERARCHY || !seen.insert(class) {
            return;
        }
        order.push(class);
        for &base in &self.bases[class as usize] {
            self.linearize(base, order, seen, depth + 1);
        }
    }

    /// External ancestors of a class (dotted paths), over its whole linearization.
    pub(crate) fn external_ancestors(&self, class: ClassId) -> SmallVec<[Sym; 2]> {
        let mut out = SmallVec::new();
        for &ancestor in &self.lin[class as usize] {
            for &path in &self.external_bases[ancestor as usize] {
                if !out.contains(&path) {
                    out.push(path);
                }
            }
        }
        out
    }

    /// A method named `name` along `class`'s linearization.
    pub(crate) fn find_method(&self, class: ClassId, name: Sym) -> Option<FuncId> {
        for &ancestor in self.lin.get(class as usize)? {
            let file = self.program.class_file(ancestor);
            let members = &self.program.class(ancestor).members;
            let binds = bindings_of(members, name);
            if binds.is_empty() {
                continue;
            }
            return binds.iter().find_map(|(_, bind)| match bind {
                Bind::Func(local) => Some(self.program.global_func(file, *local)),
                _ => None,
            });
        }
        None
    }

    // ---------------------------------------------------------------------------------------------------------
    // Names.

    /// What a module-level name of `file` denotes (also used for `module.attr`).
    pub(crate) fn module_attr(&mut self, file: u32, name: Sym, depth: u32) -> Targets {
        if let Some(cached) = self.module_attrs.get(&(file, name)) {
            return cached.clone();
        }
        self.module_attrs.insert((file, name), Targets::new());
        let mut out = Targets::new();
        if depth <= MAX_DEPTH {
            let facts = &self.program.files[file as usize];
            let binds: SmallVec<[Bind; 2]> = bindings_of(&facts.bindings, name).iter().map(|(_, bind)| *bind).collect();
            for bind in binds {
                self.eval_bind(Scope::module(file), bind, depth + 1, &mut out);
            }
            if out.is_empty() {
                let stars: SmallVec<[Sym; 2]> = self.program.files[file as usize].stars.iter().copied().collect();
                for star in stars {
                    if let Some(&star_file) = self.program.modules.get(&star) {
                        for target in self.module_attr(star_file, name, depth + 1) {
                            push_unique(&mut out, target);
                        }
                    }
                }
            }
            if out.is_empty() {
                let module = self.program.files[file as usize].module;
                self.submodule(module, name, &mut out);
            }
        }
        self.module_attrs.insert((file, name), out.clone());
        out
    }

    /// `package.name` as a scanned module or namespace package.
    fn submodule(&mut self, package: Sym, name: Sym, out: &mut Targets) {
        if let Some(path) = self.join(package, name) {
            if let Some(&file) = self.program.modules.get(&path) {
                push_unique(out, Target::Module(file));
            } else if self.program.namespaces.contains(&path) {
                push_unique(out, Target::Namespace(path));
            }
        }
    }

    fn module_target(&self, module: Sym) -> Target {
        if let Some(&file) = self.program.modules.get(&module) {
            Target::Module(file)
        } else if self.program.namespaces.contains(&module) {
            Target::Namespace(module)
        } else {
            Target::External(module)
        }
    }

    fn import_from(&mut self, module: Sym, name: Sym, depth: u32, out: &mut Targets) {
        if let Some(&file) = self.program.modules.get(&module) {
            for target in self.module_attr(file, name, depth + 1) {
                push_unique(out, target);
            }
        } else if self.program.namespaces.contains(&module) {
            self.submodule(module, name, out);
        } else if let Some(path) = self.join(module, name) {
            push_unique(out, Target::External(path));
        }
    }

    /// Context class of a function referenced lexically from `scope`: the closure's context when both belong to
    /// the same class, the function's own class otherwise.
    fn lexical_ctx(&self, func: FuncId, scope: Scope) -> ClassId {
        let owner = self.program.owner[func as usize];
        if owner == NONE {
            return NONE;
        }
        let scope_owner = if scope.func == NONE {
            scope.class_body
        } else {
            self.program.owner.get(scope.func as usize).copied().unwrap_or(NONE)
        };
        if scope_owner == owner && scope.ctx != NONE { scope.ctx } else { owner }
    }

    pub(crate) fn eval_bind(&mut self, scope: Scope, bind: Bind, depth: u32, out: &mut Targets) {
        match bind {
            Bind::Module(module) => push_unique(out, self.module_target(module)),
            Bind::From(module, name) => self.import_from(module, name, depth, out),
            Bind::Func(local) => {
                let func = self.program.global_func(scope.file, local);
                let ctx = self.lexical_ctx(func, scope);
                push_unique(out, Target::Func { func, ctx, bound: false });
            }
            Bind::Class(local) => push_unique(out, Target::Class(self.program.global_class(scope.file, local))),
            Bind::Value(node) if scope.func == NONE && self.is_annotation_shaped(scope.file, node) => {
                push_unique(out, Target::Alias { file: scope.file, class_body: scope.class_body, node });
            }
            Bind::Value(node) => self.eval(scope, node, depth + 1, out),
            Bind::Annot(node) => self.annotation(scope, node, depth + 1, out),
            Bind::Unknown => {}
        }
    }

    /// A module- or class-level value that can only be a type alias: a subscript (`Annotated[…]`, `Optional[…]`,
    /// `list[…]`) or a union (`A | B`). Anything else is evaluated as a value.
    fn is_annotation_shaped(&self, file: u32, node: NodeId) -> bool {
        matches!(self.node(file, node), Node::Subscript(..) | Node::BitOr(..))
    }

    /// Is `name` bound locally in `func` (a parameter or local binding, not declared global)?
    pub(crate) fn is_local(&self, func: FuncId, name: Sym) -> bool {
        if func == NONE {
            return false;
        }
        let facts = self.program.func(func);
        !facts.globals.contains(&name)
            && (facts.params.iter().any(|param| param.name == name) || !bindings_of(&facts.locals, name).is_empty())
    }

    /// Evaluate `key` once: the first call computes it with `compute`, later calls reuse the result, and a call
    /// made while `key` is being computed (a cycle) contributes nothing.
    fn memoised(&mut self, key: MemoKey, out: &mut Targets, compute: impl FnOnce(&mut Self, &mut Targets)) {
        match self.memo.get(&key) {
            Some(Memo::Done(found)) => {
                let found = found.clone();
                extend_unique(out, &found);
                return;
            }
            Some(Memo::InProgress) => return,
            None => {}
        }
        self.memo.insert(key, Memo::InProgress);
        let mut found = Targets::new();
        compute(self, &mut found);
        extend_unique(out, &found);
        self.memo.insert(key, Memo::Done(Rc::from(found.as_slice())));
    }

    pub(crate) fn lookup_name(&mut self, scope: Scope, name: Sym, depth: u32, out: &mut Targets) {
        if depth > MAX_DEPTH {
            return;
        }
        if scope.class_body != NONE {
            let class = scope.class_body;
            let file = self.program.class_file(class);
            let facts = self.program.class(class);
            if !bindings_of(&facts.members, name).is_empty() {
                let class_scope = Scope {
                    file,
                    func: self.program.global_func(file, facts.parent_func),
                    class_body: class,
                    ctx: scope.ctx,
                };
                let key = MemoKey::ClassBody { class, name, ctx: scope.ctx };
                self.memoised(key, out, |resolver, found| {
                    let binds: SmallVec<[Bind; 2]> = bindings_of(&resolver.program.class(class).members, name)
                        .iter()
                        .map(|(_, bind)| *bind)
                        .collect();
                    for bind in binds {
                        resolver.eval_bind(class_scope, bind, depth + 1, found);
                    }
                });
                return;
            }
        }
        let mut func = scope.func;
        while func != NONE {
            let facts = self.program.func(func);
            if !facts.globals.contains(&name)
                && (facts.params.iter().any(|param| param.name == name) || !bindings_of(&facts.locals, name).is_empty())
            {
                let key = MemoKey::Local { func, name, ctx: scope.ctx };
                self.memoised(key, out, |resolver, found| {
                    let facts = resolver.program.func(func);
                    let params: SmallVec<[u16; 1]> = facts
                        .params
                        .iter()
                        .enumerate()
                        .filter(|(_, param)| param.name == name)
                        .map(|(index, _)| index as u16)
                        .collect();
                    let binds: SmallVec<[Bind; 2]> =
                        bindings_of(&facts.locals, name).iter().map(|(_, bind)| *bind).collect();
                    for index in params {
                        resolver.param_target(scope, func, index, depth, found);
                    }
                    let local_scope = Scope { file: scope.file, func, class_body: NONE, ctx: scope.ctx };
                    for bind in binds {
                        resolver.eval_bind(local_scope, bind, depth + 1, found);
                    }
                });
                return;
            }
            func = self.program.parent_func(func);
        }
        let targets = self.module_attr(scope.file, name, depth + 1);
        if targets.is_empty() {
            // Not bound anywhere in the module: a builtin (`Exception`, `super`, `type`), by bare name. A name the
            // module binds to something untracked (`logger = logging.getLogger()`) is not a builtin.
            if bindings_of(&self.program.files[scope.file as usize].bindings, name).is_empty() {
                push_unique(out, Target::External(name));
            }
        } else {
            for target in targets {
                push_unique(out, target);
            }
        }
    }

    fn param_target(&mut self, scope: Scope, func: FuncId, index: u16, depth: u32, out: &mut Targets) {
        let facts = self.program.func(func);
        let Some(param) = facts.params.get(index as usize).copied() else { return };
        let is_method = facts.class != NONE && !facts.has(FLAG_STATIC);
        if is_method && index == 0 && matches!(param.kind, ParamKind::PositionalOnly | ParamKind::Regular) {
            let ctx = if scope.ctx == NONE { self.program.defining_class(func) } else { scope.ctx };
            if facts.has(FLAG_CLASSMETHOD) {
                push_unique(out, Target::Class(ctx));
            } else {
                push_unique(out, Target::Instance { class: ctx, exact: true });
            }
            return;
        }
        push_unique(out, Target::Param { func, index });
        if param.annotation != NONE
            && matches!(param.kind, ParamKind::PositionalOnly | ParamKind::Regular | ParamKind::KeywordOnly)
        {
            let annotation_scope = self.annotation_scope(func, scope.ctx);
            self.annotation(annotation_scope, param.annotation, depth + 1, out);
        }
    }

    /// Where a function's annotations and defaults are evaluated: its defining scope.
    pub(crate) fn annotation_scope(&self, func: FuncId, ctx: ClassId) -> Scope {
        Scope {
            file: self.program.func_file(func),
            func: self.program.parent_func(func),
            class_body: self.program.defining_class(func),
            ctx,
        }
    }

    // ---------------------------------------------------------------------------------------------------------
    // Expressions.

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

    fn call_result(&mut self, scope: Scope, callee: Target, call: u32, depth: u32, out: &mut Targets) {
        match callee {
            Target::Class(class) => push_unique(out, Target::Instance { class, exact: false }),
            Target::Declared { class, is_type: true } => push_unique(out, Target::Declared { class, is_type: false }),
            Target::Func { func, ctx, .. } => {
                let returns = self.program.func(func).returns;
                if returns != NONE {
                    let annotation_scope = self.annotation_scope(func, ctx);
                    self.annotation(annotation_scope, returns, depth + 1, out);
                }
            }
            Target::External(path) => match self.strings.get(path) {
                "super" => {
                    let after = if scope.func == NONE { NONE } else { self.program.owner[scope.func as usize] };
                    if after != NONE {
                        let ctx = if scope.ctx == NONE { after } else { scope.ctx };
                        push_unique(out, Target::Super { ctx, after });
                    }
                }
                "type" => {
                    let file = &self.program.files[scope.file as usize];
                    let Some(record) = file.call(call) else { return };
                    let Some(first) = file.call_args(record).first().copied() else { return };
                    if !first.keyword.is_none() {
                        return;
                    }
                    let mut values = Targets::new();
                    self.eval(scope, first.value, depth + 1, &mut values);
                    for value in values {
                        match value {
                            Target::Instance { class, .. } => push_unique(out, Target::Class(class)),
                            Target::Declared { class, is_type: false } => {
                                push_unique(out, Target::Declared { class, is_type: true });
                            }
                            _ => {}
                        }
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }

    pub(crate) fn member(&mut self, target: Target, attr: Sym, depth: u32, out: &mut Targets) {
        if depth > MAX_DEPTH {
            return;
        }
        match target {
            Target::Module(file) => {
                for found in self.module_attr(file, attr, depth + 1) {
                    push_unique(out, found);
                }
            }
            Target::Namespace(path) => self.submodule(path, attr, out),
            Target::Class(class) => self.class_member(class, attr, false, class, depth, out),
            Target::Instance { class, exact } => self.typed_member(class, attr, true, !exact, depth, out),
            Target::Declared { class, is_type } => self.typed_member(class, attr, !is_type, true, depth, out),
            Target::External(path) => {
                if let Some(joined) = self.join(path, attr) {
                    push_unique(out, Target::External(joined));
                }
            }
            Target::Super { ctx, after } => {
                let lin = self.lin[ctx as usize].clone();
                let start = lin.iter().position(|&class| class == after).map_or(lin.len(), |index| index + 1);
                for &ancestor in &lin[start..] {
                    let binds = bindings_of(&self.program.class(ancestor).members, attr);
                    if binds.is_empty() {
                        continue;
                    }
                    let file = self.program.class_file(ancestor);
                    for &(_, bind) in binds {
                        if let Bind::Func(local) = bind {
                            let func = self.program.global_func(file, local);
                            let bound = !self.program.func(func).has(FLAG_STATIC);
                            push_unique(out, Target::Func { func, ctx, bound });
                        }
                    }
                    return;
                }
            }
            Target::Str(_) | Target::Int(_) | Target::Func { .. } | Target::Param { .. } | Target::Alias { .. } => {}
        }
    }

    /// A member of a typed value: along `class`, and with `expand` the methods along every scanned subclass too.
    fn typed_member(&mut self, class: ClassId, attr: Sym, instance: bool, expand: bool, depth: u32, out: &mut Targets) {
        if self.is_protocol[class as usize] {
            // A protocol receiver: the method of every class that matches the protocol structurally.
            let expansion = self.expansion(class, attr, instance, depth, true);
            extend_unique(out, &expansion);
            return;
        }
        let mut own = Targets::new();
        self.class_member(class, attr, instance, class, depth, &mut own);
        let found_method = own.iter().any(|target| matches!(target, Target::Func { .. }));
        extend_unique(out, &own);
        if expand && found_method {
            let expansion = self.expansion(class, attr, instance, depth, false);
            extend_unique(out, &expansion);
        }
    }

    /// The methods named `attr` of every scanned subclass of `class` (or, for a protocol, of every class matching
    /// it), each in its own context. Memoised: the list does not depend on the call site.
    fn expansion(&mut self, class: ClassId, attr: Sym, instance: bool, depth: u32, protocol: bool) -> Rc<[Target]> {
        let key = (class, attr, instance);
        if let Some(found) = self.expansions.get(&key) {
            return found.clone();
        }
        self.expansions.insert(key, Rc::from(Vec::new()));
        let classes: Rc<[ClassId]> =
            if protocol { self.implementers(class) } else { Rc::from(self.descendants[class as usize].as_slice()) };
        let mut list = Targets::new();
        for &subclass in classes.iter() {
            let mut methods = Targets::new();
            self.class_member(subclass, attr, instance, subclass, depth, &mut methods);
            methods.retain(|method| matches!(method, Target::Func { .. }));
            extend_unique(&mut list, &methods);
        }
        let list: Rc<[Target]> = Rc::from(list.as_slice());
        self.expansions.insert(key, list.clone());
        list
    }

    /// `attr` looked up along `class`'s linearization; `instance` for attribute access on an instance.
    pub(crate) fn class_member(
        &mut self,
        class: ClassId,
        attr: Sym,
        instance: bool,
        ctx: ClassId,
        depth: u32,
        out: &mut Targets,
    ) {
        let key = MemoKey::Member { class, attr, instance, ctx };
        self.memoised(key, out, |resolver, found| {
            resolver.class_member_uncached(class, attr, instance, ctx, depth, found);
        });
    }

    fn class_member_uncached(
        &mut self,
        class: ClassId,
        attr: Sym,
        instance: bool,
        ctx: ClassId,
        depth: u32,
        out: &mut Targets,
    ) {
        // Indexed rather than iterated: the body needs `&mut self`, and cloning the list per lookup is churn.
        let mut position = 0;
        while let Some(&ancestor) = self.lin[class as usize].get(position) {
            position += 1;
            let file = self.program.class_file(ancestor);
            let facts = self.program.class(ancestor);
            let binds: SmallVec<[Bind; 2]> = bindings_of(&facts.members, attr).iter().map(|(_, bind)| *bind).collect();
            if !binds.is_empty() {
                let class_scope =
                    Scope { file, func: self.program.global_func(file, facts.parent_func), class_body: ancestor, ctx };
                for bind in binds {
                    match bind {
                        Bind::Func(local) => {
                            let func = self.program.global_func(file, local);
                            let function = self.program.func(func);
                            if instance && function.has(FLAG_PROPERTY) {
                                if function.returns != NONE {
                                    let annotation_scope = self.annotation_scope(func, ctx);
                                    self.annotation(annotation_scope, function.returns, depth + 1, out);
                                }
                            } else {
                                let bound =
                                    if instance { !function.has(FLAG_STATIC) } else { function.has(FLAG_CLASSMETHOD) };
                                push_unique(out, Target::Func { func, ctx, bound });
                            }
                        }
                        other => self.eval_bind(class_scope, other, depth + 1, out),
                    }
                }
                return;
            }
            if instance && let Some(init) = self.direct_method(ancestor, self.names.init) {
                let attrs: SmallVec<[(NodeId, bool); 2]> = self
                    .program
                    .func(init)
                    .self_attrs
                    .iter()
                    .filter(|(name, _, _)| *name == attr)
                    .map(|&(_, node, is_annotation)| (node, is_annotation))
                    .collect();
                if !attrs.is_empty() {
                    let init_scope = Scope { file, func: init, class_body: NONE, ctx };
                    for (node, is_annotation) in attrs {
                        if is_annotation {
                            self.annotation(init_scope, node, depth + 1, out);
                        } else {
                            self.eval(init_scope, node, depth + 1, out);
                        }
                    }
                    return;
                }
            }
        }
    }

    /// A method defined directly in `class` (not inherited).
    pub(crate) fn direct_method(&self, class: ClassId, name: Sym) -> Option<FuncId> {
        let file = self.program.class_file(class);
        bindings_of(&self.program.class(class).members, name).iter().find_map(|(_, bind)| match bind {
            Bind::Func(local) => Some(self.program.global_func(file, *local)),
            _ => None,
        })
    }

    /// Types an annotation denotes: instances of scanned classes (classes for `type[C]`).
    pub(crate) fn annotation(&mut self, scope: Scope, node: NodeId, depth: u32, out: &mut Targets) {
        if depth > MAX_DEPTH || node == NONE {
            return;
        }
        match self.node(scope.file, node) {
            Node::Name(_) | Node::Attr(..) => {
                let mut targets = Targets::new();
                self.eval(scope, node, depth + 1, &mut targets);
                for target in targets {
                    match target {
                        Target::Class(class) => push_unique(out, Target::Declared { class, is_type: false }),
                        Target::Alias { file, class_body, node } => {
                            let alias_scope = Scope { file, func: NONE, class_body, ctx: scope.ctx };
                            self.annotation(alias_scope, node, depth + 1, out);
                        }
                        _ => {}
                    }
                }
            }
            Node::Subscript(value, slice) => {
                let mut heads = Targets::new();
                self.eval(scope, value, depth + 1, &mut heads);
                let elements: SmallVec<[NodeId; 4]> = if let Node::Tuple(start, len) = self.node(scope.file, slice) {
                    self.program.files[scope.file as usize].list(start, len).iter().copied().collect()
                } else {
                    smallvec::smallvec![slice]
                };
                for head in heads {
                    match head {
                        Target::Alias { file, class_body, node } => {
                            // A generic alias (`Repo = Repository[T]`, then `Repo[Item]`): its own annotation.
                            let alias_scope = Scope { file, func: NONE, class_body, ctx: scope.ctx };
                            self.annotation(alias_scope, node, depth + 1, out);
                        }
                        Target::External(path) => match self.last_segment(path) {
                            "Optional" | "Union" => {
                                for &element in &elements {
                                    self.annotation(scope, element, depth + 1, out);
                                }
                            }
                            "Annotated" | "Final" | "ClassVar" | "Required" | "NotRequired" | "ReadOnly" => {
                                if let Some(&first) = elements.first() {
                                    self.annotation(scope, first, depth + 1, out);
                                }
                            }
                            "type" | "Type" => {
                                for &element in &elements {
                                    let mut types = Targets::new();
                                    self.annotation(scope, element, depth + 1, &mut types);
                                    for target in types {
                                        if let Target::Declared { class, .. } = target {
                                            push_unique(out, Target::Declared { class, is_type: true });
                                        }
                                    }
                                }
                            }
                            _ => {}
                        },
                        Target::Class(class) => push_unique(out, Target::Declared { class, is_type: false }),
                        _ => {}
                    }
                }
            }
            Node::BitOr(left, right) => {
                self.annotation(scope, left, depth + 1, out);
                self.annotation(scope, right, depth + 1, out);
            }
            _ => {}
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
mod tests {
    use crate::config::PartialConfig;
    use crate::testing::{ERRORS, scan_default, scan_files};

    /// Spec 4.3: every import form, aliases, relative imports and re-exports through `__init__`.
    #[test]
    fn imports_and_reexports() {
        let files = [
            ("app/__init__.py", ""),
            ("app/errors.py", ERRORS),
            ("app/lib/__init__.py", "from app.lib.helpers import fail as reexported\nfrom .helpers import *\n"),
            ("app/lib/helpers.py", "from ..errors import NotFound\n\ndef fail():\n    raise NotFound()\n"),
            ("app/lib/deep/__init__.py", ""),
            ("app/lib/deep/mod.py", "from ...errors import Conflict\n\ndef deep():\n    raise Conflict()\n"),
            (
                "app/api.py",
                r"
import app.lib.deep.mod
import app.lib.helpers as h
from app.lib import reexported, fail as starred
from app.lib import helpers
from app.lib.deep import mod as deep_module
from . import errors

def dotted():
    app.lib.deep.mod.deep()

def aliased():
    h.fail()

def via_init():
    reexported()

def via_star():
    starred()

def module_from_package():
    helpers.fail()

def module_alias():
    deep_module.deep()

def relative_module():
    raise errors.BadRequest()
",
            ),
        ];
        let scanned = scan_default(&files);
        scanned.expect("app.api:dotted", &["Conflict"]);
        scanned.expect("app.api:aliased", &["NotFound"]);
        scanned.expect("app.api:via_init", &["NotFound"]);
        scanned.expect("app.api:via_star", &["NotFound"]);
        scanned.expect("app.api:module_from_package", &["NotFound"]);
        scanned.expect("app.api:module_alias", &["Conflict"]);
        scanned.expect("app.api:relative_module", &["BadRequest"]);
    }

    /// Spec 4.3: locals shadow globals, enclosing functions are searched, `global` escapes, cycles terminate.
    #[test]
    fn scopes_and_cycles() {
        let files = [
            ("app/errors.py", ERRORS),
            ("app/a.py", "from app.b import thing\n"),
            ("app/b.py", "from app.a import thing\n"),
            (
                "app/mod.py",
                r"
from app.errors import NotFound, Conflict
from app.a import thing

Error = NotFound

def shadowed():
    Error = Conflict
    raise Error()

def enclosing():
    LocalError = Conflict
    def inner():
        raise LocalError()
    return inner

def declared_global():
    global Error
    raise Error()

def cyclic():
    thing()
",
            ),
        ];
        let scanned = scan_default(&files);
        scanned.expect("app.mod:shadowed", &["Conflict"]);
        scanned.expect("app.mod:enclosing.<locals>.inner", &["Conflict"]);
        scanned.expect("app.mod:declared_global", &["NotFound"]);
        scanned.expect("app.mod:cyclic", &[]);
    }

    /// Spec 4.3: names leaving the tree resolve to their external dotted path (base classes through aliases).
    #[test]
    fn external_paths_through_aliases() {
        let files = [
            ("app/compat.py", "from starlette.exceptions import HTTPException as StarletteError\n"),
            (
                "app/mod.py",
                r"
import fastapi
from app.compat import StarletteError

class Gone(fastapi.HTTPException):
    STATUS_CODE = 410

class Teapot(StarletteError):
    status_code = 418

def handler():
    raise Gone()

def other():
    raise Teapot()
",
            ),
        ];
        let scanned = scan_default(&files);
        scanned.expect("app.mod:handler", &["Gone"]);
        scanned.expect("app.mod:other", &["Teapot"]);
        assert_eq!(scanned.entry("Teapot").status, 418);
    }

    /// Spec 4.1/4.3: `src` changes module names, and namespace packages (no `__init__`) still resolve.
    #[test]
    fn src_and_namespace_packages() {
        let files = [
            ("src/pkg/errors.py", ERRORS),
            ("src/pkg/sub/mod.py", "from pkg.errors import NotFound\n\ndef f():\n    raise NotFound()\n"),
            ("src/pkg/api.py", "import pkg.sub.mod\n\ndef g():\n    pkg.sub.mod.f()\n"),
        ];
        let scanned = scan_files(&files, PartialConfig { src: Some("src".into()), ..PartialConfig::default() });
        scanned.expect("pkg.api:g", &["NotFound"]);
    }
}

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
