from fastapi import HTTPException


class ErrorCode:
    QUOTA = "QUOTA_EXCEEDED"


class Base(HTTPException):
    STATUS_CODE = 400
    DETAIL = "Base detail"

    def __init__(self) -> None:
        super().__init__(status_code=self.STATUS_CODE, detail=self.DETAIL)


class NoCode(Base):
    DETAIL = "No code"


class ExplicitCode(Base):
    CODE = "EXPLICIT_CODE"


class LowerCode(Base):
    code = "lower_code"


class BothCodes(Base):
    code = "second_choice"
    CODE = "FIRST_CHOICE"


class CodeFromConstant(Base):
    CODE = ErrorCode.QUOTA


class InheritsCode(ExplicitCode):
    DETAIL = "Inherits code"


class FStringCode(Base):
    CODE = f"E{400}"
