from app.errors import NotFound


def fetch_remote(key: int = 0) -> bytes:
    if key < 0:
        raise NotFound()
    return b""
