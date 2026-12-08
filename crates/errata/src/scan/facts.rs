//! Compact per-file facts: what survives a file's AST.
//!
//! Expressions that matter for resolution are lowered into a small arena of [`Node`]s (12 bytes each) with
//! `u32` links; names are [`Sym`]s of the file's interner until the link stage re-interns them globally. Nothing
//! here borrows from the source text or the AST.

use crate::model::Diagnostic;
use crate::patterns::Pattern;
use crate::resolve::intern::{Interner, Sym};

/// Index into [`FileFacts::nodes`]; [`NONE`] is absent.
pub(crate) type NodeId = u32;
/// Index into [`FileFacts::functions`] / [`FileFacts::classes`] / [`FileFacts::calls`] (file-local).
pub(crate) type LocalId = u32;
pub(crate) const NONE: u32 = u32::MAX;

/// A lowered expression.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Node {
    Name(Sym),
    Attr(NodeId, Sym),
    /// A call; the payload indexes [`FileFacts::calls`].
    Call(LocalId),
    Str(Sym),
    Int(i32),
    /// Alternatives: `A if c else B`, `A or B`. `(start, len)` in [`FileFacts::lists`].
    Alt(u32, u32),
    /// Tuple or list display. `(start, len)` in [`FileFacts::lists`].
    Tuple(u32, u32),
    Subscript(NodeId, NodeId),
    /// `A | B` (annotations).
    BitOr(NodeId, NodeId),
    Await(NodeId),
    NoneLit,
    Other,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Arg {
    /// Keyword name, or [`Sym::NONE`] for a positional argument.
    pub(crate) keyword: Sym,
    pub(crate) value: NodeId,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct CallRec {
    pub(crate) callee: NodeId,
    pub(crate) args_start: u32,
    pub(crate) args_len: u32,
    pub(crate) line: u32,
}

/// How a name is bound in a scope. Several bindings of one name are a flow-insensitive union.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Bind {
    /// `import a.b` binds `a` to module `a`; `import a.b as c` binds `c` to module `a.b`.
    Module(Sym),
    /// `from m import n`: module path (absolute) and name.
    From(Sym, Sym),
    Func(LocalId),
    Class(LocalId),
    /// `x = expr` (also `with expr as x`, `x := expr`).
    Value(NodeId),
    /// `x: T` (the annotation).
    Annot(NodeId),
    /// Bound to something we do not track (loop targets, unpacking, `except … as e`).
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ParamKind {
    PositionalOnly,
    Regular,
    KeywordOnly,
    VarArgs,
    VarKeywords,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Param {
    pub(crate) name: Sym,
    pub(crate) kind: ParamKind,
    pub(crate) annotation: NodeId,
    pub(crate) default: NodeId,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct RaiseSite {
    /// The raised expression; [`NONE`] for a bare `raise`.
    pub(crate) expr: NodeId,
    pub(crate) line: u32,
    /// Innermost guard frame, `0` for none (see [`FuncFacts::guards`]).
    pub(crate) guard: u32,
    /// Bare `raise`, or `raise e` of the name bound by an enclosing `except … as e`.
    pub(crate) reraise: bool,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct CallSite {
    pub(crate) call: LocalId,
    pub(crate) guard: u32,
    /// Implied by the syntax rather than written as a call (`with x:` calls `x.__enter__()`); not counted in the
    /// call-site statistics.
    pub(crate) implied: bool,
}

/// One `try` with at least one swallowing handler, or one `with contextlib.suppress(…)` candidate.
#[derive(Debug, Clone)]
pub(crate) struct GuardFrame {
    /// Enclosing frame (1-based), `0` for none.
    pub(crate) parent: u32,
    pub(crate) kind: GuardKind,
}

#[derive(Debug, Clone)]
pub(crate) enum GuardKind {
    /// Every handler in order: the type it catches ([`NONE`] for a bare `except:`) and whether it swallows.
    Try(Vec<(NodeId, bool)>),
    /// `with <callee>(<args>):` whose callee is named `suppress`; resolved at link time.
    Suppress(LocalId),
}

/// A decorator: `@callee` or `@callee(…)` with its first positional or `exception=` argument.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Decorator {
    pub(crate) callee: NodeId,
    /// The first positional or `exception=` argument, or [`NONE`].
    pub(crate) catches: NodeId,
}

pub(crate) const FLAG_STATIC: u8 = 1;
pub(crate) const FLAG_CLASSMETHOD: u8 = 2;
pub(crate) const FLAG_PROPERTY: u8 = 4;

#[derive(Debug, Clone)]
pub(crate) struct FuncFacts {
    pub(crate) qualname: Sym,
    pub(crate) name: Sym,
    /// Line of the `def` (where a function pragma goes).
    pub(crate) line: u32,
    /// Class whose body defines this function directly, or [`NONE`].
    pub(crate) class: LocalId,
    /// Lexically enclosing function, or [`NONE`].
    pub(crate) parent: LocalId,
    pub(crate) flags: u8,
    pub(crate) decorators: Vec<Decorator>,
    pub(crate) params: Vec<Param>,
    pub(crate) returns: NodeId,
    /// Local bindings, sorted by name after extraction.
    pub(crate) locals: Vec<(Sym, Bind)>,
    /// Names declared `global` / `nonlocal`: never local.
    pub(crate) globals: Vec<Sym>,
    pub(crate) raises: Vec<RaiseSite>,
    pub(crate) calls: Vec<CallSite>,
    pub(crate) guards: Vec<GuardFrame>,
    /// `self.attr = value` / `self.attr: T` in `__init__`: `(attr, node, is_annotation)`.
    pub(crate) self_attrs: Vec<(Sym, NodeId, bool)>,
}

impl FuncFacts {
    pub(crate) fn has(&self, flag: u8) -> bool {
        self.flags & flag != 0
    }
}

#[derive(Debug, Clone)]
pub(crate) struct ClassFacts {
    pub(crate) qualname: Sym,
    pub(crate) name: Sym,
    pub(crate) line: u32,
    /// Lexically enclosing function, or [`NONE`].
    pub(crate) parent_func: LocalId,
    pub(crate) bases: Vec<NodeId>,
    /// Class-body bindings (methods, nested classes, attributes), sorted by name after extraction.
    pub(crate) members: Vec<(Sym, Bind)>,
}

#[derive(Debug, Clone)]
pub(crate) enum Pragma {
    /// `# errata: ignore`
    All,
    /// `# errata: ignore[P, …]` (unparseable patterns are reported and dropped).
    Patterns(Vec<Pattern>),
}

/// Everything one file contributes.
#[derive(Debug, Default)]
pub(crate) struct FileFacts {
    pub(crate) module: Sym,
    pub(crate) nodes: Vec<Node>,
    pub(crate) lists: Vec<NodeId>,
    pub(crate) calls: Vec<CallRec>,
    pub(crate) args: Vec<Arg>,
    /// Module-level bindings, sorted by name after extraction.
    pub(crate) bindings: Vec<(Sym, Bind)>,
    /// `from m import *`, absolute module paths.
    pub(crate) stars: Vec<Sym>,
    pub(crate) functions: Vec<FuncFacts>,
    pub(crate) classes: Vec<ClassFacts>,
    /// `(line, pragma)`, sorted by line.
    pub(crate) pragmas: Vec<(u32, Pragma)>,
    pub(crate) diagnostics: Vec<Diagnostic>,
    /// The file-local interner; emptied by the link stage once its strings are re-interned.
    pub(crate) strings: Interner,
}

impl FileFacts {
    pub(crate) fn node(&self, id: NodeId) -> Node {
        self.nodes.get(id as usize).copied().unwrap_or(Node::Other)
    }

    pub(crate) fn list(&self, start: u32, len: u32) -> &[NodeId] {
        self.lists.get(start as usize..(start + len) as usize).unwrap_or(&[])
    }

    pub(crate) fn call(&self, id: LocalId) -> Option<&CallRec> {
        self.calls.get(id as usize)
    }

    pub(crate) fn call_args(&self, call: &CallRec) -> &[Arg] {
        self.args.get(call.args_start as usize..(call.args_start + call.args_len) as usize).unwrap_or(&[])
    }

    pub(crate) fn pragma_at(&self, line: u32) -> Option<&Pragma> {
        if self.pragmas.is_empty() {
            return None;
        }
        self.pragmas
            .binary_search_by_key(&line, |(pragma_line, _)| *pragma_line)
            .ok()
            .map(|index| &self.pragmas[index].1)
    }
}

/// Binary search a sorted binding list for every binding of `name`.
pub(crate) fn bindings_of(list: &[(Sym, Bind)], name: Sym) -> &[(Sym, Bind)] {
    let start = list.partition_point(|(sym, _)| *sym < name);
    let end = start + list[start..].partition_point(|(sym, _)| *sym == name);
    &list[start..end]
}
