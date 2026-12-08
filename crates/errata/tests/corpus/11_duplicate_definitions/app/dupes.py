import sys
from typing import overload

from app.errors import Conflict, Gone, NotFound

if sys.platform == "win32":

    def resolve_path(name: str) -> str:
        raise NotFound()

else:

    def resolve_path(name: str) -> str:
        raise Conflict()


@overload
def parse(value: int) -> int: ...
@overload
def parse(value: str) -> str: ...
def parse(value: int | str) -> int | str:
    if value == "":
        raise Gone()
    return value


def configure() -> None:
    raise NotFound()


def configure() -> None:  # a later redefinition: the scanner unions both bodies
    raise Conflict()


class Repo:
    if sys.version_info >= (3, 12):

        def load(self) -> None:
            raise NotFound()

    else:

        def load(self) -> None:
            raise Gone()


def use_parse() -> str:
    return parse("")
