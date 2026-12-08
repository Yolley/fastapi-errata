from typing import Literal

from pydantic import BaseModel


class PermissionDenied(BaseModel):
    """Hand-written error model, as services often declare in `responses=`; errata must reuse it."""

    detail: Literal["Permission denied"]
    code: Literal["PERMISSION_DENIED"]
