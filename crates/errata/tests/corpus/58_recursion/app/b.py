from app import a
from app.errors import NotFound


def walk_b(depth: int) -> None:
    if depth > 100:
        raise NotFound()
    a.walk_a(depth)
