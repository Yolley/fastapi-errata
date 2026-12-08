from app import errors
from app.services import listing


def raise_bad() -> None:
    raise errors.BadRequest()


def call_listing() -> dict[str, int]:
    return listing.get_listing(2)
