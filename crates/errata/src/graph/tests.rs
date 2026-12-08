//! Tests of call graph construction: raise sites, callees, receiver types, raising parameters, masks.

use crate::config::PartialConfig;
use crate::model::DiagnosticKind;
use crate::testing::{ERRORS, scan_default, scan_files};

fn scan_module(source: &str) -> crate::testing::Scanned {
    scan_default(&[("app/__init__.py", ""), ("app/errors.py", ERRORS), ("app/mod.py", source)])
}

/// Spec 4.5: every row of the raise-site table.
#[test]
fn raise_sites() {
    let scanned = scan_module(
        r#"
from fastapi import HTTPException, status
from app.errors import NotFound, Conflict, BadRequest
from app import errors

DETAIL = "Constant detail"

def class_itself():
    raise NotFound

def called_with_cause():
    try:
        pass
    except KeyError as exc:
        raise errors.Conflict() from exc

def branches(flag):
    raise (NotFound() if flag else Conflict()) from None

def alternatives(flag):
    raise flag or BadRequest

def inline_keywords():
    raise HTTPException(status_code=status.HTTP_400_BAD_REQUEST, detail="Invalid input")

def inline_positional():
    raise HTTPException(404, DETAIL)

def inline_dynamic_detail(name):
    raise HTTPException(status_code=400, detail=f"bad {name}")

def inline_dynamic_status(code):
    raise HTTPException(status_code=code, detail="x")

def local_variable(flag):
    error = NotFound()
    if flag:
        error = HTTPException(status_code=409, detail="Local inline")
    raise error

def make_error() -> Conflict:
    return Conflict()

def factory():
    raise make_error()

def reraise():
    try:
        class_itself()
    except NotFound as exc:
        raise exc

def bare_reraise():
    try:
        class_itself()
    except NotFound:
        raise

def builtin():
    raise ValueError("nope")

def unknown():
    raise something_undefined()
"#,
    );
    scanned.expect("app.mod:class_itself", &["NotFound"]);
    scanned.expect("app.mod:called_with_cause", &["Conflict"]);
    scanned.expect("app.mod:branches", &["Conflict", "NotFound"]);
    scanned.expect("app.mod:alternatives", &["BadRequest"]);
    scanned.expect("app.mod:inline_keywords", &["400:Invalid input"]);
    scanned.expect("app.mod:inline_positional", &["404:Constant detail"]);
    scanned.expect("app.mod:inline_dynamic_detail", &["400:?"]);
    scanned.expect("app.mod:inline_dynamic_status", &[]);
    scanned.expect("app.mod:local_variable", &["409:Local inline", "NotFound"]);
    scanned.expect("app.mod:factory", &["Conflict"]);
    scanned.expect("app.mod:reraise", &["NotFound"]);
    scanned.expect("app.mod:bare_reraise", &["NotFound"]);
    scanned.expect("app.mod:builtin", &[]);
    scanned.expect("app.mod:unknown", &[]);
    assert_eq!(scanned.diagnostics(DiagnosticKind::UnresolvedStatus), 1);
    assert_eq!(scanned.entry("400:?").detail, None);
}

/// Spec 4.6: the callee table.
#[test]
fn callee_resolution() {
    let scanned = scan_module(
        r"
from app.errors import NotFound, Conflict, BadRequest, ListingNotFound

def helper():
    raise NotFound()

class Base:
    def __init__(self):
        raise BadRequest()

    def run(self):
        self.step()

    def step(self):
        raise NotFound()

    @classmethod
    def build(cls):
        return cls.make()

    @classmethod
    def make(cls):
        raise Conflict()

    @staticmethod
    def static():
        raise Conflict()

class Sub(Base):
    def step(self):
        raise ListingNotFound()

    def parent(self):
        super().step()

def plain():
    helper()

def construct():
    Base()

def class_method():
    Base.step(None)

def static_call():
    Sub.static()

def nested():
    def inner():
        helper()
    return 1

def in_lambda_and_comprehension(items):
    f = lambda: helper()
    return [helper() for _ in items]

def decorator_and_default(x=helper()):
    @decorate(helper())
    def inner():
        pass
    return x
",
    );
    scanned.expect("app.mod:plain", &["NotFound"]);
    scanned.expect("app.mod:construct", &["BadRequest"]);
    scanned.expect("app.mod:class_method", &["NotFound"]);
    scanned.expect("app.mod:static_call", &["Conflict"]);
    scanned.expect("app.mod:Base.run", &["NotFound"]);
    // Context classes: `Sub.run` resolves `self.step` along `Sub`'s bases.
    scanned.expect("app.mod:Sub.run", &["ListingNotFound"]);
    scanned.expect("app.mod:Sub.parent", &["NotFound"]);
    scanned.expect("app.mod:Base.build", &["Conflict"]);
    scanned.expect("app.mod:Sub.build", &["Conflict"]);
    scanned.expect("app.mod:nested", &["NotFound"]);
    scanned.expect("app.mod:in_lambda_and_comprehension", &["NotFound"]);
    scanned.expect("app.mod:decorator_and_default", &[]);
}

