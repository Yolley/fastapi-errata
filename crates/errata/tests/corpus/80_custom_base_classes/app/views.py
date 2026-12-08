from fastapi import HTTPException
from litestar.exceptions import HTTPException as LitestarHTTPException

from app.errors import FastapiStyle, LitestarStyle
from app.lib.exceptions import QuotaExceeded, ServiceError


def quota() -> None:
    raise QuotaExceeded()


def base_inline() -> None:
    raise ServiceError(503, "Down for maintenance")


def fastapi_style() -> None:
    raise FastapiStyle()


def fastapi_inline() -> None:
    raise HTTPException(status_code=404, detail="FastAPI inline")


def litestar() -> None:
    raise LitestarStyle()


def catches_base() -> None:
    try:
        quota()
    except ServiceError:
        pass


def base_inline_no_detail() -> None:
    raise ServiceError(503)


def litestar_inline_no_detail() -> None:
    raise LitestarHTTPException(status_code=409)
