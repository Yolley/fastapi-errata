from collections.abc import Callable

from app.errors import Conflict, NotFound

Missing = NotFound


def check() -> None:
    raise Conflict()


def uses_alias() -> None:
    raise Missing()


def run_validator(check: Callable[[], None]) -> None:
    check()


def outer() -> None:
    from app.errors import Gone

    def inner() -> None:
        raise Gone()

    inner()
