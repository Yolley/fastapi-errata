//! AST → [`FileFacts`] (spec 4.2, and the syntactic half of 4.5–4.8).
//!
//! One pass over the module. Module and class bodies contribute declarations only (module-level code never runs
//! while serving a request); function bodies contribute raise sites, call sites, guard frames and local bindings.
//! Every recursion is depth-limited, so even an AST the guard let through cannot exhaust the stack here.

mod body;
mod lower;

use ruff_python_ast::{self as ast, ExceptHandler, Expr, Stmt};
use ruff_text_size::{Ranged, TextSize};
use smallvec::SmallVec;

use crate::resolve::intern::Sym;
use crate::scan::facts::{
    Bind, ClassFacts, Decorator, FLAG_CLASSMETHOD, FLAG_PROPERTY, FLAG_STATIC, FileFacts, FuncFacts, LocalId, NONE,
    Node, NodeId, Param, ParamKind,
};

/// Statement nesting followed (the guard already limits indentation to 100 levels).
const MAX_STMT_DEPTH: u32 = 128;
/// Expression nesting followed when looking for calls.
const MAX_EXPR_DEPTH: u32 = 256;
/// Expression nesting lowered into nodes; deeper parts become [`Node::Other`].
const LOWER_BUDGET: u32 = 24;
/// Call arguments are lowered more shallowly: only names, attributes, constants and callees matter there.
const ARG_BUDGET: u32 = 8;
/// String constants longer than this are not kept (nobody documents a 4 KiB `detail`).
const MAX_CONSTANT_STRING: usize = 4096;
/// String annotations longer than this are not parsed.
const MAX_STRING_ANNOTATION: usize = 512;

/// Byte offset → 1-based line.
#[derive(Debug, Default)]
pub(crate) struct LineIndex {
    starts: Vec<u32>,
}

impl LineIndex {
    pub(crate) fn reset(&mut self, source: &str) {
        self.starts.clear();
        self.starts.push(0);
        self.starts.extend(memchr::memchr_iter(b'\n', source.as_bytes()).map(|index| index as u32 + 1));
    }

    pub(crate) fn line(&self, offset: TextSize) -> u32 {
        self.starts.partition_point(|&start| start <= offset.to_u32()) as u32
    }
}

#[derive(Clone, Copy)]
enum Owner {
    Module,
    Class(LocalId),
}

pub(crate) struct Extractor<'a> {
    facts: FileFacts,
    lines: &'a LineIndex,
    module: &'a str,
    is_package: bool,
    /// Qualname → function / class id, to merge repeated definitions.
    function_ids: rustc_hash::FxHashMap<Sym, LocalId>,
    class_ids: rustc_hash::FxHashMap<Sym, LocalId>,
    /// Names `contextlib.suppress` is imported as (`from contextlib import suppress as ignoring`).
    suppress_names: Vec<String>,
    scratch: String,
    /// Calls already lowered completely (no part cut by a budget), by AST address: lowering is deterministic, so a
    /// call reached again (an assigned value that is also visited for calls, a call nested in another call's
    /// arguments) reuses its record instead of producing a duplicate.
    lowered_calls: rustc_hash::FxHashMap<usize, LocalId>,
    /// Incremented whenever lowering cuts an expression at its budget.
    truncations: u32,
}

pub(crate) fn extract(module: &str, is_package: bool, body: &[Stmt], lines: &LineIndex) -> FileFacts {
    let mut extractor = Extractor {
        facts: FileFacts::default(),
        lines,
        module,
        is_package,
        function_ids: rustc_hash::FxHashMap::default(),
        class_ids: rustc_hash::FxHashMap::default(),
        suppress_names: vec!["suppress".to_owned()],
        scratch: String::new(),
        lowered_calls: rustc_hash::FxHashMap::default(),
        truncations: 0,
    };
    extractor.facts.module = extractor.facts.strings.intern(module);
    extractor.declarations(body, Owner::Module, NONE, "", 0);
    extractor.finish()
}

