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


class ListingNotFound(NotFound):
    DETAIL = "Listing not found"


class Locked(AppError):
    STATUS_CODE = status.HTTP_423_LOCKED
    DETAIL = "Locked"


class StillLocked(Locked):
    DETAIL = "Still locked"


class Stale(AppError):
    """Its explicit code equals another class's name."""

    STATUS_CODE = status.HTTP_409_CONFLICT
    DETAIL = "Stale"
    CODE = "Locked"


class Überfällig(AppError):
    STATUS_CODE = status.HTTP_410_GONE
    DETAIL = "Overdue"


class Errors:
    class Nested(AppError):
        STATUS_CODE = 418
        DETAIL = "Nested"
