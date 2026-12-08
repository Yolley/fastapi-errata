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


class RateLimited(AppError):
    STATUS_CODE = 429
    DETAIL = "Rate limited"


class Throttled(AppError):
    STATUS_CODE = 429
    DETAIL = "Throttled"
    CODE = "RATE_LIMITED"


class ListingNotOwned(AppError):
    STATUS_CODE = 403
    DETAIL = "Listing belongs to someone else"
    CODE = "LISTING_FORBIDDEN"


class ListingNotFound(NotFound):
    DETAIL = "Listing not found"
