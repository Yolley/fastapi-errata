"""Dependencies: one `provide_*` per subject, a class-based auth callable, a partial and a class dependency."""

import functools

from fastapi import Depends, Header, HTTPException, Request

from sample_app.errors import InvalidToken, NotAuthenticated, RateLimited
from sample_app.services.listings import get_listing, listing_service


class AuthDependency:
    def __call__(self, authorization: str | None = Header(default=None)) -> str:
        if authorization is None:
            raise NotAuthenticated()
        if not authorization.startswith("Bearer "):
            raise InvalidToken()
        return authorization.removeprefix("Bearer ")


class AdminAuthDependency(AuthDependency):
    """Inherits `__call__`: the scanner lists it under this class as well."""


user_auth = AuthDependency()
admin_auth = AdminAuthDependency()


def provide_listing(listing_id: int, user: str = Depends(user_auth)) -> dict[str, object]:
    return get_listing(listing_id)


def provide_owned_listing(
    listing: dict[str, object] = Depends(provide_listing), user: str = Depends(user_auth)
) -> dict[str, object]:
    listing_service.require_owner(listing, user)
    return listing


def rate_limit(bucket: str, request: Request) -> None:
    if request.headers.get("x-flood") == bucket:
        raise RateLimited()


listings_rate_limit = functools.partial(rate_limit, "listings")


class Pagination:
    def __init__(self, limit: int = 10) -> None:
        if limit > 100:
            raise HTTPException(status_code=400, detail="Limit too large")
        self.limit = limit
