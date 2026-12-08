from app.errors import RateLimited, Throttled


def rate_limited() -> None:
    raise RateLimited()


def throttled() -> None:
    raise Throttled()
