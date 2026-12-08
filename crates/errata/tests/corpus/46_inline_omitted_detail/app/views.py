import fastapi
from fastapi import HTTPException, status
from litestar.exceptions import HTTPException as LitestarHTTPException
from starlette.exceptions import HTTPException as StarletteHTTPException

from app.errors import BareClass
from app.lib.errors import ServiceError


def keyword_status_only() -> None:
    raise HTTPException(status_code=404)


def positional_status_only() -> None:
    raise HTTPException(503)


def dotted_base_status_constant() -> None:
    raise fastapi.exceptions.HTTPException(status.HTTP_403_FORBIDDEN)


def starlette_status_only() -> None:
    raise StarletteHTTPException(409)


def headers_only() -> None:
    raise HTTPException(status_code=401, headers={"WWW-Authenticate": "Bearer"})


def omitted_and_written_phrase_merge(flag: bool) -> None:
    if flag:
        raise HTTPException(404)
    raise HTTPException(404, "Not Found")


def explicit_detail() -> None:
    raise HTTPException(404, "Item missing")


def explicit_none_detail() -> None:
    raise HTTPException(status_code=404, detail=None)


def dynamic_detail(name: str) -> None:
    raise HTTPException(status_code=404, detail=f"{name} missing")


def nonstandard_status() -> None:
    raise HTTPException(status_code=499)


def custom_scanned_base() -> None:
    raise ServiceError(503)


def custom_external_base() -> None:
    raise LitestarHTTPException(status_code=404)


def class_without_detail() -> None:
    raise BareClass()
