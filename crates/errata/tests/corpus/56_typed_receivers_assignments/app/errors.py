from fastapi import HTTPException, status


class AppError(HTTPException):
    STATUS_CODE = status.HTTP_500_INTERNAL_SERVER_ERROR
    DETAIL = "Internal error"

    def __init__(self, detail: str | None = None) -> None:
        super().__init__(status_code=self.STATUS_CODE, detail=detail or self.DETAIL)


class BadRequest(AppError):
    STATUS_CODE = status.HTTP_400_BAD_REQUEST
    DETAIL = "Bad request"


class NotFound(AppError):
    STATUS_CODE = status.HTTP_404_NOT_FOUND
    DETAIL = "Not found"


class Conflict(AppError):
    STATUS_CODE = status.HTTP_409_CONFLICT
    DETAIL = "Conflict"


class Gone(AppError):
    STATUS_CODE = status.HTTP_410_GONE
    DETAIL = "Gone"


class PaymentRequired(AppError):
    STATUS_CODE = status.HTTP_402_PAYMENT_REQUIRED
    DETAIL = "Payment required"


class Teapot(AppError):
    STATUS_CODE = status.HTTP_418_IM_A_TEAPOT
    DETAIL = "Teapot"


class Locked(AppError):
    STATUS_CODE = status.HTTP_423_LOCKED
    DETAIL = "Locked"


class Unavailable(AppError):
    STATUS_CODE = status.HTTP_503_SERVICE_UNAVAILABLE
    DETAIL = "Unavailable"
