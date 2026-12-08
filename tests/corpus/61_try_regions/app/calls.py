from app.errors import Conflict, NotFound


def prepare() -> None:
    return None


def fails() -> None:
    raise NotFound()


def fails_conflict() -> None:
    raise Conflict()


def fails_both(flag: bool) -> None:
    if flag:
        raise NotFound()
    raise Conflict()
