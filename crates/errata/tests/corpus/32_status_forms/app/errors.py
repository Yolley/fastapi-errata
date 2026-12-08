import http
from http import HTTPStatus

import starlette.status
from fastapi import HTTPException, status
from legacy_codes import HTTP_425
from starlette.status import HTTP_400_BAD_REQUEST

from app import codes
from app.codes import TEAPOT, UNAVAILABLE, Codes

PAYMENT_REQUIRED = 402


class Base(HTTPException):
    STATUS_CODE = 500
    DETAIL = "Base detail"

    def __init__(self) -> None:
        super().__init__(status_code=self.STATUS_CODE, detail=self.DETAIL)


class IntLiteral(Base):
    STATUS_CODE = 404


class FastapiStatus(Base):
    STATUS_CODE = status.HTTP_409_CONFLICT


class StarletteDotted(Base):
    STATUS_CODE = starlette.status.HTTP_401_UNAUTHORIZED


class BareImported(Base):
    STATUS_CODE = HTTP_400_BAD_REQUEST


class DigitsOnly(Base):
    STATUS_CODE = HTTP_425


class HttpStatusEnum(Base):
    STATUS_CODE = HTTPStatus.FORBIDDEN


class HttpStatusDotted(Base):
    STATUS_CODE = http.HTTPStatus.TOO_MANY_REQUESTS


class HttpStatusTeapot(Base):
    STATUS_CODE = HTTPStatus.IM_A_TEAPOT


class ModuleConstant(Base):
    STATUS_CODE = TEAPOT


class ModuleConstantOfStatus(Base):
    STATUS_CODE = UNAVAILABLE


class LocalConstant(Base):
    STATUS_CODE = PAYMENT_REQUIRED


class ClassConstant(Base):
    STATUS_CODE = Codes.GONE


class ClassConstantOfHttpStatus(Base):
    STATUS_CODE = Codes.LOCKED


class ModuleAttrConstant(Base):
    STATUS_CODE = codes.TEAPOT


class InheritedStatus(FastapiStatus):
    DETAIL = "Inherited status"
