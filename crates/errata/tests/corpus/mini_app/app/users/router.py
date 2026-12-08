from typing import Annotated

from fastapi import APIRouter, Depends
from sqlalchemy.ext.asyncio import AsyncSession

from app.auth.dependencies import provide_admin, provide_user_active
from app.lib.db import provide_session
from app.users import service as users_service
from app.users.models import User

router = APIRouter(prefix="/users", tags=["users"])


@router.get("/me")
async def read_me(user: Annotated[User, Depends(provide_user_active)]) -> dict[str, object]:
    return {"id": user.id, "email": user.email}


@router.get("/{user_id}", dependencies=[Depends(provide_admin)])
async def read_user(user_id: int, session: Annotated[AsyncSession, Depends(provide_session)]) -> dict[str, object]:
    user = await users_service.get_user(session, user_id)
    return {"id": user.id, "email": user.email}
