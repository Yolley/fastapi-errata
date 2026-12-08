import asyncio
from typing import Annotated

from fastapi import APIRouter, BackgroundTasks, Depends, File, UploadFile, status
from sqlalchemy.ext.asyncio import AsyncSession

from app.auth.dependencies import provide_user_active, provide_user_kyc
from app.lib.db import provide_session
from app.lib.rate_limit import limit_listing_writes
from app.listings import service as listing_service
from app.listings.schemas import ListingIn, ListingOut, ListingUpdate
from app.users.models import User

router = APIRouter(prefix="/listings", tags=["listings"])

SessionDep = Annotated[AsyncSession, Depends(provide_session)]


@router.get("/{listing_id}", response_model=ListingOut)
async def get_listing(listing_id: int, session: SessionDep) -> ListingOut:
    listing = await listing_service.get_listing(session, listing_id)
    return ListingOut.model_validate(listing)


@router.post("", status_code=status.HTTP_201_CREATED, dependencies=[Depends(limit_listing_writes)])
async def create_listing(
    payload: ListingIn,
    session: SessionDep,
    user: Annotated[User, Depends(provide_user_kyc)],
) -> ListingOut:
    listing = await listing_service.create_listing(session, payload, user)
    return ListingOut.model_validate(listing)


@router.post("/import")
async def import_listings(
    payloads: list[ListingIn],
    session: SessionDep,
    user: Annotated[User, Depends(provide_user_kyc)],
) -> list[ListingOut]:
    created = []
    for payload in payloads:
        await limit_listing_writes.enforce(f"user:{user.id}")
        created.append(await listing_service.create_listing(session, payload, user))
    return [ListingOut.model_validate(item) for item in created]


@router.patch("/{listing_id}")
async def update_listing(
    listing_id: int,
    payload: ListingUpdate,
    session: SessionDep,
    user: Annotated[User, Depends(provide_user_active)],
) -> ListingOut:
    listing = await listing_service.update_listing(session, listing_id, payload, user)
    return ListingOut.model_validate(listing)


@router.delete("/{listing_id}", status_code=status.HTTP_204_NO_CONTENT)
async def archive_listing(
    listing_id: int,
    session: SessionDep,
    user: Annotated[User, Depends(provide_user_active)],
    background_tasks: BackgroundTasks,
) -> None:
    listing = await listing_service.get_listing(session, listing_id)
    listing.archived = True
    await session.commit()
    background_tasks.add_task(listing_service.reindex_search, listing_id)


@router.post("/{listing_id}/thumbnail")
async def upload_thumbnail(
    listing_id: int,
    file: Annotated[UploadFile, File()],
    session: SessionDep,
) -> dict[str, int]:
    await listing_service.get_listing(session, listing_id)
    data = await file.read()
    thumbnail = await asyncio.to_thread(listing_service.render_thumbnail, data)
    return {"size": len(thumbnail)}
