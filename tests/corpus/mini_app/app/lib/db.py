from collections.abc import AsyncIterator
from typing import TypeVar

from sqlalchemy import Select
from sqlalchemy.ext.asyncio import AsyncSession, async_sessionmaker, create_async_engine
from sqlalchemy.orm import DeclarativeBase

from app.config import settings
from app.lib.errors import DetailedHTTPException, NotFound

T = TypeVar("T")

engine = create_async_engine(settings.database_url)
session_factory = async_sessionmaker(engine, expire_on_commit=False)


class Base(DeclarativeBase):
    pass


async def provide_session() -> AsyncIterator[AsyncSession]:
    async with session_factory() as session:
        yield session


async def get_one_item(
    query: Select[tuple[T]],
    session: AsyncSession,
    allow_none: bool = False,
    not_found_error: type[DetailedHTTPException] = NotFound,
) -> T | None:
    result = await session.execute(query)
    item = result.scalar_one_or_none()
    if item is None and not allow_none:
        raise not_found_error()
    return item
