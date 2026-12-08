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


class GoneForever(Gone):
    DETAIL = "Gone forever"


class Legacy(AppError):
    STATUS_CODE = 400
    DETAIL = "Legacy"


class Deprecated(AppError):
    STATUS_CODE = 422
    DETAIL = "Deprecated"


class BadGateway(AppError):
    STATUS_CODE = 502
    DETAIL = "Bad gateway"


class UpstreamTimeout(BadGateway):
    STATUS_CODE = 504
    DETAIL = "Upstream timeout"


class Locked(AppError):
    STATUS_CODE = 423
    DETAIL = "Locked"
