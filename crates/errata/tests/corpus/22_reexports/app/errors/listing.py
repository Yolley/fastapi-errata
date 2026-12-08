from .base import NotFound


class ListingNotFound(NotFound):
    DETAIL = "Listing not found"
