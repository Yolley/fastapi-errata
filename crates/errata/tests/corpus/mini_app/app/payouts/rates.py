from aiohttp import ClientError, ClientSession
from shared_observability.decorators import suppress_and_log

from app.config import settings
from app.lib.errors import ServiceUnavailable

exchange_rates: dict[str, float] = {}


async def fetch_rates() -> dict[str, float]:
    try:
        async with ClientSession() as http:
            async with http.get(f"{settings.rates_api_url}/rates") as response:
                response.raise_for_status()
                return await response.json()
    except ClientError as e:
        raise ServiceUnavailable() from e


@suppress_and_log
async def refresh_exchange_rates() -> None:
    exchange_rates.update(await fetch_rates())
