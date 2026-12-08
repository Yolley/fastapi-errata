from app.lib.constants import ErrorCode
from app.lib.errors import Conflict, NotFound, PermissionDenied


class ListingNotFound(NotFound):
    DETAIL = ErrorCode.LISTING_NOT_FOUND


class ListingAlreadyExists(Conflict):
    DETAIL = (
        "A listing with this slug already exists. "
        "Choose another slug or update the existing listing."
    )


class ListingNotOwned(PermissionDenied):
    DETAIL = "Listing belongs to another user"
    CODE = "LISTING_FORBIDDEN"
