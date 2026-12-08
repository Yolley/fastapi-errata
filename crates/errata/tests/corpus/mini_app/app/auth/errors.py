from app.lib.constants import ErrorCode
from app.lib.errors import NotAuthenticated, PermissionDenied, ServiceUnavailable


class AuthRequired(NotAuthenticated):
    DETAIL = "Authentication required"


class InvalidSession(NotAuthenticated):
    DETAIL = ErrorCode.INVALID_SESSION


class UserBanned(PermissionDenied):
    DETAIL = "User is banned"


class KYCNotApproved(PermissionDenied):
    DETAIL = (
        "Identity verification is required for this action. "
        "Complete KYC in the account settings."
    )


class SessionStoreUnavailable(ServiceUnavailable):
    DETAIL = "Session store unavailable"
