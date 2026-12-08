from fastapi import HTTPException

from app.errors import Conflict, Gone, NotFound, ServiceUnavailable


def ignore_all() -> None:
    raise NotFound()  # errata: ignore


def ignore_matching() -> None:
    raise Conflict()  # errata: ignore[Conflict]


def ignore_non_matching() -> None:
    raise Gone()  # errata: ignore[Conflict]


def conditional(flag: bool) -> None:
    raise NotFound() if flag else Conflict()  # errata: ignore[NotFound]


def several_patterns(flag: bool) -> None:
    raise (NotFound if flag else ServiceUnavailable)()  # errata: ignore[NotFound, 5xx]


def multiline_start() -> None:
    raise HTTPException(  # errata: ignore
        status_code=404,
        detail="Pragma on the first line",
    )


def multiline_continuation() -> None:
    raise HTTPException(
        status_code=409,
        detail="Pragma on a later line",  # errata: ignore
    )


def pragma_in_string() -> None:
    raise HTTPException(status_code=400, detail="# errata: ignore")


def after_other_comment() -> None:
    raise NotFound()  # type: ignore[misc]  # errata: ignore


def previous_line() -> None:
    # errata: ignore
    raise NotFound()


def unparseable_pattern() -> None:
    raise Gone()  # errata: ignore[???]
