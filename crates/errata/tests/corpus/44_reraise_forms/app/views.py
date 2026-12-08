import logging
from collections.abc import Callable

from app.errors import Conflict, Gone, NotFound
from app.loaders import load, load_both, load_conflict

logger = logging.getLogger(__name__)
callbacks: list[Callable[[], None]] = []


def bare_reraise(key: str) -> str:
    try:
        return load(key)
    except NotFound:
        logger.warning("missing %s", key)
        raise


def named_reraise(key: str) -> str:
    try:
        return load(key)
    except NotFound as exc:
        raise exc


def named_reraise_from_none(key: str) -> str:
    try:
        return load(key)
    except NotFound as exc:
        raise exc from None


def conditional_reraise(key: str) -> str:
    try:
        return load_both(key)
    except NotFound as exc:
        if exc.detail != "Not found":
            raise exc
        raise Gone() from exc


def swallow(key: str) -> str | None:
    try:
        return load(key)
    except NotFound:
        return None


def translate(key: str) -> str:
    try:
        return load(key)
    except NotFound as exc:
        raise Conflict() from exc


def raise_of_alias(key: str) -> str:
    try:
        return load(key)
    except NotFound as exc:
        error = exc
        raise error


def reraise_only_in_nested_function(key: str) -> str | None:
    try:
        return load(key)
    except NotFound:

        def callback() -> None:
            raise

        callbacks.append(callback)
        return None


def bare_raise_outside_handler() -> None:
    raise


def outer_name_in_inner_handler(key: str) -> str:
    try:
        return load(key)
    except NotFound as outer_exc:
        try:
            return load_conflict(key)
        except Conflict:
            raise outer_exc
