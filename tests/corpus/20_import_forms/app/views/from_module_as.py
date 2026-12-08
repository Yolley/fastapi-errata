from app.errors import NotFound as Missing
from app.services import listing as listing_service


def raise_missing() -> None:
    raise Missing()


def call_listing() -> dict[str, int]:
    return listing_service.get_listing(3)
