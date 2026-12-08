//! Error classes and the error table (spec 4.4).
//!
//! A class is an error class when an ancestor is one of the configured `base-classes`. Its status and detail follow
//! what the class hands to the base initializer: the initializer chain (`super().__init__(…)` or
//! `<Base>.__init__(self, …)` along the linearization) decides each field it passes, and class attributes fill a
//! field no initializer passes. `code` is a class attribute or derived from the name; `detail_hint` is the class's
//! constant message when the detail itself is dynamic.

use rustc_hash::FxHashMap;
use smallvec::SmallVec;

use crate::casing::screaming_snake;
use crate::config::{CodeStyle, Config};
use crate::model::DiagnosticKind;
use crate::patterns::{ErrorView, Pattern};
use crate::pipeline::{Budget, Diagnostics};
use crate::resolve::intern::Sym;
use crate::resolve::link::{ClassId, FuncId};
use crate::resolve::{Resolver, Scope, Target, Targets};
use crate::scan::facts::{Bind, NONE, Node, NodeId, bindings_of};
use crate::status;

/// One distinct error: an error class or an inline `(status, detail)`.
#[derive(Debug, Clone)]
pub(crate) struct ErrorInfo {
    pub(crate) status: u16,
    /// The error class, or [`NONE`] for an inline error.
    pub(crate) class: ClassId,
    /// Constant detail, or [`Sym::NONE`].
    pub(crate) detail: Sym,
    /// The class's constant message when `detail` is not constant, or [`Sym::NONE`].
    pub(crate) detail_hint: Sym,
    pub(crate) code: Option<String>,
}

#[derive(Debug, Default)]
pub(crate) struct ErrorTable {
    pub(crate) errors: Vec<ErrorInfo>,
    /// Error id of each class, [`NONE`] when it is not an error class or its status is unresolved.
    pub(crate) class_error: Vec<u32>,
    pub(crate) is_error_class: Vec<bool>,
    inline: FxHashMap<(u16, Sym), u32>,
}

impl ErrorTable {
    pub(crate) fn inline(&mut self, status: u16, detail: Sym) -> u32 {
        if let Some(&id) = self.inline.get(&(status, detail)) {
            return id;
        }
        let id = self.errors.len() as u32;
        self.errors.push(ErrorInfo { status, class: NONE, detail, detail_hint: Sym::NONE, code: None });
        self.inline.insert((status, detail), id);
        id
    }

    pub(crate) fn error_class_count(&self) -> u32 {
        self.is_error_class.iter().filter(|&&is_error| is_error).count() as u32
    }
}

