from app.errors import BadRequest, Conflict, Gone


def render(page: int) -> bytes:
    if page < 1:
        raise BadRequest()
    return b""


def resize(size: int = 0) -> bytes:
    if size > 4096:
        raise Conflict()
    return b""


def notify(message: str) -> None:
    if not message:
        raise Gone()
