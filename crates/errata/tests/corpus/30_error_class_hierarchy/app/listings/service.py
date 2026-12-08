from app.lib.errors import DetailedHTTPException
from app.listings.errors import (
    ArchivedListingNotFound,
    Errors,
    ListingCacheError,
    ListingConflict,
    ListingNotFound,
)


def get_listing() -> None:
    raise ListingNotFound()


def get_archived() -> None:
    raise ArchivedListingNotFound()


def create_listing() -> None:
    raise ListingConflict()


def read_cache() -> None:
    raise ListingCacheError()


def renew() -> None:
    raise Errors.Expired()


def fail_generic() -> None:
    raise DetailedHTTPException()
