from app.db import Repo, fail_with, get_one, maybe_raise, require
from app.errors import AppError, Conflict, Gone, NotFound
from app.errors import BadRequest as Missing


def default_used() -> None:
    get_one("q")


def positional() -> None:
    get_one("q", False, Conflict)


def keyword() -> None:
    get_one("q", not_found_error=Gone)


def keyword_alias() -> None:
    get_one("q", not_found_error=Missing)


def allow_none_positional() -> None:
    get_one("q", True)


def not_an_error_class() -> None:
    get_one("q", not_found_error=ValueError)


def instance_argument() -> None:
    fail_with(NotFound())


def keyword_only_default() -> None:
    require(None)


def keyword_only_given() -> None:
    require(None, error=Conflict)


def none_default() -> None:
    maybe_raise()


def none_default_given() -> None:
    maybe_raise(NotFound)


def forwarded(error: type[AppError] = Conflict) -> None:
    get_one("q", not_found_error=error)


def calls_forwarded() -> None:
    forwarded(Gone)


def method_positional(repo: Repo) -> None:
    repo.fetch(1, Conflict)


def method_default(repo: Repo) -> None:
    repo.fetch(1)


def guarded_call() -> None:
    try:
        get_one("q")
    except NotFound:
        return
