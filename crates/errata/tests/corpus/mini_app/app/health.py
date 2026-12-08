from fastapi import APIRouter
from sqlalchemy import text

from app.lib.db import session_factory
from app.lib.errors import ServiceUnavailable

router = APIRouter()


@router.get("/health", include_in_schema=False)
async def health() -> dict[str, str]:
    try:
        async with session_factory() as session:
            await session.execute(text("SELECT 1"))
    except Exception as e:
        raise ServiceUnavailable() from e
    return {"status": "ok"}
