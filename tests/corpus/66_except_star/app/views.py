import logging

from fastapi import HTTPException

from app.calls import fails_all
from app.errors import Conflict, NotFound

logger = logging.getLogger(__name__)


def star_swallow() -> None:
    try:
        fails_all(0)
    except* NotFound:
        pass


def star_bare_reraise() -> None:
    try:
        fails_all(0)
    except* NotFound:
        raise


def star_named_reraise() -> None:
    try:
        fails_all(0)
    except* NotFound as group:
        raise group


def star_order() -> None:
    try:
        fails_all(0)
    except* NotFound:
        raise
    except* Exception:
        logger.exception("failed")


def star_tuple() -> None:
    try:
        fails_all(0)
    except* (Conflict, NotFound):
        pass


def star_base_class() -> None:
    try:
        fails_all(0)
    except* HTTPException:
        logger.exception("failed")


def star_unrelated() -> None:
    try:
        fails_all(0)
    except* ValueError:
        pass
