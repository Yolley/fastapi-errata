from . import helpers
from .. import shared
from ...errors import NotFound
from ..shared import common_check
from .helpers import check as chk


def via_sibling_module() -> None:
    helpers.check()


def via_parent_module() -> None:
    shared.shared_check()


def via_parent_name() -> None:
    common_check()


def via_grandparent() -> None:
    raise NotFound()


def via_alias() -> None:
    chk()