/// Classify every class and resolve the fields of the error classes. `None` when the budget ran out.
pub(crate) fn build(
    resolver: &mut Resolver<'_>,
    config: &Config,
    diagnostics: &mut Diagnostics,
    budget: &Budget,
) -> Option<ErrorTable> {
    let count = resolver.program.classes.len();
    let mut table =
        ErrorTable { class_error: vec![NONE; count], is_error_class: vec![false; count], ..ErrorTable::default() };
    for class in 0..count as ClassId {
        if budget.expired() {
            return None;
        }
        let lin = &resolver.lin[class as usize];
        let scanned_base = lin.iter().skip(1).any(|&ancestor| resolver.is_base_class[ancestor as usize]);
        let external_base =
            resolver.external_ancestors(class).iter().any(|path| resolver.base_class_syms.contains(path));
        table.is_error_class[class as usize] = scanned_base || external_base;
    }
    let status_attrs: Vec<Sym> = config.status_attrs.iter().map(|name| resolver.strings.intern(name)).collect();
    let detail_attrs: Vec<Sym> = config.detail_attrs.iter().map(|name| resolver.strings.intern(name)).collect();
    let code_attrs: Vec<Sym> = config.code_attrs.iter().map(|name| resolver.strings.intern(name)).collect();
    for class in 0..count as ClassId {
        if budget.expired() {
            return None;
        }
        if !table.is_error_class[class as usize] {
            continue;
        }
        let chain = initializer_chain(resolver, class);
        let status = match chain.status {
            Decided::Passed(decided) => decided,
            Decided::Open => class_attribute(resolver, class, &status_attrs)
                .and_then(|(scope, node)| eval_status(resolver, scope, node)),
        };
        let Some(status) = status else {
            let facts = resolver.program.class(class);
            let file = resolver.program.class_file(class);
            diagnostics.push(
                DiagnosticKind::UnresolvedStatus,
                Some(resolver.program.paths[file as usize].clone()),
                Some(facts.line),
                format!("error class {} has no constant status code; left out", resolver.strings.get(facts.qualname)),
            );
            continue;
        };
        let class_detail = class_attribute(resolver, class, &detail_attrs);
        let detail = match chain.detail {
            Decided::Passed(decided) => decided,
            Decided::Open => class_detail.map_or(Sym::NONE, |(scope, node)| eval_string(resolver, scope, node)),
        };
        let detail_hint = if detail.is_none() {
            class_detail.map_or(Sym::NONE, |(scope, node)| eval_string(resolver, scope, node))
        } else {
            Sym::NONE
        };
        let code = match class_attribute(resolver, class, &code_attrs) {
            Some((scope, node)) => {
                let code = eval_string(resolver, scope, node);
                (!code.is_none()).then(|| resolver.strings.get(code).to_owned())
            }
            None => match config.code_style {
                CodeStyle::None => None,
                CodeStyle::ScreamingSnake => {
                    Some(screaming_snake(resolver.strings.get(resolver.program.class(class).name)))
                }
            },
        };
        table.class_error[class as usize] = table.errors.len() as u32;
        table.errors.push(ErrorInfo { status, class, detail, detail_hint, code });
    }
    Some(table)
}

/// The first of `attrs` (in configured order) bound along the linearization, with the scope its value is
/// evaluated in: each attribute is looked up depth first, left to right, before the next one is tried. A bare
/// annotation (`STATUS_CODE: int`) binds nothing.
fn class_attribute(resolver: &Resolver<'_>, class: ClassId, attrs: &[Sym]) -> Option<(Scope, NodeId)> {
    attrs.iter().find_map(|&attr| attribute_binding(resolver, class, attr))
}

/// Class attribute `attr` along `class`'s linearization: the first class that binds it to a value.
fn attribute_binding(resolver: &Resolver<'_>, class: ClassId, attr: Sym) -> Option<(Scope, NodeId)> {
    for &ancestor in &resolver.lin[class as usize] {
        let facts = resolver.program.class(ancestor);
        let value = bindings_of(&facts.members, attr).iter().find_map(|(_, bind)| match bind {
            Bind::Value(node) => Some(*node),
            _ => None,
        });
        if let Some(node) = value {
            let file = resolver.program.class_file(ancestor);
            let scope = Scope {
                file,
                func: resolver.program.global_func(file, facts.parent_func),
                class_body: ancestor,
                ctx: class,
            };
            return Some((scope, node));
        }
    }
    None
}

/// What the initializer chain decides about a field.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Decided<T> {
    /// No initializer passes the field: class attributes decide.
    #[default]
    Open,
    /// An initializer passes it: this value (`None` / [`Sym::NONE`] when it is not a constant).
    Passed(T),
}

#[derive(Debug, Default)]
struct Chain {
    status: Decided<Option<u16>>,
    detail: Decided<Sym>,
}

/// Call arguments as `(keyword or NONE, value)`.
type Arguments = SmallVec<[(Sym, NodeId); 4]>;

/// A base-initializer call found in an `__init__`.
struct BaseInit {
    args: Arguments,
    /// Positional arguments to skip: `1` for `<Base>.__init__(self, …)`.
    offset: usize,
    /// Where the chain continues in the linearization: the next `__init__` is searched from here.
    next_from: usize,
    /// The call reaches the base initializer itself, so positional arguments are `(status_code, detail)`.
    reaches_base: bool,
}

