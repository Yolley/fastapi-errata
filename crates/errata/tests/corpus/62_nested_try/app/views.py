import logging

from app.calls import fails, fails_both, fails_conflict, prepare
from app.errors import Conflict, Gone, NotFound

logger = logging.getLogger(__name__)


def nested_both_masked() -> None:
    try:
        try:
            fails_both(True)
        except NotFound:
            pass
    except Conflict:
        pass


def inner_reraises_outer_swallows() -> None:
    try:
        try:
            fails_both(True)
        except NotFound:
            raise
    except Exception:
        logger.exception("failed")


def inner_swallows_outer_reraises() -> None:
    try:
        try:
            fails_both(True)
        except NotFound:
            pass
    except Conflict as exc:
        raise exc


def handler_body_not_guarded_by_own_try() -> None:
    try:
        fails_conflict()
    except Conflict:
        try:
            fails()
        except Gone:
            pass


def inner_handler_inside_outer_body() -> None:
    try:
        try:
            fails_conflict()
        except Conflict:
            fails()
    except NotFound:
        return


def inner_try_in_outer_else() -> None:
    try:
        prepare()
    except NotFound:
        return
    else:
        try:
            fails_both(False)
        except Conflict:
            pass
