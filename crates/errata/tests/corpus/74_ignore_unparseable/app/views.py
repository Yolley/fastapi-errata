from fastapi import HTTPException

from app.errors import Conflict, Gone, NotFound


def not_found() -> None:
    raise NotFound()


def conflict() -> None:
    raise Conflict()


def gone() -> None:
    raise Gone()


def inline() -> None:
    raise HTTPException(status_code=400, detail="Inline")
