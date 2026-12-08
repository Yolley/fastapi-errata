import typing
from typing import Annotated, Optional, TypeAlias

from fastapi import Depends

from app.services import OtherService, Service, ThirdService, provide_service

ServiceDependency = Annotated[Service, Depends(provide_service)]
ServiceDependencyTA: TypeAlias = Annotated[Service, Depends(provide_service)]
ServiceDependencyDotted: typing.TypeAlias = Service
type ServiceDependencyStatement = Annotated[Service, Depends(provide_service)]

AliasOfAlias = ServiceDependency
AliasOfStatement = ServiceDependencyStatement

EitherService = Service | OtherService
OptionalOther = Optional[OtherService]
UnionOfAliases = ServiceDependency | ThirdService
