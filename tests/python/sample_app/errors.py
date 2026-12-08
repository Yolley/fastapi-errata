"""Error classes, shaped like a typical service's `app/lib/errors.py`."""

import re

from fastapi import HTTPException, status

_ACRONYM_RE = re.compile(r"([A-Z\d]+)(?=[A-Z\d]|$)")
_SPLIT_RE = re.compile(r"([\-_]*[A-Z][^A-Z]*[\-_]*)")


def decamelize(name: str) -> str:
    """`humps.decamelize` (pyhumps 3.8), inlined so the sample app needs no extra dependency."""
    if name.isupper() or name.isnumeric():
        return name
    fixed = _ACRONYM_RE.sub(lambda match: match.group(0).title(), name)
    return "_".join(part for part in _SPLIT_RE.split(fixed) if part).lower()


class DetailedHTTPException(HTTPException):
    STATUS_CODE: int = status.HTTP_500_INTERNAL_SERVER_ERROR
    DETAIL: str = "Server error"

    def __init__(self, **kwargs: object) -> None:
        super().__init__(status_code=self.STATUS_CODE, detail=self.DETAIL, **kwargs)  # type: ignore[arg-type]

    @property
    def code(self) -> str:
        return decamelize(type(self).__name__).upper()


class NotFound(DetailedHTTPException):
    STATUS_CODE = status.HTTP_404_NOT_FOUND
    DETAIL = "Not found"


class ListingNotFound(NotFound):
    DETAIL = "Listing not found"


class NotAuthenticated(DetailedHTTPException):
    STATUS_CODE = status.HTTP_401_UNAUTHORIZED
    DETAIL = "Not authenticated"


class InvalidToken(NotAuthenticated):
    DETAIL = "Invalid token"


class PermissionDenied(DetailedHTTPException):
    STATUS_CODE = status.HTTP_403_FORBIDDEN
    DETAIL = "Permission denied"


class ListingLocked(DetailedHTTPException):
    STATUS_CODE = status.HTTP_409_CONFLICT
    DETAIL = "Listing is locked"


class RateLimited(DetailedHTTPException):
    STATUS_CODE = 429
    DETAIL = "Too many requests"


class OAuthFailed(DetailedHTTPException):
    STATUS_CODE = status.HTTP_502_BAD_GATEWAY
    DETAIL = "Identity provider failed"


class InternalOnly(DetailedHTTPException):
    STATUS_CODE = status.HTTP_418_IM_A_TEAPOT
    DETAIL = "Never documented"
