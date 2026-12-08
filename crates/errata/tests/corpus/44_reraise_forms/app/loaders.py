from app.errors import Conflict, NotFound


def load(key: str) -> str:
    if not key:
        raise NotFound()
    return key


def load_both(key: str) -> str:
    if not key:
        raise NotFound()
    if key == "locked":
        raise Conflict()
    return key


def load_conflict(key: str) -> str:
    if key == "locked":
        raise Conflict()
    return key
