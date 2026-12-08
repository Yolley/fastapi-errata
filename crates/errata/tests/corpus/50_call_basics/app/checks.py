from collections.abc import Callable
from typing import TypeVar

from app.errors import BadRequest, Conflict, Gone, NotFound

F = TypeVar("F", bound=Callable[..., object])


def check_name(name: str) -> None:
    if not name:
        raise BadRequest()


def check_exists(item_id: int) -> int:
    if item_id < 0:
        raise NotFound()
    return item_id


async def check_remote(item_id: int) -> None:
    if item_id == 0:
        raise Gone()


def make_guard() -> str:
    raise Conflict()


def default_limit() -> int:
    raise Conflict()


def decorate(token: str) -> Callable[[F], F]:
    def wrap(fn: F) -> F:
        return fn

    return wrap
