from collections.abc import Callable
from typing import TypeVar

from app.errors import Conflict, Gone, NotFound, ServiceUnavailable

F = TypeVar("F", bound=Callable[..., object])


def decorator(fn: F) -> F:
    return fn


def fails_both(flag: bool) -> None:
    raise NotFound() if flag else Conflict()


def silenced():  # errata: ignore
    raise NotFound()


def caller_of_silenced() -> None:
    silenced()


def partially() -> None:  # errata: ignore[NotFound]
    fails_both(True)


def caller_of_partially() -> None:
    partially()


async def async_partially(flag: bool) -> None:  # errata: ignore[5xx]
    if flag:
        raise ServiceUnavailable()
    raise Conflict()


@decorator  # errata: ignore
def pragma_on_decorator_line() -> None:
    raise Gone()


@decorator
def pragma_on_decorated_def_line() -> None:  # errata: ignore
    raise Gone()


def multiline_signature(
    a: int,
    b: int,
) -> None:  # errata: ignore
    raise NotFound()


def multiline_signature_first_line(  # errata: ignore
    a: int,
) -> None:
    raise NotFound()


class Pipeline:
    def run(self) -> None:  # errata: ignore[Conflict]
        self.step()

    def step(self) -> None:
        raise Conflict()


class Strict(Pipeline):
    def step(self) -> None:
        raise Gone()


def outer() -> Callable[[], None]:
    def inner() -> None:  # errata: ignore
        raise NotFound()

    return inner
