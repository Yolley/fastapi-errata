//! The class hierarchy (bases, linearizations, descendants, protocols) and member lookup along it.

use std::rc::Rc;

use rustc_hash::FxHashSet;
use smallvec::SmallVec;

use crate::resolve::intern::Sym;
use crate::resolve::link::{ClassId, FuncId};
use crate::scan::facts::{Bind, FLAG_CLASSMETHOD, FLAG_PROPERTY, FLAG_STATIC, NONE, Node, NodeId, bindings_of};

use super::{MAX_DEPTH, MAX_HIERARCHY, MemoKey, Resolver, Scope, Target, Targets, extend_unique, push_unique};

impl Resolver<'_> {
    pub(super) fn build_hierarchy(&mut self) {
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
}
