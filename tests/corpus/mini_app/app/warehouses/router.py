from collections.abc import AsyncIterator
from typing import Annotated, Any

from aiohttp import ClientSession
from fastapi import APIRouter, Depends

from app.warehouses import client as warehouses_client
from app.warehouses.errors import WarehouseDoesNotExist

router = APIRouter(prefix="/warehouses", tags=["warehouses"])


async def provide_http() -> AsyncIterator[ClientSession]:
    async with ClientSession() as http:
        yield http


HttpDep = Annotated[ClientSession, Depends(provide_http)]


@router.get("/{warehouse_id}")
async def get_warehouse(warehouse_id: str, http: HttpDep) -> dict[str, Any]:
    return await warehouses_client.fetch_warehouse(http, warehouse_id)


@router.get("/{warehouse_id}/claims")
async def get_claims(warehouse_id: str, chain: str, http: HttpDep) -> list[dict[str, Any]]:
    return await warehouses_client.list_claims(http, warehouse_id, chain)


@router.get("/{warehouse_id}/status")
async def warehouse_status(warehouse_id: str, http: HttpDep) -> dict[str, str]:
    try:
        await warehouses_client.fetch_warehouse(http, warehouse_id)
    except WarehouseDoesNotExist:
        return {"status": "unknown"}
    return {"status": "active"}
