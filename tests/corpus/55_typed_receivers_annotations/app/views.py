from typing import Annotated, Any, Optional

from fastapi import Depends

from app.repos import AuditRepo, CachedRepo, Repo, get_audit_repo, make_repo


def typed(repo: Repo[int]) -> None:
    repo.get(1)


def untyped(repo) -> None:
    repo.get(1)


def any_typed(repo: Any) -> None:
    repo.get(1)


def subclass_typed(repo: CachedRepo[int]) -> None:
    repo.get(1)


def inherited_method(repo: CachedRepo[int]) -> None:
    repo.close()


def optional(repo: Optional[AuditRepo]) -> None:
    if repo is not None:
        repo.get(1)


def pipe_none(repo: AuditRepo | None) -> None:
    if repo is not None:
        repo.get(1)


def annotated(repo: Annotated[AuditRepo, Depends(get_audit_repo)]) -> None:
    repo.get(1)


def string_annotation(repo: "AuditRepo") -> None:
    repo.get(1)


def union(repo: CachedRepo[int] | AuditRepo) -> None:
    repo.get(1)


def annotated_assignment() -> None:
    repo: AuditRepo = make_repo()
    repo.get(1)


class Service:
    repo: AuditRepo

    def run(self) -> None:
        self.repo.get(1)
