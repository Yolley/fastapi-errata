import logging

from fastapi import Request

from app.lib.errors import TooManyRequests
from app.lib.redis import redis_client

logger = logging.getLogger(__name__)


class RateLimiter:
    def __init__(self, key_prefix: str, limit: int, window_s: int) -> None:
        self.key_prefix = key_prefix
        self.limit = limit
        self.window_s = window_s

    async def __call__(self, request: Request) -> None:
        client = request.client
        await self.enforce(client.host if client else "unknown")

    async def enforce(self, key: str) -> None:
        redis_key = f"{self.key_prefix}:{key}"
        try:
            count = await redis_client.incr(redis_key)
            if count == 1:
                await redis_client.expire(redis_key, self.window_s)
        except Exception:
            logger.exception("Rate limiter unavailable, letting the request through")
            return
        if count > self.limit:
            raise TooManyRequests()


limit_listing_writes = RateLimiter("listings:write", limit=10, window_s=60)
