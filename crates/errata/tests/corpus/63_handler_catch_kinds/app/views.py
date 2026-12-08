import logging

import botocore.exceptions
from fastapi import HTTPException
from starlette.exceptions import HTTPException as StarletteHTTPException

from app.calls import fails_all
from app.errors import AppError, Conflict, ListingNotFound, NotFound, RepositoryError
from app.errors import NotFound as Missing

logger = logging.getLogger(__name__)


def catches_class() -> None:
    try:
        fails_all(0)
    except NotFound:
        pass


def catches_subclass_only() -> None:
    try:
        fails_all(0)
    except ListingNotFound:
        pass


def catches_project_base() -> None:
    try:
        fails_all(0)
    except AppError:
        pass


def catches_http_exception() -> None:
    try:
        fails_all(0)
    except HTTPException:
        pass


def catches_starlette_alias() -> None:
    try:
        fails_all(0)
    except StarletteHTTPException:
        pass


def catches_exception() -> None:
    try:
        fails_all(0)
    except Exception:
        logger.exception("failed")


def catches_base_exception() -> None:
    try:
        fails_all(0)
    except BaseException:
        logger.exception("failed")


def catches_bare() -> None:
    try:
        fails_all(0)
    except:  # noqa: E722
        logger.exception("failed")


def catches_tuple() -> None:
    try:
        fails_all(0)
    except (NotFound, Conflict):
        pass


def catches_value_error() -> None:
    try:
        fails_all(0)
    except ValueError:
        pass


def catches_non_error_class() -> None:
    try:
        fails_all(0)
    except RepositoryError:
        pass


def catches_unresolved() -> None:
    try:
        fails_all(0)
    except botocore.exceptions.ClientError:
        pass


def exception_conditional_reraise() -> None:
    try:
        fails_all(0)
    except Exception as exc:
        if isinstance(exc, NotFound):
            raise
        logger.exception("failed")


def catches_alias() -> None:
    try:
        fails_all(0)
    except Missing:
        pass
