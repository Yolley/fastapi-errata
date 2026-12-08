"""A router the app includes with `include_in_schema=False`: none of it may be documented."""

from fastapi import APIRouter

from sample_app.errors import InternalOnly

router = APIRouter()


@router.get("/stats")
async def hidden_stats() -> dict[str, int]:
    raise InternalOnly()
