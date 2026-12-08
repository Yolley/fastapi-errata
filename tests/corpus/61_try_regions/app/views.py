import logging

from app.calls import fails, fails_conflict, prepare
from app.errors import Conflict, Gone, NotFound

logger = logging.getLogger(__name__)


def call_in_body() -> None:
    try:
        fails()
    except NotFound:
        return


def call_in_else() -> None:
    try:
        prepare()
    except NotFound:
        return
    else:
        fails()


def call_in_finally() -> None:
    try:
        prepare()
    except NotFound:
        pass
    finally:
        fails()


def call_in_handler() -> None:
    try:
        fails_conflict()
    except Conflict:
        fails()


def raise_in_body(flag: bool) -> None:
    try:
        if flag:
            raise NotFound()
    except NotFound:
        logger.info("not found")


def raise_in_handler() -> None:
    try:
        fails_conflict()
    except Conflict:
        raise Gone()


def after_try() -> None:
    try:
        fails()
    except NotFound:
        pass
    fails()


def unrelated_handler() -> None:
    try:
        fails()
    except Conflict:
        pass


def try_finally_only() -> None:
    try:
        fails()
    finally:
        logger.info("cleanup")
