import os
from http import HTTPStatus

from app_settings import ERROR_STATUS
from fastapi import HTTPException
from starlette import status


def pick_status() -> int:
    return int(os.environ.get("ERROR_STATUS", "400"))


class Base(HTTPException):
    STATUS_CODE = 500
    DETAIL = "Base detail"

    def __init__(self) -> None:
        super().__init__(status_code=self.STATUS_CODE, detail=self.DETAIL)


class FromCall(Base):
    STATUS_CODE = pick_status()


class FromExternalSetting(Base):
    STATUS_CODE = ERROR_STATUS


class FromEnumValue(Base):
    STATUS_CODE = HTTPStatus.NOT_FOUND.value


class NonStandardName(Base):
    STATUS_CODE = HTTPStatus.NOT_A_STATUS


class WebSocketCode(Base):
    STATUS_CODE = status.WS_1008_POLICY_VIOLATION


class InheritsUnresolved(FromCall):
    DETAIL = "Child of unresolved"


class FixesUnresolved(FromCall):
    STATUS_CODE = 400
    DETAIL = "Fixed"


class NoStatusAnywhere(HTTPException):
    DETAIL = "No status"


class BoundButUnresolved(HTTPException):
    STATUS_CODE = pick_status()

    def __init__(self) -> None:
        super().__init__(status_code=404, detail="From init")


class InitPassesOnlyDetail(HTTPException):
    STATUS_CODE = pick_status()

    def __init__(self) -> None:
        super().__init__(detail="Only the detail")
