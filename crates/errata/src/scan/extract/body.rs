//! Function bodies: raise sites, call sites, guard frames (`try` handlers, `contextlib.suppress`) and locals.

use ruff_python_ast::visitor::{Visitor, walk_expr};
use ruff_python_ast::{self as ast, ExceptHandler, Expr, Stmt};
use ruff_text_size::Ranged;

use crate::scan::facts::{Bind, CallRec, CallSite, GuardFrame, GuardKind, LocalId, NONE, Node, NodeId, RaiseSite};

use super::{BodyState, Extractor, LOWER_BUDGET, MAX_EXPR_DEPTH, MAX_STMT_DEPTH};

impl Extractor<'_> {
    #[allow(clippy::too_many_lines)] // One arm per statement kind; splitting it would only scatter the dispatch.
    pub(super) fn body(&mut self, body: &[Stmt], state: &mut BodyState<'_>, guard: u32, depth: u32) {
        if depth > MAX_STMT_DEPTH {
            return;
        }
        let function = state.function;
        for stmt in body {
            match stmt {
                Stmt::FunctionDef(def) => {
                    let prefix = state.prefix.clone();
                    let id = self.function(def, NONE, function, &prefix, depth);
                    let name = self.intern(def.name.as_str());
                    self.local(function, name, Bind::Func(id));
                }
                Stmt::ClassDef(class) => {
                    let prefix = state.prefix.clone();
                    let id = self.class(class, function, &prefix, depth);
                    let name = self.intern(class.name.as_str());
                    self.local(function, name, Bind::Class(id));
                }
                Stmt::Return(stmt) => {
                    if let Some(value) = &stmt.value {
                        self.visit(value, function, guard);
                    }
                }
                Stmt::Delete(stmt) => {
                    for target in &stmt.targets {
                        self.visit(target, function, guard);
                    }
                }
                Stmt::Assign(assign) => {
                    let value = self.lower(&assign.value, LOWER_BUDGET, false);
                    for target in &assign.targets {
                        self.bind_target(target, value, &mut |extractor, name, bind| {
                            extractor.local(function, name, bind);
                        });
                        self.self_attribute(state, target, value, false);
                        self.visit_target(target, function, guard);
                    }
                    self.visit(&assign.value, function, guard);
                }
                Stmt::AugAssign(assign) => {
                    self.visit_target(&assign.target, function, guard);
                    self.visit(&assign.value, function, guard);
                }
                Stmt::AnnAssign(assign) => {
                    let annotation = self.lower(&assign.annotation, LOWER_BUDGET, true);
                    if let Expr::Name(name) = &*assign.target {
                        let name = self.intern(name.id.as_str());
                        self.local(function, name, Bind::Annot(annotation));
                    }
                    self.self_attribute(state, &assign.target, annotation, true);
                    if let Some(value) = &assign.value {
                        let lowered = self.lower(value, LOWER_BUDGET, false);
                        if let Expr::Name(name) = &*assign.target {
                            let name = self.intern(name.id.as_str());
                            self.local(function, name, Bind::Value(lowered));
                        }
                        self.self_attribute(state, &assign.target, lowered, false);
                        self.visit(value, function, guard);
                    }
                }
                Stmt::TypeAlias(_) | Stmt::Pass(_) | Stmt::Break(_) | Stmt::Continue(_) | Stmt::IpyEscapeCommand(_) => {
                }
                Stmt::For(stmt) => {
                    self.bind_unknown(&stmt.target, &mut |extractor, name, bind| extractor.local(function, name, bind));
                    self.visit(&stmt.iter, function, guard);
                    self.body(&stmt.body, state, guard, depth + 1);
                    self.body(&stmt.orelse, state, guard, depth + 1);
                }
                Stmt::While(stmt) => {
                    self.visit(&stmt.test, function, guard);
                    self.body(&stmt.body, state, guard, depth + 1);
                    self.body(&stmt.orelse, state, guard, depth + 1);
                }
                Stmt::If(stmt) => {
                    self.visit(&stmt.test, function, guard);
                    self.body(&stmt.body, state, guard, depth + 1);
                    for clause in &stmt.elif_else_clauses {
                        if let Some(test) = &clause.test {
                            self.visit(test, function, guard);
                        }
                        self.body(&clause.body, state, guard, depth + 1);
                    }
                }
                Stmt::With(stmt) => {
                    let mut inner = guard;
                    for item in &stmt.items {
                        self.visit(&item.context_expr, function, guard);
                        self.context_manager_calls(&item.context_expr, stmt.is_async, function, guard);
                        if let Some(target) = &item.optional_vars {
                            let value = self.lower(&item.context_expr, LOWER_BUDGET, false);
                            self.bind_target(target, value, &mut |extractor, name, bind| {
                                extractor.local(function, name, bind);
                            });
                        }
                        if let Expr::Call(call) = &item.context_expr
                            && self.is_suppress_callee(&call.func)
                        {
                            let call = self.lower_call(call, LOWER_BUDGET);
                            inner = self.push_guard(function, inner, GuardKind::Suppress(call));
                        }
                    }
                    self.body(&stmt.body, state, inner, depth + 1);
                }
                Stmt::Match(stmt) => {
                    self.visit(&stmt.subject, function, guard);
                    for case in &stmt.cases {
                        if let Some(test) = &case.guard {
                            self.visit(test, function, guard);
                        }
                        self.body(&case.body, state, guard, depth + 1);
                    }
                }
                Stmt::Raise(stmt) => {
                    let line = self.line(stmt.range.start());
                    let (expr, reraise) = match &stmt.exc {
                        None => (NONE, true),
                        Some(exc) => {
                            let reraise = matches!(&**exc, Expr::Name(name)
                                if state.handler_names.iter().any(|handler| handler == name.id.as_str()));
                            (self.lower(exc, LOWER_BUDGET, false), reraise)
                        }
                    };
                    if let Some(facts) = self.facts.functions.get_mut(function as usize) {
                        facts.raises.push(RaiseSite { expr, line, guard, reraise });
                    }
                    if let Some(exc) = &stmt.exc {
                        self.visit(exc, function, guard);
                    }
                    if let Some(cause) = &stmt.cause {
                        self.visit(cause, function, guard);
                    }
                }
                Stmt::Try(stmt) => self.try_statement(stmt, state, guard, depth),
                Stmt::Assert(stmt) => {
                    self.visit(&stmt.test, function, guard);
                    if let Some(message) = &stmt.msg {
                        self.visit(message, function, guard);
                    }
                }
                Stmt::Import(import) => {
                    for (name, bind) in self.import(import) {
                        self.local(function, name, bind);
                    }
                }
                Stmt::ImportFrom(import) => {
                    for (name, bind) in self.import_from(import, false) {
                        self.local(function, name, bind);
                    }
                }
                Stmt::Global(ast::StmtGlobal { names, .. }) | Stmt::Nonlocal(ast::StmtNonlocal { names, .. }) => {
                    for name in names {
                        let name = self.intern(name.as_str());
                        if let Some(facts) = self.facts.functions.get_mut(function as usize) {
                            facts.globals.push(name);
                        }
                    }
                }
                Stmt::Expr(stmt) => self.visit(&stmt.value, function, guard),
            }
        }
    }

    /// `with x:` calls `x.__enter__()` and `x.__exit__()` (`__aenter__` / `__aexit__` for `async with`): implied
    /// call sites on the line of the context expression, guarded like the `with` statement itself (spec 4.6).
    fn context_manager_calls(&mut self, context: &Expr, is_async: bool, function: LocalId, guard: u32) {
        let receiver = self.lower(context, LOWER_BUDGET, false);
        let line = self.line(context.start());
        let methods: [&str; 2] = if is_async { ["__aenter__", "__aexit__"] } else { ["__enter__", "__exit__"] };
        for method in methods {
            let method = self.intern(method);
            let callee = self.push(Node::Attr(receiver, method));
            let args_start = self.facts.args.len() as u32;
            self.facts.calls.push(CallRec { callee, args_start, args_len: 0, line });
            let call = self.facts.calls.len() as LocalId - 1;
            if let Some(facts) = self.facts.functions.get_mut(function as usize) {
                facts.calls.push(CallSite { call, guard, implied: true });
            }
        }
    }

    fn try_statement(&mut self, stmt: &ast::StmtTry, state: &mut BodyState<'_>, guard: u32, depth: u32) {
        let function = state.function;
        // Every handler in order with whether it swallows: the first handler that catches an error decides it
        // (spec 4.7). `except*` handlers are treated alike.
        let mut handlers: Vec<(NodeId, bool)> = Vec::with_capacity(stmt.handlers.len());
        for ExceptHandler::ExceptHandler(handler) in &stmt.handlers {
            let name = handler.name.as_ref().map(ast::Identifier::as_str);
            let swallows = !reraises(&handler.body, name, 0);
            let caught = match &handler.type_ {
                Some(kind) => self.lower(kind, LOWER_BUDGET, false),
                None => NONE,
            };
            handlers.push((caught, swallows));
        }
        let any_swallows = handlers.iter().any(|&(_, swallows)| swallows);
        let inner = if any_swallows { self.push_guard(function, guard, GuardKind::Try(handlers)) } else { guard };
        self.body(&stmt.body, state, inner, depth + 1);
        for ExceptHandler::ExceptHandler(handler) in &stmt.handlers {
            if let Some(name) = &handler.name {
                let sym = self.intern(name.as_str());
                self.local(function, sym, Bind::Unknown);
                state.handler_names.push(name.as_str().to_owned());
            }
            self.body(&handler.body, state, guard, depth + 1);
            if handler.name.is_some() {
                state.handler_names.pop();
            }
        }
        self.body(&stmt.orelse, state, guard, depth + 1);
        self.body(&stmt.finalbody, state, guard, depth + 1);
    }

    /// A `with` callee that may be `contextlib.suppress` (confirmed by resolution at link time).
    fn is_suppress_callee(&self, expr: &Expr) -> bool {
        match expr {
            Expr::Name(name) => self.suppress_names.iter().any(|alias| alias == name.id.as_str()),
            Expr::Attribute(attribute) => attribute.attr.as_str() == "suppress",
            _ => false,
        }
    }

    fn push_guard(&mut self, function: LocalId, parent: u32, kind: GuardKind) -> u32 {
        match self.facts.functions.get_mut(function as usize) {
            Some(facts) => {
                facts.guards.push(GuardFrame { parent, kind });
                facts.guards.len() as u32
            }
            None => parent,
        }
    }

    /// `self.attr = value` / `self.attr: T` inside `__init__`.
    fn self_attribute(&mut self, state: &BodyState<'_>, target: &Expr, node: NodeId, is_annotation: bool) {
        let Some(self_name) = state.self_name else { return };
        if let Expr::Attribute(attribute) = target
            && let Expr::Name(name) = &*attribute.value
            && name.id.as_str() == self_name
        {
            let attr = self.intern(attribute.attr.as_str());
            if let Some(facts) = self.facts.functions.get_mut(state.function as usize) {
                facts.self_attrs.push((attr, node, is_annotation));
            }
        }
    }

    /// Calls inside an assignment target (`a[f()] = …`).
    fn visit_target(&mut self, target: &Expr, function: LocalId, guard: u32) {
        if !matches!(target, Expr::Name(_)) {
            self.visit(target, function, guard);
        }
    }

    fn visit(&mut self, expr: &Expr, function: LocalId, guard: u32) {
        let mut visitor = CallVisitor { extractor: self, function, guard, depth: 0 };
        visitor.visit_expr(expr);
    }
}