/// Spec 4.6: types of expressions for receivers, and subclass expansion for typed receivers.
#[test]
fn receiver_types() {
    let files = [
        ("app/__init__.py", ""),
        ("app/errors.py", ERRORS),
        (
            "app/repo.py",
            r#"
from typing import Optional, Annotated, Union
from app.errors import NotFound, Conflict, BadRequest

class Repo:
    def get(self):
        raise NotFound()

class CachedRepo(Repo):
    def get(self):
        raise Conflict()

class Other:
    def get(self):
        raise BadRequest()

class Service:
    repo: Repo

    def __init__(self, other: "Other"):
        self.other = other
        self.made = Other()

    @property
    def current(self) -> Repo:
        return self.repo

    def via_class_annotation(self):
        self.repo.get()

    def via_init_assignment(self):
        self.made.get()

    def via_property(self):
        self.current.get()

shared = Other()

def make() -> Optional[Repo]:
    return None
"#,
        ),
        (
            "app/api.py",
            r#"
from typing import Annotated, Optional, Union
from app.repo import Repo, Other, Service, shared, make

def annotated(repo: Annotated[Repo, "dep"]):
    repo.get()

def optional(repo: Optional["Other"] = None):
    repo.get()

def union(repo: Union[Other, None]):
    repo.get()

def pipe(repo: Other | None):
    repo.get()

def assigned():
    repo = Other()
    repo.get()

def with_statement():
    with Other() as repo:
        repo.get()

def module_instance():
    shared.get()

def return_annotation():
    make().get()

async def awaited(service: Service):
    other = await service_factory()
    (await other).get()

def call_result():
    Other().get()
"#,
        ),
    ];
    let scanned = scan_default(&files);
    // A typed receiver is the class and every scanned subclass.
    scanned.expect("app.api:annotated", &["Conflict", "NotFound"]);
    scanned.expect("app.api:optional", &["BadRequest"]);
    scanned.expect("app.api:union", &["BadRequest"]);
    scanned.expect("app.api:pipe", &["BadRequest"]);
    scanned.expect("app.api:assigned", &["BadRequest"]);
    scanned.expect("app.api:with_statement", &["BadRequest"]);
    scanned.expect("app.api:module_instance", &["BadRequest"]);
    scanned.expect("app.api:return_annotation", &["Conflict", "NotFound"]);
    scanned.expect("app.api:call_result", &["BadRequest"]);
    scanned.expect("app.repo:Service.via_class_annotation", &["Conflict", "NotFound"]);
    scanned.expect("app.repo:Service.via_init_assignment", &["BadRequest"]);
    scanned.expect("app.repo:Service.via_property", &["Conflict", "NotFound"]);
}

