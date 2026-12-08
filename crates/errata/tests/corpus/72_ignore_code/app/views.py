from fastapi import HTTPException

from app.errors import ListingNotFound, ListingNotOwned, RateLimited, Throttled


def rate_limited() -> None:
    raise RateLimited()


def throttled() -> None:
    raise Throttled()


def not_owned() -> None:
    raise ListingNotOwned()


def not_found() -> None:
    raise ListingNotFound()


def inline() -> None:
    raise HTTPException(status_code=429, detail="Inline rate limit")