/// Follow the initializer chain of `class` (spec 4.4, step 1).
fn initializer_chain(resolver: &mut Resolver<'_>, class: ClassId) -> Chain {
    let mut chain = Chain::default();
    let lin_len = resolver.lin[class as usize].len();
    let mut from = 0;
    // Each step moves strictly forward along the linearization, so this ends.
    while let Some((position, init)) = next_init(resolver, class, from) {
        let Some(call) = base_init_call(resolver, class, position, init) else { break };
        let file = resolver.program.func_file(init);
        let scope = Scope { file, func: init, class_body: NONE, ctx: class };
        let pick = |keyword: Sym, position: usize| -> Option<NodeId> {
            call.args.iter().find(|(name, _)| *name == keyword).map(|(_, node)| *node).or_else(|| {
                if !call.reaches_base {
                    return None;
                }
                call.args.iter().filter(|(name, _)| name.is_none()).nth(call.offset + position).map(|(_, node)| *node)
            })
        };
        let status_node = pick(resolver.names.status_code, 0);
        let detail_node = pick(resolver.names.detail, 1);
        if chain.status == Decided::Open
            && let Some(node) = status_node
        {
            chain.status = Decided::Passed(chain_status(resolver, class, scope, node));
        }
        if chain.detail == Decided::Open
            && let Some(node) = detail_node
        {
            chain.detail = Decided::Passed(chain_detail(resolver, class, scope, node));
        }
        let decided = chain.status != Decided::Open && chain.detail != Decided::Open;
        if decided || call.reaches_base || call.next_from >= lin_len {
            break;
        }
        from = call.next_from;
    }
    chain
}

/// The first class at or after `from` in `class`'s linearization that defines `__init__` and takes part in the
/// chain (a scanned class that is itself one of `base-classes` is the base initializer, not a link).
fn next_init(resolver: &Resolver<'_>, class: ClassId, from: usize) -> Option<(usize, FuncId)> {
    let lin = &resolver.lin[class as usize];
    for (position, &ancestor) in lin.iter().enumerate().skip(from) {
        if resolver.is_base_class[ancestor as usize] {
            return None;
        }
        if let Some(init) = resolver.direct_method(ancestor, resolver.names.init) {
            return Some((position, init));
        }
    }
    None
}

/// The base-initializer call in `init` (defined by `class`'s ancestor at `position`): `super().__init__(…)`,
/// `super(C, self).__init__(…)` or `<Base>.__init__(self, …)` for an ancestor or a configured base class.
fn base_init_call(resolver: &mut Resolver<'_>, class: ClassId, position: usize, init: FuncId) -> Option<BaseInit> {
    let init_name = resolver.names.init;
    let file = resolver.program.func_file(init);
    let scope = Scope { file, func: init, class_body: NONE, ctx: class };
    let program = resolver.program;
    let facts = &program.files[file as usize];
    for site in &program.func(init).calls {
        let Some(record) = facts.call(site.call) else { continue };
        let Node::Attr(receiver, attr) = facts.node(record.callee) else { continue };
        if attr != init_name {
            continue;
        }
        let args: Arguments = facts.call_args(record).iter().map(|arg| (arg.keyword, arg.value)).collect();
        if let Node::Call(inner) = facts.node(receiver) {
            let is_super = facts.call(inner).is_some_and(
                |inner| matches!(facts.node(inner.callee), Node::Name(name) if resolver.strings.get(name) == "super"),
            );
            if !is_super {
                continue;
            }
            let next = next_init(resolver, class, position + 1);
            let next_from = next.map_or(usize::MAX, |(next, _)| next);
            return Some(BaseInit { args, offset: 0, next_from, reaches_base: next.is_none() });
        }
        let mut targets = Targets::new();
        resolver.eval(scope, receiver, 0, &mut targets);
        if targets.iter().any(|&target| resolver.is_base_class_target(target)) {
            return Some(BaseInit { args, offset: 1, next_from: usize::MAX, reaches_base: true });
        }
        let lin = &resolver.lin[class as usize];
        let ancestor = targets.iter().find_map(|&target| match target {
            Target::Class(base) => lin.iter().position(|&class| class == base),
            _ => None,
        });
        if let Some(base_position) = ancestor {
            let next = next_init(resolver, class, base_position);
            let next_from = next.map_or(usize::MAX, |(next, _)| next);
            return Some(BaseInit { args, offset: 1, next_from, reaches_base: next.is_none() });
        }
    }
    None
}

