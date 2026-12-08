from fastapi import HTTPException

from app.errors import Conflict, NotFound, ServiceUnavailable


def not_found() -> None:
    raise NotFound()


def inline_404() -> None:
    raise HTTPException(status_code=404, detail="Inline not found")


def conflict() -> None:
    raise Conflict()


def unavailable() -> None:
    raise ServiceUnavailable()


def bad_gateway() -> None:
    raise HTTPException(status_code=502, detail="Upstream failed")


def unauthorized() -> None:
    raise HTTPException(status_code=401, detail="Login required")


def mixed() -> None:
    not_found()
    conflict()
    unavailable()
    unauthorized()
