from contextlib import suppress

from fastapi import HTTPException

from app.db import (
    def_line_ignored,
    def_line_partial,
    fail_with,
    get_one,
    get_or_inline,
    raise_line_ignored,
    raise_line_partial,
)
from app.errors import AppError, Conflict, Gone, NotFound


def class_argument() -> None:
    fail_with(NotFound)


def instance_argument() -> None:
    fail_with(Conflict())


def instance_with_message() -> None:
    fail_with(Gone("A custom message"))


def inline_argument() -> None:
    fail_with(HTTPException(status_code=418, detail="Inline argument"))


def inline_argument_no_detail() -> None:
    fail_with(HTTPException(404))


def inline_argument_dynamic_status(code: int) -> None:
    fail_with(HTTPException(code, "Dynamic status"))


def non_error_instance() -> None:
    fail_with(ValueError("not an HTTP error"))


def local_variable_argument() -> None:
    error = NotFound()
    fail_with(error)


def inline_default() -> None:
    get_or_inline("q")


def inline_default_overridden() -> None:
    get_or_inline("q", Conflict())


def guarded_matching() -> None:
    try:
        fail_with(NotFound())
    except NotFound:
        return


def guarded_unrelated() -> None:
    try:
        fail_with(NotFound())
    except Conflict:
        return


def guarded_default() -> None:
    try:
        get_one("q")
    except AppError:
        pass


def guarded_by_suppress() -> None:
    with suppress(Conflict):
        get_one("q", Conflict)


def guarded_inline_by_base_class() -> None:
    try:
        fail_with(HTTPException(409, "Inline conflict"))
    except HTTPException:
        pass


def call_line_pragma() -> None:
    get_one("q")  # errata: ignore


def call_line_pragma_partial() -> None:
    get_one("q", Conflict)  # errata: ignore[NotFound]


def call_line_pragma_status() -> None:
    fail_with(HTTPException(404, "Inline"))  # errata: ignore[404]


def multiline_call_first_line() -> None:
    fail_with(  # errata: ignore
        Gone(),
    )


def multiline_call_argument_line() -> None:
    fail_with(
        Gone(),  # errata: ignore
    )


def raise_line_ignored_default() -> None:
    raise_line_ignored()


def raise_line_ignored_given() -> None:
    raise_line_ignored(Gone)


def raise_line_partial_matching() -> None:
    raise_line_partial(Conflict)


def raise_line_partial_other() -> None:
    raise_line_partial(Gone)


def raise_line_partial_default() -> None:
    raise_line_partial()


def def_line_ignored_given() -> None:
    def_line_ignored(Gone)


def def_line_partial_matching() -> None:
    def_line_partial(Conflict)


def def_line_partial_default() -> None:
    def_line_partial()
