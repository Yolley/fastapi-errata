from sqlalchemy import select
from sqlalchemy.ext.asyncio import AsyncSession

from app.lib.db import get_one_item
from app.users.errors import UserNotFound
from app.users.models import UserRecord


async def get_user(session: AsyncSession, user_id: int) -> UserRecord:
    return await get_one_item(select(UserRecord).where(UserRecord.id == user_id), session, False, UserNotFound)
