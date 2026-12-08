from fastapi import HTTPException

from app.lib.errors import Conflict, NotFound


class PayoutNotFound(NotFound):
    DETAIL = "Payout not found"


class PayoutRejected(Conflict):
    DETAIL = "Payout rejected"

    def __init__(self, reason: str) -> None:
        HTTPException.__init__(self, status_code=self.STATUS_CODE, detail=f"{self.DETAIL}: {reason}")
