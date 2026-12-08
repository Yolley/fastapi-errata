import logging

from app import errors
from app.errors import AppError, BadRequest, Conflict, Gone, NotFound

logger = logging.getLogger(__name__)
OVERRIDE_ERROR: type[AppError] | None = None


def bare_class() -> None:
    raise NotFound


def called() -> None:
    raise NotFound()


def with_arguments() -> None:
    raise NotFound("A custom message does not change the error")


def chained(raw: str) -> int:
    try:
        return int(raw)
    except ValueError as exc:
        raise Conflict() from exc


def from_none() -> None:
    raise Gone from None


def parenthesised() -> None:
    raise (NotFound)


def via_module_alias() -> None:
    raise errors.BadRequest


def conditional_called(flag: bool) -> None:
    raise (NotFound if flag else Conflict)()


def conditional_instances(flag: bool) -> None:
    raise NotFound() if flag else Conflict()


def nested_conditional(a: bool, b: bool) -> None:
    raise NotFound() if a else (Conflict() if b else Gone())


def or_expression() -> None:
    raise (OVERRIDE_ERROR or BadRequest)()


def builtin_error() -> None:
    raise ValueError("not an HTTP error")


def unresolved_name() -> None:
    raise SomethingUndefined()


def builtin_class() -> None:
    raise KeyError
