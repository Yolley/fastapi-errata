from fastapi import HTTPException

from app.errors import AppError, BadRequest, Conflict, Gone, NotFound


def assigned_conditional(flag: bool) -> None:
    error = NotFound() if flag else Conflict()
    raise error


def reassigned(flag: bool) -> None:
    exc_type: type[AppError] = NotFound
    if flag:
        exc_type = Gone
    raise exc_type()


def inline_variable() -> None:
    error = HTTPException(status_code=418, detail="teapot")
    raise error


def annotated_variable() -> None:
    error: AppError = BadRequest()
    raise error


def non_http_variable() -> None:
    error = ValueError("not HTTP")
    raise error


def created_not_raised() -> AppError:
    error = NotFound()
    return error