/// The class attribute an initializer argument reads: `self.X`, `cls.X`, `type(self).X`, `self.__class__.X`, where
/// `self` is the first parameter of `init`.
fn self_attribute(resolver: &Resolver<'_>, init: FuncId, file: u32, node: NodeId) -> Option<Sym> {
    let facts = &resolver.program.files[file as usize];
    let first = resolver.program.func(init).params.first().map(|param| param.name)?;
    let is_self = |node: NodeId| matches!(facts.node(node), Node::Name(name) if name == first);
    let Node::Attr(base, attr) = facts.node(node) else { return None };
    let receiver_is_class = match facts.node(base) {
        Node::Name(name) => name == first,
        Node::Call(call) => facts.call(call).is_some_and(|record| {
            let args = facts.call_args(record);
            matches!(facts.node(record.callee), Node::Name(name) if resolver.strings.get(name) == "type")
                && args.len() == 1
                && args[0].keyword.is_none()
                && is_self(args[0].value)
        }),
        Node::Attr(inner, dunder) => resolver.strings.get(dunder) == "__class__" && is_self(inner),
        _ => false,
    };
    receiver_is_class.then_some(attr)
}

/// A name bound in `func` by something other than an import: a parameter or an assigned local.
fn is_assigned_local(resolver: &Resolver<'_>, func: FuncId, name: Sym) -> bool {
    if func == NONE {
        return false;
    }
    let facts = resolver.program.func(func);
    !facts.globals.contains(&name)
        && (facts.params.iter().any(|param| param.name == name)
            || bindings_of(&facts.locals, name)
                .iter()
                .any(|(_, bind)| !matches!(bind, Bind::Module(_) | Bind::From(..))))
}

/// The status an initializer argument passes (spec 4.4 argument table).
fn chain_status(resolver: &mut Resolver<'_>, class: ClassId, scope: Scope, node: NodeId) -> Option<u16> {
    let init = scope.func;
    let file = scope.file;
    if let Some(attr) = self_attribute(resolver, init, file, node) {
        let (scope, value) = attribute_binding(resolver, class, attr)?;
        return eval_status(resolver, scope, value);
    }
    if let Node::Name(name) = resolver.program.files[file as usize].node(node) {
        if let Some(param) = resolver.program.func(init).params.iter().find(|param| param.name == name).copied() {
            if param.default == NONE {
                return None;
            }
            let defining = resolver.annotation_scope(init, class);
            return eval_status(resolver, defining, param.default);
        }
        if is_assigned_local(resolver, init, name) {
            return None;
        }
    }
    eval_status(resolver, scope, node)
}

/// The detail an initializer argument passes: a constant, a class attribute, or [`Sym::NONE`].
fn chain_detail(resolver: &mut Resolver<'_>, class: ClassId, scope: Scope, node: NodeId) -> Sym {
    if let Some(attr) = self_attribute(resolver, scope.func, scope.file, node) {
        return attribute_binding(resolver, class, attr)
            .map_or(Sym::NONE, |(scope, value)| eval_string(resolver, scope, value));
    }
    eval_string(resolver, scope, node)
}