/// Spec 4.6: raising parameters belong to the call site; defaults apply when the argument is omitted.
#[test]
fn raising_parameters() {
    let scanned = scan_module(
        r#"
from app.errors import NotFound, Conflict, BadRequest

async def get_one(query, allow_none=True, not_found_error=NotFound):
    if not allow_none:
        raise not_found_error()

def read(data, *, too_large, invalid):
    if data:
        raise too_large
    raise invalid()

class Finder:
    def find(self, error=BadRequest):
        raise error()

async def default_caller():
    return await get_one(1)

async def keyword_caller():
    return await get_one(1, not_found_error=Conflict)

async def positional_caller():
    return await get_one(1, False, BadRequest)

def both():
    read(b"", too_large=Conflict, invalid=BadRequest)

def method_caller(finder: Finder):
    finder.find(NotFound)

def method_default(finder: Finder):
    finder.find()

def forwards(error=Conflict):
    return get_one(1, not_found_error=error)

def forwarded():
    forwards(BadRequest)

def instance_argument():
    read(b"", too_large=Conflict(), invalid=BadRequest)

def swallowed_inside(error):
    try:
        raise error
    except Exception:
        pass

def filtered_inside(error):
    raise error  # errata: ignore[Conflict]

def guarded_callee():
    swallowed_inside(NotFound)
    filtered_inside(Conflict)
    filtered_inside(BadRequest)
"#,
    );
    scanned.expect("app.mod:get_one", &[]);
    scanned.expect("app.mod:read", &[]);
    scanned.expect("app.mod:default_caller", &["NotFound"]);
    scanned.expect("app.mod:keyword_caller", &["Conflict"]);
    scanned.expect("app.mod:positional_caller", &["BadRequest"]);
    scanned.expect("app.mod:both", &["BadRequest", "Conflict"]);
    scanned.expect("app.mod:method_caller", &["NotFound"]);
    scanned.expect("app.mod:method_default", &["BadRequest"]);
    // Spec 4.6: an error class, a call of an error class or an inline base-class call counts; forwarding a
    // parameter contributes nothing (spec 8).
    scanned.expect("app.mod:forwards", &[]);
    scanned.expect("app.mod:forwarded", &[]);
    scanned.expect("app.mod:instance_argument", &["BadRequest", "Conflict"]);
    // What filters the `raise` inside the callee (a swallowing handler, a pragma on its line) filters what the
    // parameter contributes to every caller.
    scanned.expect("app.mod:guarded_callee", &["BadRequest"]);
}

/// Spec 4.6: call-through for configured callables; other function references are not calls.
#[test]
fn call_through_and_references() {
    let scanned = scan_module(
        r"
import asyncio
from fastapi import BackgroundTasks
from starlette.concurrency import run_in_threadpool
from app.errors import NotFound

def blocking():
    raise NotFound()

async def threaded():
    await asyncio.to_thread(blocking)

async def pooled():
    await run_in_threadpool(blocking, 1)

def background(tasks: BackgroundTasks):
    tasks.add_task(blocking)

class Dependency:
    def __call__(self):
        raise NotFound()

dependency = Dependency()

def calls_instance():
    dependency()
",
    );
    scanned.expect("app.mod:threaded", &["NotFound"]);
    scanned.expect("app.mod:pooled", &["NotFound"]);
    scanned.expect("app.mod:background", &[]);
    scanned.expect("app.mod:calls_instance", &["NotFound"]);
    scanned.expect("app.mod:Dependency.__call__", &["NotFound"]);
}

/// Annotations type receivers but never count as raised classes; call-through may name a scanned function
/// and keeps the ordinary edge; `contextlib.suppress` is recognised under an alias.
#[test]
fn declared_types_call_through_and_suppress_alias() {
    let files = [
        ("app/__init__.py", ""),
        ("app/errors.py", ERRORS),
        (
            "app/utils.py",
            "from app.errors import Conflict\n\ndef retry(fn, *args):\n    if not args:\n        raise Conflict()\n    return fn(*args)\n",
        ),
        (
            "app/mod.py",
            r"
from contextlib import suppress as ignoring
from app.errors import AppError, NotFound, BadRequest
from app.utils import retry
from app import utils

OVERRIDE: type[AppError] | None = None

def declared_module_level():
    raise (OVERRIDE or BadRequest)()

def declared_local(flag):
    error: type[AppError] = NotFound
    raise error()

def fetch():
    raise NotFound()

def via_retry():
    return retry(fetch, 1)

def via_module():
    return utils.retry(fetch)

def aliased_suppress():
    with ignoring(NotFound):
        fetch()
",
        ),
    ];
    let overrides = PartialConfig { call_through: Some(vec!["app.utils.retry".into()]), ..PartialConfig::default() };
    let scanned = scan_files(&files, overrides);
    scanned.expect("app.mod:declared_module_level", &["BadRequest"]);
    scanned.expect("app.mod:declared_local", &["NotFound"]);
    scanned.expect("app.mod:via_retry", &["Conflict", "NotFound"]);
    scanned.expect("app.mod:via_module", &["Conflict", "NotFound"]);
    scanned.expect("app.mod:aliased_suppress", &[]);
}

