import functools
from functools import cached_property

from app.errors import Gone, NotFound


class Repo:
    def get(self) -> dict[str, str]:
        raise NotFound()


def get_repo() -> Repo:
    return Repo()


async def get_repo_async() -> Repo:
    return Repo()


class Container:
    @property
    def repo(self) -> Repo:
        return Repo()

    @property
    def broken(self) -> int:
        raise Gone()

    def make(self) -> "Repo":
        return Repo()

    @cached_property
    def cached_repo(self) -> Repo:
        return Repo()

    @functools.cached_property
    def dotted_cached_repo(self) -> Repo:
        return Repo()

    @cached_property
    def broken_cached(self) -> int:
        raise Gone()