/// Collects call sites (and walrus bindings) of one expression into the current function.
struct CallVisitor<'e, 'a> {
    extractor: &'e mut Extractor<'a>,
    function: LocalId,
    guard: u32,
    depth: u32,
}

impl<'v> Visitor<'v> for CallVisitor<'_, '_> {
    fn visit_expr(&mut self, expr: &'v Expr) {
        if self.depth >= MAX_EXPR_DEPTH {
            return;
        }
        match expr {
            Expr::Call(call) => {
                let call = self.extractor.lower_call(call, LOWER_BUDGET);
                if let Some(facts) = self.extractor.facts.functions.get_mut(self.function as usize) {
                    facts.calls.push(CallSite { call, guard: self.guard, implied: false });
                }
            }
            Expr::Named(named) => {
                if let Expr::Name(name) = &*named.target {
                    let value = self.extractor.lower(&named.value, LOWER_BUDGET, false);
                    let name = self.extractor.intern(name.id.as_str());
                    self.extractor.local(self.function, name, Bind::Value(value));
                }
            }
            _ => {}
        }
        self.depth += 1;
        walk_expr(self, expr);
        self.depth -= 1;
    }

    fn visit_annotation(&mut self, _expr: &'v Expr) {}
}

/// Does a handler body re-raise: a bare `raise`, or `raise name` of its own bound name, anywhere in the body
/// except inside nested function and class bodies?
fn reraises(body: &[Stmt], name: Option<&str>, depth: u32) -> bool {
    if depth > MAX_STMT_DEPTH {
        // Too deep to tell: assume it re-raises, which masks nothing (the conservative answer).
        return true;
    }
    body.iter().any(|stmt| match stmt {
        Stmt::Raise(raise) => match &raise.exc {
            None => true,
            Some(exc) => matches!((&**exc, name), (Expr::Name(raised), Some(name)) if raised.id.as_str() == name),
        },
        Stmt::If(stmt) => {
            reraises(&stmt.body, name, depth + 1)
                || stmt.elif_else_clauses.iter().any(|clause| reraises(&clause.body, name, depth + 1))
        }
        Stmt::For(stmt) => reraises(&stmt.body, name, depth + 1) || reraises(&stmt.orelse, name, depth + 1),
        Stmt::While(stmt) => reraises(&stmt.body, name, depth + 1) || reraises(&stmt.orelse, name, depth + 1),
        Stmt::With(stmt) => reraises(&stmt.body, name, depth + 1),
        Stmt::Try(stmt) => {
            reraises(&stmt.body, name, depth + 1)
                || stmt
                    .handlers
                    .iter()
                    .any(|ExceptHandler::ExceptHandler(handler)| reraises(&handler.body, name, depth + 1))
                || reraises(&stmt.orelse, name, depth + 1)
                || reraises(&stmt.finalbody, name, depth + 1)
        }
        Stmt::Match(stmt) => stmt.cases.iter().any(|case| reraises(&case.body, name, depth + 1)),
        _ => false,
    })
}
