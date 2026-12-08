//! Raise sites: what a `raise` expression or an argument for a raising parameter raises (spec 4.5, 4.6).

use smallvec::SmallVec;

use crate::model::DiagnosticKind;
use crate::resolve::classes;
use crate::resolve::intern::Sym;
use crate::resolve::link::{ClassId, FuncId};
use crate::resolve::{MAX_DEPTH, Scope, Target, Targets};
use crate::scan::facts::{Bind, CallRec, FLAG_STATIC, NONE, Node, NodeId};

use super::{Builder, RaiseItem, RaiseItems};

impl Builder<'_, '_> {
    pub(super) fn own_param(&self, func: FuncId, name: Sym) -> Option<u16> {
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

    pub(super) fn raise_items(&mut self, scope: Scope, node: NodeId, line: u32, depth: u32, out: &mut RaiseItems) {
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
    pub(super) fn argument_errors(&mut self, scope: Scope, node: NodeId, line: u32, out: &mut RaiseItems) {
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
}
