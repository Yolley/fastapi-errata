from fastapi import HTTPException

from app.errors import Conflict, ListingNotFound, NotFound


def fails_all(kind: int) -> None:
    if kind == 0:
        raise NotFound()
    if kind == 1:
        raise ListingNotFound()
    if kind == 2:
        raise Conflict()
    raise HTTPException(status_code=404, detail="inline")
