import asyncio

from app import utils
from app.remote import fetch_remote
from app.utils import retry


def uses_retry() -> bytes:
    return retry(fetch_remote, 1)


def uses_retry_module() -> bytes:
    return utils.retry(fetch_remote)


async def default_replaced() -> bytes:
    return await asyncio.to_thread(fetch_remote, 1)
