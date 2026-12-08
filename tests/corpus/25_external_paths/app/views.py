import fastapi
from starlette.exceptions import HTTPException as StarletteHTTPException

from app.errors import NotHttp, ViaModuleAttribute, ViaReexport, ViaStarletteAlias
from app.lib.http import http_status


def inline_dotted() -> None:
    raise fastapi.HTTPException(status_code=fastapi.status.HTTP_404_NOT_FOUND, detail="dotted")


def inline_starlette() -> None:
    raise StarletteHTTPException(status_code=http_status.HTTP_502_BAD_GATEWAY, detail="upstream")


def class_errors(kind: str) -> None:
    if kind == "a":
        raise ViaReexport()
    if kind == "b":
        raise ViaStarletteAlias()
    raise ViaModuleAttribute()


def not_http() -> None:
    raise NotHttp()
