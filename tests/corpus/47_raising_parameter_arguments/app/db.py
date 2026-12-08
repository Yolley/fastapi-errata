from typing import Any, NoReturn

from fastapi import HTTPException

from app.errors import AppError, NotFound


def fail_with(error: Exception) -> NoReturn:
    raise error


def get_one(query: str, not_found_error: type[AppError] = NotFound) -> dict[str, Any]:
    raise not_found_error()


def get_or_inline(query: str, error: Exception = HTTPException(status_code=404, detail="Default inline")) -> None:
    raise error


def raise_line_ignored(error: type[AppError] = NotFound) -> None:
    raise error()  # errata: ignore


def raise_line_partial(error: type[AppError] = NotFound) -> None:
    raise error()  # errata: ignore[Conflict]


def def_line_ignored(error: type[AppError] = NotFound) -> None:  # errata: ignore
    raise error()


def def_line_partial(error: type[AppError] = NotFound) -> None:  # errata: ignore[Conflict]
    raise error()