impl Extractor<'_> {
    fn finish(mut self) -> FileFacts {
        self.facts.bindings.sort_by_key(|(name, _)| *name);
        for class in &mut self.facts.classes {
            class.members.sort_by_key(|(name, _)| *name);
        }
        for function in &mut self.facts.functions {
            function.locals.sort_by_key(|(name, _)| *name);
        }
        self.facts
    }

    fn intern(&mut self, text: &str) -> Sym {
        self.facts.strings.intern(text)
    }

    fn line(&self, offset: TextSize) -> u32 {
        self.lines.line(offset)
    }

    fn bind(&mut self, owner: Owner, name: Sym, bind: Bind) {
        match owner {
            Owner::Module => self.facts.bindings.push((name, bind)),
            Owner::Class(class) => {
                if let Some(class) = self.facts.classes.get_mut(class as usize) {
                    class.members.push((name, bind));
                }
            }
        }
    }

    fn local(&mut self, function: LocalId, name: Sym, bind: Bind) {
        if let Some(function) = self.facts.functions.get_mut(function as usize) {
            function.locals.push((name, bind));
        }
    }

    /// `parent_func` is the function lexically enclosing a class body (closures), `prefix` the qualname prefix.
    fn declarations(&mut self, body: &[Stmt], owner: Owner, parent_func: LocalId, prefix: &str, depth: u32) {
        if depth > MAX_STMT_DEPTH {
            return;
        }
        for stmt in body {
            match stmt {
                Stmt::FunctionDef(def) => {
                    let class = match owner {
                        Owner::Class(class) => class,
                        Owner::Module => NONE,
                    };
                    let id = self.function(def, class, parent_func, prefix, depth);
                    let name = self.intern(def.name.as_str());
                    self.bind(owner, name, Bind::Func(id));
                }
                Stmt::ClassDef(class) => {
                    let id = self.class(class, parent_func, prefix, depth);
                    let name = self.intern(class.name.as_str());
                    self.bind(owner, name, Bind::Class(id));
                }
                Stmt::Import(import) => {
                    for (name, bind) in self.import(import) {
                        self.bind(owner, name, bind);
                    }
                }
                Stmt::ImportFrom(import) => {
                    for (name, bind) in self.import_from(import, matches!(owner, Owner::Module)) {
                        self.bind(owner, name, bind);
                    }
                }
                Stmt::Assign(assign) => {
                    let value = self.lower(&assign.value, LOWER_BUDGET, is_annotation_shaped(&assign.value));
                    for target in &assign.targets {
                        self.bind_target(target, value, &mut |extractor, name, bind| extractor.bind(owner, name, bind));
                    }
                }
                Stmt::AnnAssign(assign) => {
                    if let Expr::Name(name) = &*assign.target {
                        let name = self.intern(name.id.as_str());
                        let annotation = self.lower(&assign.annotation, LOWER_BUDGET, true);
                        self.bind(owner, name, Bind::Annot(annotation));
                        if let Some(value) = &assign.value {
                            let value = self.lower(value, LOWER_BUDGET, is_annotation_shaped(value));
                            self.bind(owner, name, Bind::Value(value));
                        }
                    }
                }
                Stmt::TypeAlias(alias) => {
                    // `type Alias = …`: an alias whatever the value's shape (spec 4.6).
                    if let Expr::Name(name) = &*alias.name {
                        let name = self.intern(name.id.as_str());
                        let value = self.lower(&alias.value, LOWER_BUDGET, true);
                        let value = match self.facts.node(value) {
                            Node::Subscript(..) | Node::BitOr(..) => value,
                            // Wrap a plain name so resolution still treats it as an alias of that name.
                            _ => self.push(Node::BitOr(value, value)),
                        };
                        self.bind(owner, name, Bind::Value(value));
                    }
                }
                Stmt::If(branch) => {
                    self.declarations(&branch.body, owner, parent_func, prefix, depth + 1);
                    for clause in &branch.elif_else_clauses {
                        self.declarations(&clause.body, owner, parent_func, prefix, depth + 1);
                    }
                }
                Stmt::For(stmt) => {
                    self.declarations(&stmt.body, owner, parent_func, prefix, depth + 1);
                    self.declarations(&stmt.orelse, owner, parent_func, prefix, depth + 1);
                }
                Stmt::While(stmt) => {
                    self.declarations(&stmt.body, owner, parent_func, prefix, depth + 1);
                    self.declarations(&stmt.orelse, owner, parent_func, prefix, depth + 1);
                }
                Stmt::With(stmt) => self.declarations(&stmt.body, owner, parent_func, prefix, depth + 1),
                Stmt::Try(stmt) => {
                    self.declarations(&stmt.body, owner, parent_func, prefix, depth + 1);
                    for ExceptHandler::ExceptHandler(handler) in &stmt.handlers {
                        self.declarations(&handler.body, owner, parent_func, prefix, depth + 1);
                    }
                    self.declarations(&stmt.orelse, owner, parent_func, prefix, depth + 1);
                    self.declarations(&stmt.finalbody, owner, parent_func, prefix, depth + 1);
                }
                Stmt::Match(stmt) => {
                    for case in &stmt.cases {
                        self.declarations(&case.body, owner, parent_func, prefix, depth + 1);
                    }
                }
                _ => {}
            }
        }
    }

    /// `targets = value`: names get the value, anything unpacked is unknown.
    fn bind_target(&mut self, target: &Expr, value: NodeId, bind: &mut dyn FnMut(&mut Self, Sym, Bind)) {
        match target {
            Expr::Name(name) => {
                let name = self.intern(name.id.as_str());
                bind(self, name, Bind::Value(value));
            }
            Expr::Tuple(ast::ExprTuple { elts, .. }) | Expr::List(ast::ExprList { elts, .. }) => {
                for element in elts {
                    self.bind_unknown(element, bind);
                }
            }
            Expr::Starred(starred) => self.bind_unknown(&starred.value, bind),
            _ => {}
        }
    }

    fn bind_unknown(&mut self, target: &Expr, bind: &mut dyn FnMut(&mut Self, Sym, Bind)) {
        match target {
            Expr::Name(name) => {
                let name = self.intern(name.id.as_str());
                bind(self, name, Bind::Unknown);
            }
            Expr::Tuple(ast::ExprTuple { elts, .. }) | Expr::List(ast::ExprList { elts, .. }) => {
                for element in elts.iter().take(64) {
                    if let Expr::Name(name) = element {
                        let name = self.intern(name.id.as_str());
                        bind(self, name, Bind::Unknown);
                    }
                }
            }
            Expr::Starred(starred) => {
                if let Expr::Name(name) = &*starred.value {
                    let name = self.intern(name.id.as_str());
                    bind(self, name, Bind::Unknown);
                }
            }
            _ => {}
        }
    }

    fn import(&mut self, import: &ast::StmtImport) -> SmallVec<[(Sym, Bind); 2]> {
        let mut out = SmallVec::new();
        for alias in &import.names {
            let dotted = alias.name.as_str();
            if let Some(asname) = &alias.asname {
                let module = self.intern(dotted);
                out.push((self.intern(asname.as_str()), Bind::Module(module)));
            } else {
                let first = dotted.split('.').next().unwrap_or(dotted);
                let module = self.intern(first);
                out.push((module, Bind::Module(module)));
            }
        }
        out
    }

    fn import_from(&mut self, import: &ast::StmtImportFrom, module_level: bool) -> SmallVec<[(Sym, Bind); 2]> {
        let mut out = SmallVec::new();
        let Some(source) = self.absolute_module(import.level, import.module.as_ref().map(ast::Identifier::as_str))
        else {
            return out;
        };
        if source == "contextlib" {
            for alias in &import.names {
                if alias.name.as_str() == "suppress"
                    && let Some(asname) = &alias.asname
                {
                    self.suppress_names.push(asname.as_str().to_owned());
                }
            }
        }
        let source = self.intern(&source);
        for alias in &import.names {
            if alias.name.as_str() == "*" {
                if module_level {
                    self.facts.stars.push(source);
                }
                continue;
            }
            let name = self.intern(alias.name.as_str());
            let bound = alias.asname.as_ref().map_or(name, |asname| self.facts.strings.intern(asname.as_str()));
            out.push((bound, Bind::From(source, name)));
        }
        out
    }

    /// Resolve `from <dots><module> import …` against this module.
    fn absolute_module(&self, level: u32, module: Option<&str>) -> Option<String> {
        if level == 0 {
            return module.map(str::to_owned);
        }
        let mut parts: Vec<&str> = self.module.split('.').collect();
        if !self.is_package {
            parts.pop();
        }
        for _ in 1..level {
            parts.pop()?;
        }
        let mut path = parts.join(".");
        if let Some(module) = module {
            if !path.is_empty() {
                path.push('.');
            }
            path.push_str(module);
        }
        (!path.is_empty()).then_some(path)
    }

    fn qualname(&mut self, prefix: &str, name: &str) -> Sym {
        self.scratch.clear();
        self.scratch.push_str(prefix);
        self.scratch.push_str(name);
        let text = std::mem::take(&mut self.scratch);
        let sym = self.intern(&text);
        self.scratch = text;
        sym
    }

    fn class(&mut self, class: &ast::StmtClassDef, parent_func: LocalId, prefix: &str, depth: u32) -> LocalId {
        let qualname = self.qualname(prefix, class.name.as_str());
        let name = self.intern(class.name.as_str());
        let line = self.line(class.name.range().start());
        let id = if let Some(&id) = self.class_ids.get(&qualname) {
            id
        } else {
            let id = self.facts.classes.len() as LocalId;
            self.facts.classes.push(ClassFacts {
                qualname,
                name,
                line,
                parent_func,
                bases: Vec::new(),
                members: Vec::new(),
            });
            self.class_ids.insert(qualname, id);
            id
        };
        if let Some(arguments) = &class.arguments {
            for base in &arguments.args {
                if matches!(base, Expr::Starred(_)) {
                    continue;
                }
                let base = self.lower(base, LOWER_BUDGET, false);
                if let Some(class) = self.facts.classes.get_mut(id as usize) {
                    class.bases.push(base);
                }
            }
        }
        let class_prefix = format!("{}.", self.facts.strings.get(qualname));
        self.declarations(&class.body, Owner::Class(id), parent_func, &class_prefix, depth + 1);
        id
    }

    fn function(
        &mut self,
        def: &ast::StmtFunctionDef,
        class: LocalId,
        parent: LocalId,
        prefix: &str,
        depth: u32,
    ) -> LocalId {
        let qualname = self.qualname(prefix, def.name.as_str());
        let name = self.intern(def.name.as_str());
        let line = self.line(def.name.range().start());
        let mut flags = 0;
        let mut decorators = Vec::with_capacity(def.decorator_list.len());
        for decorator in &def.decorator_list {
            flags |= decorator_flags(&decorator.expression);
            decorators.push(self.decorator(&decorator.expression));
        }
        let params = self.parameters(&def.parameters);
        let returns = match &def.returns {
            Some(returns) => self.lower(returns, LOWER_BUDGET, true),
            None => NONE,
        };
        let id = if let Some(&id) = self.function_ids.get(&qualname) {
            // A repeated definition (overloads, `if`/`else`): one function, the union of the bodies' facts; the
            // signature of the last definition wins.
            if let Some(function) = self.facts.functions.get_mut(id as usize) {
                function.params = params;
                function.flags = flags;
                function.decorators = decorators;
                if returns != NONE {
                    function.returns = returns;
                }
            }
            id
        } else {
            let id = self.facts.functions.len() as LocalId;
            self.facts.functions.push(FuncFacts {
                qualname,
                name,
                line,
                class,
                parent,
                flags,
                decorators,
                params,
                returns,
                locals: Vec::new(),
                globals: Vec::new(),
                raises: Vec::new(),
                calls: Vec::new(),
                guards: Vec::new(),
                self_attrs: Vec::new(),
            });
            self.function_ids.insert(qualname, id);
            id
        };
        let self_name = if class != NONE && def.name.as_str() == "__init__" {
            def.parameters.posonlyargs.iter().chain(&def.parameters.args).next().map(|param| param.name().as_str())
        } else {
            None
        };
        let local_prefix = format!("{}.<locals>.", self.facts.strings.get(qualname));
        let mut body = BodyState { function: id, self_name, handler_names: Vec::new(), prefix: local_prefix };
        self.body(&def.body, &mut body, 0, depth + 1);
        id
    }

    /// `@callee` or `@callee(…)`, with the first positional or `exception=` argument (what a swallowing
    /// decorator catches, spec 4.7).
    fn decorator(&mut self, expr: &Expr) -> Decorator {
        let Expr::Call(call) = expr else {
            return Decorator { callee: self.lower(expr, ARG_BUDGET, false), catches: NONE };
        };
        let callee = self.lower(&call.func, ARG_BUDGET, false);
        let argument = call.arguments.args.first().filter(|arg| !matches!(arg, Expr::Starred(_))).or_else(|| {
            call.arguments
                .keywords
                .iter()
                .find(|keyword| keyword.arg.as_ref().is_some_and(|arg| arg.as_str() == "exception"))
                .map(|keyword| &keyword.value)
        });
        let catches = argument.map_or(NONE, |argument| self.lower(argument, ARG_BUDGET, false));
        Decorator { callee, catches }
    }

    fn parameters(&mut self, parameters: &ast::Parameters) -> Vec<Param> {
        let mut params = Vec::with_capacity(parameters.len());
        let mut push = |extractor: &mut Self, param: &ast::Parameter, kind, default: Option<&Expr>| {
            let name = extractor.intern(param.name.as_str());
            let annotation = match &param.annotation {
                Some(annotation) => extractor.lower(annotation, LOWER_BUDGET, true),
                None => NONE,
            };
            let default = match default {
                Some(default) => extractor.lower(default, ARG_BUDGET, false),
                None => NONE,
            };
            params.push(Param { name, kind, annotation, default });
        };
        for param in &parameters.posonlyargs {
            push(self, &param.parameter, ParamKind::PositionalOnly, param.default.as_deref());
        }
        for param in &parameters.args {
            push(self, &param.parameter, ParamKind::Regular, param.default.as_deref());
        }
        if let Some(param) = &parameters.vararg {
            push(self, param, ParamKind::VarArgs, None);
        }
        for param in &parameters.kwonlyargs {
            push(self, &param.parameter, ParamKind::KeywordOnly, param.default.as_deref());
        }
        if let Some(param) = &parameters.kwarg {
            push(self, param, ParamKind::VarKeywords, None);
        }
        params
    }
}

