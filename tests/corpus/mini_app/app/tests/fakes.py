from app.lib.errors import NotFound


def fake_listing_lookup(listing_id: int) -> None:
    raise NotFound()
