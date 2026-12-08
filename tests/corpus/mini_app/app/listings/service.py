import logging

from fastapi import HTTPException, status
from search_client import search
from sqlalchemy import select
from sqlalchemy.ext.asyncio import AsyncSession

from app.lib.db import get_one_item
from app.lib.errors import BadRequest, ServiceUnavailable
from app.listings.errors import ListingAlreadyExists, ListingNotFound, ListingNotOwned
from app.listings.models import Listing
from app.listings.schemas import ListingIn, ListingUpdate
from app.users.models import User

logger = logging.getLogger(__name__)
PNG_MAGIC = bytes([0x89, 0x50, 0x4E, 0x47])


async def get_listing(session: AsyncSession, listing_id: int) -> Listing:
    query = select(Listing).where(Listing.id == listing_id, Listing.archived.is_(False))
    listing = await get_one_item(query, session, not_found_error=ListingNotFound)
    return listing


async def find_by_slug(session: AsyncSession, slug: str) -> Listing | None:
    return await get_one_item(select(Listing).where(Listing.slug == slug), session, allow_none=True)


async def create_listing(session: AsyncSession, payload: ListingIn, owner: User) -> Listing:
    if await find_by_slug(session, payload.slug) is not None:
        raise ListingAlreadyExists()
    listing = Listing(slug=payload.slug, price=payload.price, owner_id=owner.id)
    session.add(listing)
    await session.commit()
    return listing


async def update_listing(session: AsyncSession, listing_id: int, payload: ListingUpdate, user: User) -> Listing:
    listing = await get_listing(session, listing_id)
    if listing.owner_id != user.id:
        raise ListingNotOwned()
    if payload.price is not None:
        if payload.price <= 0:
            raise HTTPException(
                status_code=status.HTTP_422_UNPROCESSABLE_ENTITY,
                detail="Price must be positive",
            )
        listing.price = payload.price
    await session.commit()
    return listing


def reindex_search(listing_id: int) -> None:
    try:
        search.index("listings", listing_id)
    except ConnectionError as e:
        logger.warning("Search indexing failed for listing %s", listing_id)
        raise ServiceUnavailable() from e


def render_thumbnail(image: bytes) -> bytes:
    if image[:4] != PNG_MAGIC:
        raise BadRequest()
    return image[:1024]
