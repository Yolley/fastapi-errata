from app.lib import errors as lib_errors
from app.lib.errors import NotFound as BaseNotFound


class ListingNotFound(BaseNotFound):
    DETAIL = "Listing not found"


class ArchivedListingNotFound(ListingNotFound):
    DETAIL = "Archived listing not found"


class ListingConflict(lib_errors.DetailedHTTPException):
    STATUS_CODE = 409
    DETAIL = "Listing conflict"


class ListingCacheError(Exception):
    STATUS_CODE = 503
    DETAIL = "Cache unavailable"


class Errors:
    class Expired(lib_errors.DetailedHTTPException):
        STATUS_CODE = 410
        DETAIL = "Listing expired"
