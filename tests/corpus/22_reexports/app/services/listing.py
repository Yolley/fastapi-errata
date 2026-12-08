from app.errors import ListingMissing


def get_listing(listing_id: int) -> dict[str, int]:
    if listing_id < 0:
        raise ListingMissing()
    return {"id": listing_id}
