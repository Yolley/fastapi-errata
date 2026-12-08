from collections.abc import AsyncIterator, Iterator
from contextlib import asynccontextmanager, contextmanager

from app.errors import BadRequest, Locked, PaymentRequired, Teapot, Unavailable


class Validator:
    def __call__(self, payload: dict[str, str]) -> None:
        raise BadRequest()


class StrictValidator(Validator):
    def __call__(self, payload: dict[str, str]) -> None:
        raise PaymentRequired()


class Guard:
    def __enter__(self) -> "Guard":
        raise Locked()

    def __exit__(self, *exc_info: object) -> None:
        raise Unavailable()


class AsyncGuard:
    async def __aenter__(self) -> "AsyncGuard":
        raise Teapot()

    async def __aexit__(self, *exc_info: object) -> None:
        return None


@contextmanager
def locked_section(ready: bool) -> Iterator[None]:
    if not ready:
        raise Locked()
    yield


@asynccontextmanager
async def async_section(ready: bool) -> AsyncIterator[None]:
    if not ready:
        raise Teapot()
    yield


validate = Validator()
