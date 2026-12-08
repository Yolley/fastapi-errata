from app.b import Phantom
from app.errors import NotFound


def uses_phantom() -> None:
    raise Phantom()


def healthy() -> None:
    raise NotFound()
