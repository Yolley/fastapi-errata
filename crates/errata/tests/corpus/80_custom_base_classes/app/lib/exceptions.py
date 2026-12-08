class ServiceError(Exception):
    STATUS_CODE = 500
    DETAIL = "Service error"

    def __init__(self, status_code: int | None = None, detail: str | None = None) -> None:
        super().__init__(detail or self.DETAIL)
        self.status_code = status_code or self.STATUS_CODE


class QuotaExceeded(ServiceError):
    STATUS_CODE = 429
    DETAIL = "Quota exceeded"
