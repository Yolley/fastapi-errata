from typing import Annotated

from fastapi import Depends, Request

from app.auth.errors import AuthRequired, InvalidSession, KYCNotApproved, UserBanned
from app.auth.session import SessionStore, provide_session_store
from app.lib.errors import PermissionDenied
from app.users.models import User


class BaseUserAuthDependency:
    def __init__(self, *, allow_banned: bool = False) -> None:
        self.allow_banned = allow_banned

    async def __call__(
        self,
        request: Request,
        store: Annotated[SessionStore, Depends(provide_session_store)],
    ) -> User:
        token = request.headers.get("Authorization", "").removeprefix("Bearer ").strip()
        if not token:
            raise AuthRequired()
        user = await store.load_user(token)
        if user is None:
            raise InvalidSession()
        self.validate_entity(user)
        return user

    def validate_entity(self, user: User) -> None:
        """Hook for subclasses: reject users that may not use the route."""


class UserAuthDependency(BaseUserAuthDependency):
    def validate_entity(self, user: User) -> None:
        if user.banned and not self.allow_banned:
            raise UserBanned()


class KYCUserAuthDependency(UserAuthDependency):
    def validate_entity(self, user: User) -> None:
        super().validate_entity(user)
        if not user.kyc_approved:
            raise KYCNotApproved()


class AdminAuthDependency(BaseUserAuthDependency):
    def validate_entity(self, user: User) -> None:
        if not user.is_admin:
            raise PermissionDenied()


provide_user = BaseUserAuthDependency(allow_banned=True)
provide_user_active = UserAuthDependency()
provide_user_kyc = KYCUserAuthDependency()
provide_admin = AdminAuthDependency()
