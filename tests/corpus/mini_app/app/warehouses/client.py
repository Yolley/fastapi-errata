from typing import Any

from aiohttp import ClientError, ClientResponseError, ClientSession
from fastapi import HTTPException, status

from app.config import settings
from app.warehouses.errors import WarehouseApiUnavailable, WarehouseDoesNotExist

SUPPORTED_CHAINS = frozenset({"north", "south", "east"})


async def fetch_warehouse(http: ClientSession, warehouse_id: str) -> dict[str, Any]:
    url = f"{settings.warehouse_api_url}/warehouses/{warehouse_id}"
    try:
        async with http.get(url) as response:
            response.raise_for_status()
            return await response.json()
    except ClientResponseError as e:
        if e.status != 404:
            raise e
        raise WarehouseDoesNotExist from e


async def list_claims(http: ClientSession, warehouse_id: str, chain: str) -> list[dict[str, Any]]:
    if chain not in SUPPORTED_CHAINS:
        raise HTTPException(status_code=status.HTTP_400_BAD_REQUEST, detail=f"Unsupported chain {chain}")
    warehouse = await fetch_warehouse(http, warehouse_id)
    if warehouse.get("chain") != chain:
        raise HTTPException(status_code=404, detail="Warehouse not found")
    url = f"{settings.warehouse_api_url}/warehouses/{warehouse_id}/claims"
    try:
        async with http.get(url) as response:
            response.raise_for_status()
            return await response.json()
    except ClientError as e:
        raise WarehouseApiUnavailable() from e
