from fastapi import HTTPException


class ApiError(HTTPException):
    http_status = 500
    message = "Unexpected error"

    def __init__(self) -> None:
        super().__init__(status_code=self.http_status, detail=self.message)


class InvalidCursor(ApiError):
    http_status = 400
    message = "Invalid cursor"
    error_code = "INVALID_CURSOR"


class LegacyStatus(ApiError):
    STATUS_CODE = 418


class LegacyCode(ApiError):
    http_status = 409
    CODE = "IGNORED"


class SecondDetailAttr(HTTPException):
    http_status = 422
    DETAIL = "From the second detail attribute"


class OtherRoot(HTTPException):
    STATUS_CODE = 400
    DETAIL = "Other root"

    def __init__(self) -> None:
        super().__init__(status_code=self.STATUS_CODE, detail=self.DETAIL)


class OtherRootNoInit(HTTPException):
    STATUS_CODE = 400
    DETAIL = "Other root without an initializer"


class ReasonAppended(HTTPException):
    http_status = 402
    message = "Payment failed"
    detail = "Not a configured detail attribute"

    def __init__(self, reason: str) -> None:
        super().__init__(status_code=self.http_status, detail=f"{self.message}: {reason}")


class HintOnlyFromUnconfigured(HTTPException):
    http_status = 402
    detail = "Not a configured detail attribute"

    def __init__(self, reason: str) -> None:
        super().__init__(status_code=self.http_status, detail=reason)
