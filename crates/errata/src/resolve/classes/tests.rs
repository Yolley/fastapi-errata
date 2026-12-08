//! Tests of error classes: status, detail and code forms, the initializer chain, configured base classes.

use crate::config::{CodeStyle, PartialConfig};
use crate::model::DiagnosticKind;
use crate::testing::{scan_default, scan_files};

const CONSTANTS: &str = r#"
from enum import Enum

NOT_FOUND = 404
GONE_DETAIL = "It is gone"

class ErrorCode(str, Enum):
    MISSION_NOT_FOUND = "Mission not found!"

class Codes:
    TEAPOT = "I_AM_A_TEAPOT"
"#;

const ERRORS: &str = r#"
import http
from http import HTTPStatus
from fastapi import HTTPException, status
from starlette import status as starlette_status
from app.constants import NOT_FOUND, GONE_DETAIL, ErrorCode, Codes

class Base(HTTPException):
    STATUS_CODE = 500
    DETAIL = "Server error"

class Literal(Base):
    STATUS_CODE = 401
    DETAIL = "Literal"

class Named(Base):
    STATUS_CODE = status.HTTP_403_FORBIDDEN
    DETAIL = (
        "Multi-line "
        "detail"
    )

class Starlette(Base):
    STATUS_CODE = starlette_status.HTTP_422_UNPROCESSABLE_ENTITY

class Enumerated(Base):
    STATUS_CODE = HTTPStatus.NOT_FOUND
    DETAIL = ErrorCode.MISSION_NOT_FOUND

class Qualified(Base):
    STATUS_CODE = http.HTTPStatus.CONFLICT

class FromConstant(Base):
    STATUS_CODE = NOT_FOUND
    DETAIL = GONE_DETAIL

class ClassConstant(Base):
    CODE_VALUE = 429
    STATUS_CODE = CODE_VALUE

class Dynamic(Base):
    STATUS_CODE = 400
    DETAIL = f"value {NOT_FOUND}"

class ExplicitCode(Base):
    STATUS_CODE = 418
    CODE = Codes.TEAPOT

class Inherited(Literal):
    pass

class Mixin:
    DETAIL = "From the mixin"

class LeftFirst(Mixin, Literal):
    pass

class Annotated(Literal):
    STATUS_CODE: int

class Unresolved(Base):
    STATUS_CODE = compute_status()

def raise_all(kind):
    if kind == 1: raise Literal()
    if kind == 2: raise Named()
    if kind == 3: raise Starlette()
    if kind == 4: raise Enumerated()
    if kind == 5: raise Qualified()
    if kind == 6: raise FromConstant()
    if kind == 7: raise ClassConstant()
    if kind == 8: raise Dynamic()
    if kind == 9: raise ExplicitCode()
    if kind == 10: raise Inherited()
    if kind == 11: raise LeftFirst()
    if kind == 12: raise Annotated()
    raise Unresolved()
"#;

/// Spec 4.4: status, detail and code forms, attribute lookup along the bases, unresolved status.
#[test]
fn status_detail_and_code_forms() {
    let files = [("app/constants.py", CONSTANTS), ("app/errors.py", ERRORS)];
    let scanned =
        scan_files(&files, PartialConfig { code_style: Some(CodeStyle::ScreamingSnake), ..PartialConfig::default() });
    let check = |name: &str, status: u16, detail: Option<&str>, code: Option<&str>| {
        let entry = scanned.entry(name);
        assert_eq!(entry.status, status, "{name}");
        assert_eq!(entry.detail.as_deref(), detail, "{name}");
        assert_eq!(entry.code.as_deref(), code, "{name}");
    };
    check("Literal", 401, Some("Literal"), Some("LITERAL"));
    check("Named", 403, Some("Multi-line detail"), Some("NAMED"));
    check("Starlette", 422, Some("Server error"), Some("STARLETTE"));
    check("Enumerated", 404, Some("Mission not found!"), Some("ENUMERATED"));
    check("Qualified", 409, Some("Server error"), Some("QUALIFIED"));
    check("FromConstant", 404, Some("It is gone"), Some("FROM_CONSTANT"));
    check("ClassConstant", 429, Some("Server error"), Some("CLASS_CONSTANT"));
    check("Dynamic", 400, None, Some("DYNAMIC"));
    check("ExplicitCode", 418, Some("Server error"), Some("I_AM_A_TEAPOT"));
    check("Inherited", 401, Some("Literal"), Some("INHERITED"));
    // Depth first, left to right: the mixin binds DETAIL before `Literal` does.
    check("LeftFirst", 401, Some("From the mixin"), Some("LEFT_FIRST"));
    // A bare annotation binds nothing: the status comes from `Literal`.
    check("Annotated", 401, Some("Literal"), Some("ANNOTATED"));
    assert!(!scanned.report.map.errors.iter().any(|entry| entry.name.as_deref() == Some("Unresolved")));
    assert_eq!(scanned.diagnostics(DiagnosticKind::UnresolvedStatus), 1);
    assert_eq!(scanned.entry("Inherited").bases, ["app.errors:Literal", "app.errors:Base"]);
    assert_eq!(scanned.entry("LeftFirst").bases, ["app.errors:Mixin", "app.errors:Literal", "app.errors:Base"]);
    assert_eq!(scanned.report.stats.error_classes, 14);
}

