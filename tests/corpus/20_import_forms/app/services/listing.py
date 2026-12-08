from app.errors import NotFound


def get_listing(listing_id: int) -> dict[str, int]:
    if listing_id < 0:
        raise NotFound()
    return {"id": listing_id}
