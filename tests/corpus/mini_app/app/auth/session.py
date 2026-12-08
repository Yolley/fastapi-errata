import json

from redis.exceptions import RedisError

from app.auth.errors import SessionStoreUnavailable
from app.lib.redis import redis_client
from app.users.models import User


class SessionStore:
    def __init__(self, prefix: str = "session") -> None:
        self.prefix = prefix

    async def load_user(self, token: str) -> User | None:
        try:
            raw = await redis_client.get(f"{self.prefix}:{token}")
        except RedisError as e:
            raise SessionStoreUnavailable() from e
        if raw is None:
            return None
        return User(**json.loads(raw))


def provide_session_store() -> SessionStore:
    return SessionStore()
