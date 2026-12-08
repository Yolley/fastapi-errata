import functools
from collections.abc import Awaitable, Callable
from typing import Any

from fastapi import APIRouter, Depends

from sample_app import schemas
from sample_app.dependencies import Pagination, listings_rate_limit, provide_listing, provide_owned_listing
from sample_app.errors import InternalOnly
from sample_app.services.listings import ListingService, listing_service, lock_listing

router = APIRouter(prefix="/listings", tags=["listings"], dependencies=[Depends(listings_rate_limit)])


def audited(func: Callable[..., Awaitable[Any]]) -> Callable[..., Awaitable[Any]]:
    @functools.wraps(func)
    async def wrapper(*args: Any, **kwargs: Any) -> Any:
        return await func(*args, **kwargs)

    return wrapper


@router.get("")
async def list_listings(
    pagination: Pagination = Depends(),
    sort: str = Depends(ListingService.parse_sort),
    _quota: None = Depends(listing_service.check_quota),
) -> list[int]:
    return [pagination.limit]


@router.get("/internal/stats", include_in_schema=False)
async def internal_stats() -> dict[str, int]:
    raise InternalOnly()


@router.get("/{listing_id}")
async def read_listing(listing: dict[str, object] = Depends(provide_listing)) -> dict[str, object]:
    return listing


@router.post(
    "/{listing_id}/lock",
    responses={
        403: {"model": schemas.PermissionDenied},
        409: {"description": "Someone else is editing this listing"},
    },
)
@audited
async def lock_listing_endpoint(listing: dict[str, object] = Depends(provide_owned_listing)) -> dict[str, object]:
    return lock_listing(listing)
