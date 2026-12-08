from app.errors import Conflict


def before_the_error() -> None:
    raise Conflict()


def broken(:
    return 1
