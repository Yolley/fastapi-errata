import os

from app.errors import Conflict, Gone, NotFound

if os.environ.get("APP_ENV") == "broken":
    raise NotFound()


class Settings:
    if os.environ.get("STRICT_SETTINGS") == "invalid":
        raise Conflict()

    debug: bool = False


def load() -> Settings:
    return Settings()


def require_env(name: str) -> str:
    value = os.environ.get(name)
    if value is None:
        raise Gone()
    return value
