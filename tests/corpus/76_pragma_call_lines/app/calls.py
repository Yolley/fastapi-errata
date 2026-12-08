from app.errors import Conflict, Gone, NotFound


def fails_both(flag: bool) -> None:
    raise NotFound() if flag else Conflict()


async def async_fails() -> None:
    raise NotFound()


def wrap(value: object) -> object:
    if value is None:
        raise Gone()
    return value
