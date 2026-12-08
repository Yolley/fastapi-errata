from fastapi import APIRouter
from pydantic import BaseModel

from sample_app.billing import errors

router = APIRouter(prefix="/invoices", tags=["billing"])


class RateLimited(BaseModel):
    """A hand-written model whose name clashes with the error class `sample_app.errors.RateLimited`."""

    detail: str
    retry_after: int


def find_invoice(invoice_id: int) -> dict[str, int]:
    if invoice_id <= 0:
        raise errors.NotFound()
    return {"id": invoice_id}


@router.get("/{invoice_id}", responses={429: {"model": RateLimited, "description": "Slow down"}})
async def get_invoice(invoice_id: int) -> dict[str, int]:
    return find_invoice(invoice_id)
