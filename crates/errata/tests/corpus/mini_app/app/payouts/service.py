import logging
from typing import Annotated

from aiohttp import ClientSession
from fastapi import Depends, HTTPException
from sqlalchemy import select
from sqlalchemy.ext.asyncio import AsyncSession

from app.config import settings
from app.lib.db import get_one_item, provide_session
from app.lib.errors import DetailedHTTPException
from app.payouts.errors import PayoutNotFound, PayoutRejected
from app.payouts.models import Payout
from app.payouts.signing import Signer, SignerDependency

logger = logging.getLogger(__name__)


class PayoutService:
    def __init__(self, session: AsyncSession, signer: Signer) -> None:
        self.session = session
        self.signer = signer

    async def get_payout(self, payout_id: int) -> Payout:
        query = select(Payout).where(Payout.id == payout_id)
        return await get_one_item(query, self.session, not_found_error=PayoutNotFound)

    async def approve(self, payout_id: int) -> bytes:
        payout = await self.get_payout(payout_id)
        if payout.approved:
            raise PayoutRejected("already approved")
        signature = self.signer.sign(payout.digest)
        payout.approved = True
        await self.session.commit()
        return signature


def provide_payout_service(
    session: Annotated[AsyncSession, Depends(provide_session)],
    signer: SignerDependency,
) -> PayoutService:
    return PayoutService(session, signer)


PayoutServiceDependency = Annotated[PayoutService, Depends(provide_payout_service)]


async def notify_webhook(payout_id: int) -> None:
    if not settings.payout_webhook_url:
        raise HTTPException(status_code=500, detail="Payout webhook not configured")
    async with ClientSession() as http:
        await http.post(settings.payout_webhook_url, json={"payout_id": payout_id})


async def approve_and_notify(service: PayoutServiceDependency, payout_id: int) -> bytes | None:
    try:
        signature = await service.approve(payout_id)
        await notify_webhook(payout_id)
    except DetailedHTTPException:
        raise
    except Exception:
        logger.exception("Payout %s approval failed", payout_id)
        return None
    return signature
