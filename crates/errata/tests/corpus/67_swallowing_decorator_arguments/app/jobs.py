import logging

from fastapi import HTTPException
from observability.decorators import log_exceptions

from app.calls import fails_all
from app.errors import Conflict, NotFound

logger = logging.getLogger(__name__)


@log_exceptions
def bare() -> None:
    fails_all(0)


@log_exceptions()
def called_without_argument() -> None:
    fails_all(0)


@log_exceptions(logger=logger, level=logging.WARNING)
def other_keywords_only() -> None:
    fails_all(0)


@log_exceptions(exception=NotFound)
def keyword_error_class() -> None:
    fails_all(0)


@log_exceptions(NotFound)
def positional_error_class() -> None:
    fails_all(0)


@log_exceptions(NotFound, logger=logger)
def positional_with_other_keywords() -> None:
    fails_all(0)


@log_exceptions(exception=(NotFound, Conflict))
def keyword_tuple() -> None:
    fails_all(0)


@log_exceptions((ValueError, Conflict))
def positional_tuple_with_unrelated() -> None:
    fails_all(0)


@log_exceptions(exception=ValueError)
def unrelated_exception() -> None:
    fails_all(0)


@log_exceptions(exception=HTTPException)
def base_class() -> None:
    fails_all(0)


@log_exceptions(exception=Exception)
def explicit_exception() -> None:
    fails_all(0)


@log_exceptions(exception=Conflict)
def direct_raise(flag: bool) -> None:
    if flag:
        raise Conflict()
    raise NotFound()


def calls_bare() -> None:
    bare()


def calls_keyword_error_class() -> None:
    keyword_error_class()
