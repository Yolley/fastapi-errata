import logging

from fastapi import HTTPException

from app.calls import fails_all
from app.errors import AppError, Conflict, ListingNotFound, NotFound

logger = logging.getLogger(__name__)


def reraise_then_swallow() -> None:
    try:
        fails_all(0)
    except NotFound:
        raise
    except Exception:
        logger.exception("failed")


def swallow_then_reraise() -> None:
    try:
        fails_all(0)
    except Exception:
        logger.exception("failed")
    except NotFound:
        raise


def three_handlers() -> None:
    try:
        fails_all(0)
    except ListingNotFound:
        pass
    except NotFound:
        raise
    except Exception:
        pass


def three_handlers_specific_last() -> None:
    try:
        fails_all(0)
    except Conflict:
        raise
    except AppError:
        pass
    except NotFound:
        raise


def subclass_reraised_parent_swallowed() -> None:
    try:
        fails_all(0)
    except ListingNotFound as exc:
        raise exc
    except NotFound:
        return


def unrelated_reraising_handler_first() -> None:
    try:
        fails_all(0)
    except ValueError:
        raise
    except NotFound:
        pass


def tuple_mixed_with_unrelated() -> None:
    try:
        fails_all(0)
    except (ValueError, NotFound):
        pass


def tuple_of_unrelated() -> None:
    try:
        fails_all(0)
    except (ValueError, KeyError):
        pass


def tuple_reraise_then_swallow() -> None:
    try:
        fails_all(0)
    except (KeyError, NotFound, Conflict):
        raise
    except BaseException:
        pass


def tuple_with_base_class() -> None:
    try:
        fails_all(0)
    except (KeyError, HTTPException):
        pass


def nested_reraise_reaches_outer() -> None:
    try:
        try:
            fails_all(0)
        except NotFound:
            raise
        except Exception:
            pass
    except ListingNotFound:
        pass
