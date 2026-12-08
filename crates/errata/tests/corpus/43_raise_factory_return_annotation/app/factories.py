from typing import Optional

from fastapi import HTTPException

from app.errors import BadRequest, Conflict, Gone, NotFound


def make_not_found() -> NotFound:
    return NotFound()


def make_either(flag: bool) -> NotFound | Conflict:
    return NotFound() if flag else Conflict()


def make_optional(flag: bool) -> Optional[Gone]:
    return Gone() if flag else None


def make_string() -> "BadRequest":
    return BadRequest()


def make_generic() -> HTTPException:
    return HTTPException(status_code=400, detail="generic")


def make_unannotated():
    return NotFound()


def factory_that_raises() -> NotFound:
    raise Gone()


class Errors:
    @staticmethod
    def conflict() -> Conflict:
        return Conflict()
