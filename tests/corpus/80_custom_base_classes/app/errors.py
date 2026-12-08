from fastapi import HTTPException
from litestar.exceptions import HTTPException as LitestarHTTPException


class FastapiStyle(HTTPException):
    STATUS_CODE = 404
    DETAIL = "FastAPI style"


class LitestarStyle(LitestarHTTPException):
    STATUS_CODE = 403
    DETAIL = "Litestar style"
