from typing import Any, NoReturn

from app.errors import AppError, Gone, NotFound


def _fetch(query: str) -> dict[str, Any] | None:
    return None


def get_one(
    query: str,
    allow_none: bool = False,
    not_found_error: type[AppError] = NotFound,
) -> dict[str, Any] | None:
    row = _fetch(query)
    if row is None and not allow_none:
        raise not_found_error()
    return row


def fail_with(error: AppError) -> NoReturn:
    raise error


def require(value: object, *, error: type[AppError] = Gone) -> None:
    if not value:
        raise error


def maybe_raise(error: type[AppError] | None = None) -> None:
    if error is not None:
        raise error()


class Repo:
    def fetch(self, key: int, error: type[AppError] = NotFound) -> dict[str, Any]:
        row = _fetch(str(key))
        if row is None:
            raise error()
        return row
