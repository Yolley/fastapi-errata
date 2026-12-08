from typing import Annotated

from fastapi import Depends

from app import aliases
from app.aliases import (
    AliasOfAlias,
    AliasOfStatement,
    EitherService,
    OptionalOther,
    ServiceDependency,
    ServiceDependencyDotted,
    ServiceDependencyStatement,
    ServiceDependencyTA,
    UnionOfAliases,
)
from app.api import ApiServiceDependency
from app.services import Service, make_service_class, make_untyped, provide_service

LocalDependency = Annotated[Service, Depends(provide_service)]
NotAnAlias = make_service_class()


def plain_alias(service: ServiceDependency) -> None:
    service.run()


def type_alias_annotation(service: ServiceDependencyTA) -> None:
    service.run()


def dotted_type_alias_annotation(service: ServiceDependencyDotted) -> None:
    service.run()


def type_statement(service: ServiceDependencyStatement) -> None:
    service.run()


def alias_of_alias(service: AliasOfAlias) -> None:
    service.run()


def alias_of_type_statement(service: AliasOfStatement) -> None:
    service.run()


def union_alias(service: EitherService) -> None:
    service.run()


def optional_alias(service: OptionalOther) -> None:
    if service is not None:
        service.run()


def union_of_aliases(service: UnionOfAliases) -> None:
    service.run()


def via_module_attribute(service: aliases.ServiceDependency) -> None:
    service.run()


def via_renamed_reexport(service: ApiServiceDependency) -> None:
    service.run()


def string_annotation(service: "ServiceDependency") -> None:
    service.run()


def alias_inside_optional(service: ServiceDependency | None) -> None:
    if service is not None:
        service.run()


def same_module_alias(service: LocalDependency) -> None:
    service.run()


async def async_endpoint(service: ServiceDependency) -> None:
    service.run()


def annotated_assignment() -> None:
    service: ServiceDependency = make_untyped()
    service.run()


def untyped(service) -> None:
    service.run()


def not_an_alias(service: NotAnAlias) -> None:
    service.run()
