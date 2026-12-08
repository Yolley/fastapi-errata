//! Name lookup (spec 4.3): module attributes, imports and star imports, function locals and parameters.

use std::rc::Rc;

use smallvec::SmallVec;

use crate::resolve::intern::Sym;
use crate::resolve::link::{ClassId, FuncId};
use crate::scan::facts::{Bind, FLAG_CLASSMETHOD, FLAG_STATIC, NONE, ParamKind, bindings_of};

use super::{MAX_DEPTH, Memo, MemoKey, Resolver, Scope, Target, Targets, extend_unique, push_unique};

impl Resolver<'_> {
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
    pub(super) fn submodule(&mut self, package: Sym, name: Sym, out: &mut Targets) {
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
    pub(super) fn memoised(&mut self, key: MemoKey, out: &mut Targets, compute: impl FnOnce(&mut Self, &mut Targets)) {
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
}
