//! Raising parameters (spec 4.6): where each is raised, and what a call's arguments raise through them.

use std::rc::Rc;

use smallvec::SmallVec;

use crate::resolve::link::FuncId;
use crate::resolve::{Callee, Scope};
use crate::scan::facts::{CallRec, NONE, Node, NodeId, ParamKind};

use super::{Builder, ParamRaise, RaiseItem};

impl Builder<'_, '_> {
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
    pub(super) fn raising_parameters(&mut self) {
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
    pub(super) fn raising_arguments(&mut self, node: u32, scope: Scope, record: &CallRec, callee: Callee, mask: u32) {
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
}
