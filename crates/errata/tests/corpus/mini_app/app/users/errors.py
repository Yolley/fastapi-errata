from app.lib.constants import ErrorCode
from app.lib.errors import NotFound


class UserNotFound(NotFound):
    DETAIL = ErrorCode.USER_NOT_FOUND
