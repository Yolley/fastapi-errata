from app import b


def walk_a(depth: int) -> None:
    if depth:
        b.walk_b(depth - 1)
