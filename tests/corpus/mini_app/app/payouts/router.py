from typing import Annotated

from fastapi import APIRouter, Depends, status

from app.auth.dependencies import provide_admin
from app.payouts.rates import refresh_exchange_rates
from app.payouts.service import PayoutServiceDependency, approve_and_notify
from app.payouts.signing import SignerDependency
from app.users.models import User

router = APIRouter(prefix="/payouts", tags=["payouts"])


@router.get("/{payout_id}")
async def get_payout(payout_id: int, service: PayoutServiceDependency) -> dict[str, object]:
    payout = await service.get_payout(payout_id)
    return {"id": payout.id, "amount": payout.amount, "approved": payout.approved}


@router.post("/{payout_id}/approve")
async def approve_payout(
    payout_id: int,
    service: PayoutServiceDependency,
    admin: Annotated[User, Depends(provide_admin)],
) -> dict[str, str]:
    signature = await approve_and_notify(service, payout_id)
    return {"signature": signature.hex() if signature else ""}


@router.get("/signer/public-key")
async def signer_public_key(signer: SignerDependency) -> dict[str, str]:
    return {"public_key": signer.public_key().hex()}


@router.post("/rates/refresh", status_code=status.HTTP_202_ACCEPTED)
async def refresh_rates() -> None:
    await refresh_exchange_rates()