struct BodyState<'s> {
    function: LocalId,
    /// Name of `self` when this is an `__init__`.
    self_name: Option<&'s str>,
    /// Names bound by the enclosing `except … as name` handlers.
    handler_names: Vec<String>,
    /// Qualname prefix of nested definitions: `f.<locals>.`.
    prefix: String,
}

/// A module- or class-level value that can only be a type alias, lowered as an annotation (string forward
/// references inside it are parsed): a subscript or a `|` union.
fn is_annotation_shaped(expr: &Expr) -> bool {
    matches!(expr, Expr::Subscript(_) | Expr::BinOp(ast::ExprBinOp { op: ast::Operator::BitOr, .. }))
}

fn decorator_flags(expr: &Expr) -> u8 {
    let name = match expr {
        Expr::Name(name) => name.id.as_str(),
        Expr::Attribute(attribute) => attribute.attr.as_str(),
        _ => return 0,
    };
    match name {
        "staticmethod" => FLAG_STATIC,
        "classmethod" => FLAG_CLASSMETHOD,
        "property" | "cached_property" => FLAG_PROPERTY,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use crate::testing::{ERRORS, scan_default};

    /// Spec 4.2: functions at any depth, identified by `__qualname__`.
    #[test]
    fn qualnames_follow_python() {
        let source = r"
from app.errors import NotFound

def outer():
    def inner():
        raise NotFound()
    class Local:
        def method(self):
            raise NotFound()
    return inner

class Service:
    async def run(self):
        raise NotFound()

    class Nested:
        def deep(self):
            raise NotFound()
";
        let scanned = scan_default(&[("app/errors.py", ERRORS), ("app/mod.py", source)]);
        scanned.expect("app.mod:outer.<locals>.inner", &["NotFound"]);
        scanned.expect("app.mod:outer.<locals>.Local.method", &["NotFound"]);
        scanned.expect("app.mod:Service.run", &["NotFound"]);
        scanned.expect("app.mod:Service.Nested.deep", &["NotFound"]);
        // A function is assumed to call the functions defined directly inside it, not the methods of its classes.
        scanned.expect("app.mod:outer", &["NotFound"]);
    }

    /// Spec 4.2: one qualname defined twice is one function with the union of the facts.
    #[test]
    fn repeated_definitions_are_merged() {
        let source = r"
import sys
from app.errors import NotFound, Conflict

if sys.version_info > (3, 12):
    def handler():
        raise NotFound()
else:
    def handler():
        raise Conflict()
";
        let scanned = scan_default(&[("app/errors.py", ERRORS), ("app/mod.py", source)]);
        scanned.expect("app.mod:handler", &["Conflict", "NotFound"]);
    }

    /// Spec 4.2: module-level code is not a function; class bodies are not functions either.
    #[test]
    fn module_level_code_is_not_a_function() {
        let source = r"
from app.errors import NotFound

if False:
    raise NotFound()

class Config:
    raise NotFound()
";
        let scanned = scan_default(&[("app/errors.py", ERRORS), ("app/mod.py", source)]);
        assert!(!scanned.report.map.functions.keys().any(|key| key.starts_with("app.mod:")));
    }
}