/// Spec 4.4: without code-style there is no derived code; an explicit attribute still counts.
#[test]
fn code_style_none() {
    let files = [("app/constants.py", CONSTANTS), ("app/errors.py", ERRORS)];
    let scanned = scan_default(&files);
    assert_eq!(scanned.entry("Literal").code, None);
    assert_eq!(scanned.entry("ExplicitCode").code.as_deref(), Some("I_AM_A_TEAPOT"));
}

/// Spec 4.4: the initializer chain decides each field it passes, before class attributes.
#[test]
fn initializer_chain() {
    let source = r#"
from fastapi import HTTPException
from starlette.exceptions import HTTPException as StarletteHTTPException

class KeywordForm(HTTPException):
    def __init__(self):
        super().__init__(status_code=404, detail="Keyword form")

class PositionalForm(HTTPException):
    def __init__(self, extra=None):
        super().__init__(409, "Positional form")

class Inherits(PositionalForm):
    pass

class OverridesDetail(PositionalForm):
    DETAIL = "Overridden"

class ExplicitBase(StarletteHTTPException):
    def __init__(self):
        StarletteHTTPException.__init__(self, 503, detail="Explicit base")

class ParameterDefaults(HTTPException):
    def __init__(self, status_code=400, detail="ignored"):
        super().__init__(status_code=status_code, detail=detail)

class NoStatus(HTTPException):
    def __init__(self, code):
        super().__init__(status_code=code)

def f(kind):
    if kind == 1: raise KeywordForm()
    if kind == 2: raise PositionalForm()
    if kind == 3: raise Inherits()
    if kind == 4: raise OverridesDetail()
    if kind == 5: raise ExplicitBase()
    if kind == 6: raise ParameterDefaults()
    raise NoStatus(1)
"#;
    let scanned = scan_default(&[("app/errors.py", source)]);
    let check = |name: &str, status: u16, detail: Option<&str>| {
        let entry = scanned.entry(name);
        assert_eq!((entry.status, entry.detail.as_deref()), (status, detail), "{name}");
    };
    check("KeywordForm", 404, Some("Keyword form"));
    check("PositionalForm", 409, Some("Positional form"));
    check("Inherits", 409, Some("Positional form"));
    // The inherited initializer passes a constant detail: the subclass's attribute does not change it.
    check("OverridesDetail", 409, Some("Positional form"));
    check("ExplicitBase", 503, Some("Explicit base"));
    // A parameter status takes its default; a parameter detail is dynamic.
    check("ParameterDefaults", 400, None);
    scanned.expect(
        "app.errors:f",
        &["ExplicitBase", "Inherits", "KeywordForm", "OverridesDetail", "ParameterDefaults", "PositionalForm"],
    );
    assert_eq!(scanned.diagnostics(DiagnosticKind::UnresolvedStatus), 1);
}

/// Pinned readings of spec 4.4: status-attrs are tried in configured order across the whole linearization
/// (attribute first, then class); `HTTPStatus.X.value` is not a status form; `self.X` passed to the base
/// initializer reads class attribute `X`, whatever its name.
#[test]
fn pinned_attribute_readings() {
    let source = r#"
from http import HTTPStatus
from fastapi import HTTPException

class Root(HTTPException):
    STATUS_CODE = 500
    DETAIL = "Root detail"

class MixedCase(Root):
    status_code = 404
    detail = "Lower-case on the subclass"

class FromEnumValue(Root):
    STATUS_CODE = HTTPStatus.NOT_FOUND.value

class SelfFallback(HTTPException):
    OTHER = 400
    def __init__(self):
        super().__init__(status_code=self.OTHER, detail="x")

def f(kind):
    if kind == 1: raise MixedCase()
    if kind == 2: raise FromEnumValue()
    raise SelfFallback()
"#;
    let scanned = scan_default(&[("app/errors.py", source)]);
    let entry = scanned.entry("MixedCase");
    assert_eq!((entry.status, entry.detail.as_deref()), (500, Some("Root detail")));
    let entry = scanned.entry("SelfFallback");
    assert_eq!((entry.status, entry.detail.as_deref()), (400, Some("x")));
    scanned.expect("app.errors:f", &["MixedCase", "SelfFallback"]);
    assert_eq!(scanned.diagnostics(DiagnosticKind::UnresolvedStatus), 1);
}

