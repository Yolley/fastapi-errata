from typing import Generic, TypeVar

from app.errors import BadRequest, Conflict, Gone, NotFound

T = TypeVar("T")


class Repo(Generic[T]):
    def get(self, key: int) -> T:
        raise NotFound()

    def close(self) -> None:
        raise Gone()


class CachedRepo(Repo[T]):
    def get(self, key: int) -> T:
        raise Conflict()


class AuditRepo:
    def get(self, key: int) -> None:
        raise BadRequest()


def make_repo():
    return AuditRepo()


def get_audit_repo() -> AuditRepo:
    return AuditRepo()
