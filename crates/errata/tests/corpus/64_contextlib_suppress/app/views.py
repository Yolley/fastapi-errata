import contextlib
from contextlib import suppress
from contextlib import suppress as ignoring

from app.calls import fails_both
from app.errors import Conflict, NotFound


def suppress_class() -> None:
    with contextlib.suppress(NotFound):
        fails_both(True)


def suppress_exception() -> None:
    with suppress(Exception):
        fails_both(True)


def suppress_unrelated() -> None:
    with suppress(ValueError, KeyError):
        fails_both(True)


def suppress_several() -> None:
    with suppress(NotFound, Conflict):
        fails_both(True)


def after_block() -> None:
    with suppress(NotFound):
        pass
    fails_both(True)


def direct_raise() -> None:
    with suppress(Conflict):
        raise Conflict()


def inside_try() -> None:
    try:
        with suppress(NotFound):
            fails_both(True)
    except Conflict:
        pass


def aliased() -> None:
    with ignoring(NotFound):
        fails_both(True)
