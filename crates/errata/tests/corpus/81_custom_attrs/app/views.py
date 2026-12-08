from app.errors import (
    HintOnlyFromUnconfigured,
    InvalidCursor,
    LegacyCode,
    LegacyStatus,
    OtherRoot,
    OtherRootNoInit,
    ReasonAppended,
    SecondDetailAttr,
)


def invalid_cursor() -> None:
    raise InvalidCursor()


def legacy_status() -> None:
    raise LegacyStatus()


def legacy_code() -> None:
    raise LegacyCode()


def second_detail_attr() -> None:
    raise SecondDetailAttr()


def other_root() -> None:
    raise OtherRoot()


def other_root_no_init() -> None:
    raise OtherRootNoInit()


def reason_appended() -> None:
    raise ReasonAppended("card declined")


def hint_only_from_unconfigured() -> None:
    raise HintOnlyFromUnconfigured("card declined")