/// Spec 4.4 (tightened reading): positional arguments count only when the call reaches the base initializer
/// itself. A call into another scanned `__init__` passes fields through the keywords only; its positionals are
/// ignored and the chain continues there.
#[test]
fn positionals_into_a_scanned_initializer_are_ignored() {
    let source = r#"
from fastapi import HTTPException

class Base(HTTPException):
    def __init__(self, status_code=418, detail="ignored"):
        super().__init__(status_code, detail)

class PositionalChild(Base):
    def __init__(self):
        super().__init__(404, "Not passed: positional into a scanned initializer")

class KeywordChild(Base):
    def __init__(self):
        super().__init__(status_code=404, detail="Passed by keyword")

class ExplicitPositional(Base):
    def __init__(self):
        Base.__init__(self, 409, "Not passed either")

def f(kind):
    if kind == 1: raise PositionalChild()
    if kind == 2: raise KeywordChild()
    raise ExplicitPositional()
"#;
    let scanned = scan_default(&[("app/errors.py", source)]);
    let check = |name: &str, status: u16, detail: Option<&str>| {
        let entry = scanned.entry(name);
        assert_eq!((entry.status, entry.detail.as_deref()), (status, detail), "{name}");
    };
    // The chain continues into `Base.__init__`, whose positionals reach the framework: status from the
    // parameter's default, detail from a parameter (null).
    check("PositionalChild", 418, None);
    check("KeywordChild", 404, Some("Passed by keyword"));
    check("ExplicitPositional", 418, None);
}

/// The error-class shapes of a real service: a base that passes class attributes, subclasses that append a reason.
#[test]
fn real_service_shapes() {
    let lib = r#"
from typing import Any
from fastapi import HTTPException, status

class DetailedHTTPException(HTTPException):
    STATUS_CODE = status.HTTP_500_INTERNAL_SERVER_ERROR
    DETAIL = "Server error"

    def __init__(self, **kwargs: dict[str, Any]) -> None:
        super().__init__(status_code=self.STATUS_CODE, detail=self.DETAIL, **kwargs)

class NotAuthenticated(DetailedHTTPException):
    STATUS_CODE = status.HTTP_401_UNAUTHORIZED
    DETAIL = "User not authenticated"

    def __init__(self) -> None:
        super().__init__(headers={"WWW-Authenticate": "Bearer"})

class BadRequest(DetailedHTTPException):
    STATUS_CODE = status.HTTP_400_BAD_REQUEST
    DETAIL = "Bad request"

def authenticate():
    raise NotAuthenticated()
"#;
    let reasons = r#"
from fastapi import HTTPException
from app.errors import BadRequest

class ListingSubmitValidationFailed(BadRequest):
    DETAIL = "Listing is missing required fields for submission"

    def __init__(self, missing: list[str]) -> None:
        from fastapi import status as http_status

        HTTPException.__init__(
            self,
            status_code=http_status.HTTP_400_BAD_REQUEST,
            detail=f"{self.DETAIL}: {', '.join(missing)}",
        )

class BadRequestWithReason(BadRequest):
    def __init__(self, reason: str | None = None) -> None:
        from fastapi import status as http_status

        detail = self.DETAIL if reason is None else f"{self.DETAIL}: {reason}"
        HTTPException.__init__(self, status_code=http_status.HTTP_400_BAD_REQUEST, detail=detail)

class WhitelistEntryInvalid(BadRequestWithReason):
    DETAIL = "Whitelist entry is invalid"

def f(kind):
    if kind == 1: raise ListingSubmitValidationFailed([])
    if kind == 2: raise WhitelistEntryInvalid()
    raise BadRequestWithReason()
"#;
    let scanned = scan_default(&[("app/errors.py", lib), ("app/reasons.py", reasons)]);
    let check = |name: &str, status: u16, detail: Option<&str>, hint: Option<&str>| {
        let entry = scanned.entry(name);
        assert_eq!(
            (entry.status, entry.detail.as_deref(), entry.detail_hint.as_deref()),
            (status, detail, hint),
            "{name}"
        );
    };
    // `**kwargs` passes nothing by name: the chain continues to the class attributes the parent passes.
    check("NotAuthenticated", 401, Some("User not authenticated"), None);
    check("ListingSubmitValidationFailed", 400, None, Some("Listing is missing required fields for submission"));
    check("WhitelistEntryInvalid", 400, None, Some("Whitelist entry is invalid"));
    check("BadRequestWithReason", 400, None, Some("Bad request"));
}

/// Spec 4.4: `base-classes` is configurable, and a scanned class can be a base class itself.
#[test]
fn configured_base_classes() {
    let source = r#"
class ApiError(Exception):
    def __init__(self, status_code, detail=None):
        self.status_code = status_code

class Missing(ApiError):
    status_code = 404
    detail = "Missing"

def f():
    raise Missing()

def g():
    raise ApiError(400, "Inline on a scanned base")
"#;
    let scanned = scan_files(
        &[("app/errors.py", source)],
        PartialConfig { base_classes: Some(vec!["app.errors.ApiError".into()]), ..PartialConfig::default() },
    );
    scanned.expect("app.errors:f", &["Missing"]);
    scanned.expect("app.errors:g", &["400:Inline on a scanned base"]);
}