/// Spec 4.7: masking by `try` handlers and `contextlib.suppress`.
#[test]
fn try_except_masking() {
    let scanned = scan_module(
        r#"
import contextlib
from contextlib import suppress
from fastapi import HTTPException
from app.errors import NotFound, ListingNotFound, Conflict, BadRequest

def raises_all(kind):
    if kind == 1: raise ListingNotFound()
    if kind == 2: raise Conflict()
    raise HTTPException(status_code=400, detail="Inline")

def by_class():
    try:
        raises_all(1)
    except NotFound:
        return None

def by_base_class():
    try:
        raises_all(1)
    except HTTPException:
        return None

def by_exception():
    try:
        raises_all(1)
    except Exception:
        pass

def bare():
    try:
        raises_all(1)
    except:
        pass

def unrelated():
    try:
        raises_all(1)
    except (KeyError, ValueError):
        pass

def tuple_of_classes():
    try:
        raises_all(1)
    except (NotFound, Conflict):
        pass

def reraising_handler():
    try:
        raises_all(1)
    except NotFound as exc:
        if exc:
            raise exc
        return None

def handler_raise():
    try:
        raises_all(1)
    except NotFound:
        raise BadRequest()

def nested_guards():
    try:
        try:
            raises_all(1)
        except Conflict:
            pass
    except NotFound:
        pass

def else_and_finally():
    try:
        pass
    except Exception:
        pass
    else:
        raise Conflict()
    finally:
        raises_all(1)

def raise_in_body():
    try:
        raise Conflict()
    except Conflict:
        pass

def suppressed():
    with contextlib.suppress(NotFound):
        raises_all(1)

def suppressed_imported():
    with suppress(Exception):
        raises_all(1)
"#,
    );
    scanned.expect("app.mod:by_class", &["400:Inline", "Conflict"]);
    scanned.expect("app.mod:by_base_class", &[]);
    scanned.expect("app.mod:by_exception", &[]);
    scanned.expect("app.mod:bare", &[]);
    scanned.expect("app.mod:unrelated", &["400:Inline", "Conflict", "ListingNotFound"]);
    scanned.expect("app.mod:tuple_of_classes", &["400:Inline"]);
    scanned.expect("app.mod:reraising_handler", &["400:Inline", "Conflict", "ListingNotFound"]);
    scanned.expect("app.mod:handler_raise", &["400:Inline", "BadRequest", "Conflict"]);
    scanned.expect("app.mod:nested_guards", &["400:Inline"]);
    scanned.expect("app.mod:else_and_finally", &["400:Inline", "Conflict", "ListingNotFound"]);
    scanned.expect("app.mod:raise_in_body", &[]);
    scanned.expect("app.mod:suppressed", &["400:Inline", "Conflict"]);
    scanned.expect("app.mod:suppressed_imported", &[]);
}

