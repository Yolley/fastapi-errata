from app.errors import AppError


class Gone(AppError):
    STATUS_CODE = 410
    DETAIL = "Other gone"


class Legacy(AppError):
    STATUS_CODE = 400
    DETAIL = "Other legacy"


class Deprecated(AppError):
    STATUS_CODE = 422
    DETAIL = "Other deprecated"


class Locked(AppError):
    STATUS_CODE = 423
    DETAIL = "Other locked"


class StillLocked(Locked):
    DETAIL = "Still locked"
