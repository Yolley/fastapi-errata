from fastapi import HTTPException, status


class AppError(HTTPException):
    STATUS_CODE = status.HTTP_500_INTERNAL_SERVER_ERROR
    DETAIL = "Internal error"

    def __init__(self) -> None:
        super().__init__(status_code=self.STATUS_CODE, detail=self.DETAIL)


class NotFound(AppError):
    STATUS_CODE = status.HTTP_404_NOT_FOUND
    DETAIL = "Not found"