/// Spec 4.8: line pragmas, function pragmas and the `ignore` setting.
#[test]
fn pragmas_and_ignore() {
    let source = r##"
from fastapi import HTTPException
from app.errors import NotFound, ListingNotFound, Conflict, BadRequest

def raises_all(kind):
    if kind == 1: raise ListingNotFound()
    if kind == 2: raise Conflict()
    raise HTTPException(status_code=500, detail="Inline")

def raise_line():
    raise NotFound()  # errata: ignore

def call_line():
    raises_all(1)  # errata: ignore[NotFound+, 5xx]

def call_line_multiline():
    raises_all(  # errata: ignore[Conflict]
        2,
    )

def function_pragma():  # errata: ignore[409]
    raises_all(1)

def function_all():  # errata: ignore
    raises_all(1)

def caller():
    function_pragma()

def not_a_pragma():
    text = "# errata: ignore"
    raises_all(1)

def bad_pattern():
    raises_all(1)  # errata: ignore[not a pattern]
"##;
    let files = [("app/__init__.py", ""), ("app/errors.py", ERRORS), ("app/mod.py", source)];
    let scanned = scan_default(&files);
    scanned.expect("app.mod:raise_line", &[]);
    scanned.expect("app.mod:call_line", &["Conflict"]);
    scanned.expect("app.mod:call_line_multiline", &["500:Inline", "ListingNotFound"]);
    scanned.expect("app.mod:function_pragma", &["500:Inline", "ListingNotFound"]);
    scanned.expect("app.mod:function_all", &[]);
    scanned.expect("app.mod:caller", &["500:Inline", "ListingNotFound"]);
    scanned.expect("app.mod:not_a_pragma", &["500:Inline", "Conflict", "ListingNotFound"]);
    scanned.expect("app.mod:bad_pattern", &["500:Inline", "Conflict", "ListingNotFound"]);
    assert_eq!(scanned.diagnostics(DiagnosticKind::Pattern), 1);

    let ignore = |patterns: &[&str]| {
        let overrides = PartialConfig {
            ignore: Some(patterns.iter().map(|&pattern| pattern.to_owned()).collect()),
            ..PartialConfig::default()
        };
        scan_files(&files, overrides)
    };
    ignore(&["5xx"]).expect("app.mod:raises_all", &["Conflict", "ListingNotFound"]);
    ignore(&["409", "ListingNotFound"]).expect("app.mod:raises_all", &["500:Inline"]);
    ignore(&["app.errors.NotFound+"]).expect("app.mod:raises_all", &["500:Inline", "Conflict"]);
    ignore(&["app.errors:Conflict"]).expect("app.mod:raises_all", &["500:Inline", "ListingNotFound"]);
    // Spec 4.8: a configured base class is not an error; its name matches nothing, with or without `+`.
    ignore(&["HTTPException"]).expect("app.mod:raises_all", &["500:Inline", "Conflict", "ListingNotFound"]);
    ignore(&["HTTPException+"]).expect("app.mod:raises_all", &["500:Inline", "Conflict", "ListingNotFound"]);
    ignore(&["AppError+"]).expect("app.mod:raises_all", &["500:Inline"]);
    let broken = ignore(&["not a pattern"]);
    broken.expect("app.mod:raises_all", &["500:Inline", "Conflict", "ListingNotFound"]);
    assert_eq!(broken.diagnostics(DiagnosticKind::Pattern), 2);
}

/// Spec 4.8: patterns also match codes (screaming-snake).
#[test]
fn ignore_by_code() {
    let files = [
        ("app/__init__.py", ""),
        ("app/errors.py", ERRORS),
        (
            "app/mod.py",
            "from app.errors import Conflict, NotFound\n\ndef f(x):\n    if x:\n        raise Conflict()\n    raise NotFound()\n",
        ),
    ];
    let overrides = PartialConfig {
        ignore: Some(vec!["CONFLICT".into()]),
        code_style: Some(crate::config::CodeStyle::ScreamingSnake),
        ..PartialConfig::default()
    };
    scan_files(&files, overrides).expect("app.mod:f", &["NotFound"]);
}

/// Spec 4.9: recursion and mutual recursion are ordinary cycles; masks inside cycles still apply.
#[test]
fn cycles() {
    let scanned = scan_module(
        r"
from app.errors import NotFound, Conflict

def even(n):
    if n == 0:
        raise NotFound()
    return odd(n - 1)

def odd(n):
    if n == 0:
        raise Conflict()
    return even(n - 1)

def recursive(n):
    return recursive(n - 1)

def guarded(n):
    try:
        return cycle_back(n)
    except NotFound:
        return None

def cycle_back(n):
    if n:
        return guarded(n)
    raise NotFound()
",
    );
    scanned.expect("app.mod:even", &["Conflict", "NotFound"]);
    scanned.expect("app.mod:odd", &["Conflict", "NotFound"]);
    scanned.expect("app.mod:recursive", &[]);
    scanned.expect("app.mod:guarded", &[]);
    scanned.expect("app.mod:cycle_back", &["NotFound"]);
}
