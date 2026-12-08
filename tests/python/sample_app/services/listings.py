"""Listing services: where most errors are raised."""

from fastapi import HTTPException, status

from sample_app.errors import ListingLocked, ListingNotFound, PermissionDenied

LISTINGS = {1: {"id": 1, "owner": "alice", "locked": False}}


def get_listing(listing_id: int) -> dict[str, object]:
    if listing_id < 0:
        raise HTTPException(status_code=status.HTTP_400_BAD_REQUEST, detail="Invalid listing id")
    listing = LISTINGS.get(listing_id)
    if listing is None:
        raise ListingNotFound()
    return listing


def lock_listing(listing: dict[str, object]) -> dict[str, object]:
    if listing["locked"]:
        raise ListingLocked()
    return {**listing, "locked": True}


class ListingService:
    def require_owner(self, listing: dict[str, object], user: str) -> None:
        if listing["owner"] != user:
            raise PermissionDenied()

    def check_quota(self, user: str = "anonymous") -> None:
        if user == "greedy":
            raise HTTPException(status_code=429, detail="Quota exceeded")

    @classmethod
    def parse_sort(cls, sort: str = "id") -> str:
        if sort not in ("id", "owner"):
            raise HTTPException(status_code=400, detail="Invalid sort key")
        return sort


listing_service = ListingService()