/// A status code from an expression (spec 4.4 status forms).
pub(crate) fn eval_status(resolver: &mut Resolver<'_>, scope: Scope, node: NodeId) -> Option<u16> {
    let facts = &resolver.program.files[scope.file as usize];
    match facts.node(node) {
        Node::Int(value) => return status::from_int(value),
        Node::Name(name) => {
            if let Some(code) = status::from_http_constant(resolver.strings.get(name)) {
                return Some(code);
            }
        }
        Node::Attr(base, attr) => {
            let attr_text = resolver.strings.get(attr);
            if let Some(code) = status::from_http_constant(attr_text) {
                return Some(code);
            }
            let base_name = match facts.node(base) {
                Node::Name(name) | Node::Attr(_, name) => resolver.strings.get(name),
                _ => "",
            };
            if base_name == "HTTPStatus"
                && let Some(code) = status::from_http_status_member(attr_text)
            {
                return Some(code);
            }
        }
        _ => {}
    }
    let mut targets = Targets::new();
    resolver.eval(scope, node, 0, &mut targets);
    let mut result: Option<u16> = None;
    for target in targets {
        let code = match target {
            Target::Int(value) => status::from_int(value),
            Target::External(path) => status_of_path(resolver.strings.get(path)),
            _ => None,
        };
        match (code, result) {
            (Some(code), None) => result = Some(code),
            (Some(code), Some(previous)) if code != previous => return None,
            _ => {}
        }
    }
    result
}

/// `starlette.status.HTTP_404_NOT_FOUND`, `http.HTTPStatus.NOT_FOUND`.
fn status_of_path(path: &str) -> Option<u16> {
    let mut segments = path.rsplit('.');
    let last = segments.next()?;
    if let Some(code) = status::from_http_constant(last) {
        return Some(code);
    }
    (segments.next() == Some("HTTPStatus")).then(|| status::from_http_status_member(last)).flatten()
}

/// A constant string (detail or code): a literal, or a name resolving to a module- or class-level constant.
/// A bare name bound in the enclosing function is not a constant. [`Sym::NONE`] when not constant.
pub(crate) fn eval_string(resolver: &mut Resolver<'_>, scope: Scope, node: NodeId) -> Sym {
    match resolver.program.files[scope.file as usize].node(node) {
        Node::Str(text) => return text,
        Node::Name(name) if is_assigned_local(resolver, scope.func, name) => return Sym::NONE,
        Node::Name(_) | Node::Attr(..) => {}
        _ => return Sym::NONE,
    }
    let mut targets = Targets::new();
    resolver.eval(scope, node, 0, &mut targets);
    let mut result = Sym::NONE;
    for target in targets {
        if let Target::Str(text) = target {
            if result.is_none() {
                result = text;
            } else if result != text {
                return Sym::NONE;
            }
        }
    }
    result
}

/// Does `pattern` match error `id`?
pub(crate) fn pattern_matches(resolver: &Resolver<'_>, table: &ErrorTable, id: u32, pattern: &Pattern) -> bool {
    let Some(error) = table.errors.get(id as usize) else { return false };
    let strings = &resolver.strings;
    if error.class == NONE {
        let view = ErrorView { status: error.status, class: None, code: None, ancestors: &[] };
        return pattern.matches(&view);
    }
    let class_view = |class: ClassId| {
        let file = resolver.program.class_file(class);
        (strings.get(resolver.program.files[file as usize].module), strings.get(resolver.program.class(class).qualname))
    };
    let ancestors: SmallVec<[(&str, &str); 4]> =
        resolver.lin[error.class as usize].iter().skip(1).map(|&class| class_view(class)).collect();
    let view = ErrorView {
        status: error.status,
        class: Some(class_view(error.class)),
        code: error.code.as_deref(),
        ancestors: &ancestors,
    };
    pattern.matches(&view)
}

#[cfg(test)]
mod tests;
