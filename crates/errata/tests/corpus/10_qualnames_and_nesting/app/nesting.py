from collections.abc import Callable

from app.errors import Conflict, Gone, NotFound


def outer() -> Callable[[], None]:
    def inner() -> None:
        raise NotFound()

    async def inner_async() -> None:
        def innermost() -> None:
            raise Gone()

        innermost()

    return inner


def factory() -> type:
    class Local:
        def method(self) -> None:
            raise Conflict()

    return Local


class Outer:
    class Inner:
        async def handle(self) -> None:
            raise Conflict()

    def method(self) -> None:
        def helper() -> None:
            raise Gone()

        helper()
