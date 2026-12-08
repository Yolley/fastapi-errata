from app.calls import async_fails, fails_both, wrap


def ignore_call() -> None:
    fails_both(True)  # errata: ignore


def ignore_matching() -> None:
    fails_both(True)  # errata: ignore[NotFound]


def ignore_by_status_class() -> None:
    fails_both(True)  # errata: ignore[4xx]


async def awaited() -> None:
    await async_fails()  # errata: ignore


def assigned() -> None:
    result = fails_both(True)  # errata: ignore
    return result


def multiline_outer_line() -> object:
    return wrap(  # errata: ignore
        fails_both(True),
    )


def multiline_inner_line() -> object:
    return wrap(
        fails_both(True),  # errata: ignore
    )


def only_one_of_two_lines() -> None:
    fails_both(True)  # errata: ignore
    fails_both(False)
