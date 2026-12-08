from collections.abc import Callable

import httpx

from app import checks
from app.checks import check_exists, check_name

callbacks: list[Callable[[], None]] = []


def validate_all(name: str) -> None:
    check_name(name)


def chain(name: str) -> None:
    validate_all(name)


async def awaited(item_id: int) -> None:
    await checks.check_remote(item_id)


def in_lambda(ids: list[int]) -> list[int]:
    return sorted(ids, key=lambda i: check_exists(i))


def lambda_never_called(name: str) -> None:
    callbacks.append(lambda: check_name(name))


def in_list_comprehension(ids: list[int]) -> list[int]:
    return [check_exists(i) for i in ids]


def in_generator(names: list[str]) -> bool:
    return all(check_name(n) is None for n in names)


def in_dict_comprehension(names: list[str]) -> dict[str, None]:
    return {n: check_name(n) for n in names}


def in_fstring(item_id: int) -> str:
    return f"item {check_exists(item_id)}"


def in_assert(name: str) -> None:
    assert check_name(name) is None


def nested_decorator_ignored() -> Callable[[], None]:
    @checks.decorate(checks.make_guard())
    def inner() -> None:
        return None

    return inner


def nested_default_ignored() -> Callable[..., int]:
    def inner(limit: int = checks.default_limit()) -> int:
        return limit

    return inner


async def unresolved_calls() -> None:
    async with httpx.AsyncClient() as client:
        await client.get("https://example.com")
