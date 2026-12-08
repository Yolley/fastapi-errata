import starlette.exceptions as se
from fastapi import exceptions as fastapi_exceptions

from app.lib.http import HTTPException


class ViaReexport(HTTPException):
    STATUS_CODE = 404
    DETAIL = "Via re-export"

    def __init__(self) -> None:
        super().__init__(status_code=self.STATUS_CODE, detail=self.DETAIL)


class ViaStarletteAlias(se.HTTPException):
    STATUS_CODE = 401
    DETAIL = "Via starlette alias"

    def __init__(self) -> None:
        super().__init__(status_code=self.STATUS_CODE, detail=self.DETAIL)


class ViaModuleAttribute(fastapi_exceptions.HTTPException):
    STATUS_CODE = 403
    DETAIL = "Via module attribute"

    def __init__(self) -> None:
        super().__init__(status_code=self.STATUS_CODE, detail=self.DETAIL)


class NotHttp(ValueError):
    STATUS_CODE = 400
    DETAIL = "Not an HTTP error"
