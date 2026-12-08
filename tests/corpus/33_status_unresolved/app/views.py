from fastapi import HTTPException

from app.errors import (
    FixesUnresolved,
    pick_status,
    BoundButUnresolved,
    FromCall,
    FromEnumValue,
    FromExternalSetting,
    InheritsUnresolved,
    InitPassesOnlyDetail,
    NoStatusAnywhere,
    NonStandardName,
    WebSocketCode,
)


def raise_from_call() -> None:
    raise FromCall()


def raise_from_external_setting() -> None:
    raise FromExternalSetting()


def raise_from_enum_value() -> None:
    raise FromEnumValue()


def raise_non_standard_name() -> None:
    raise NonStandardName()


def raise_web_socket_code() -> None:
    raise WebSocketCode()


def raise_inherits_unresolved() -> None:
    raise InheritsUnresolved()


def raise_no_status_anywhere() -> None:
    raise NoStatusAnywhere()


def raise_bound_but_unresolved() -> None:
    raise BoundButUnresolved()


def raise_fixes_unresolved() -> None:
    raise FixesUnresolved()


def inline_dynamic(code: int) -> None:
    raise HTTPException(status_code=code, detail="Dynamic status")


def inline_from_call() -> None:
    raise HTTPException(status_code=pick_status(), detail="Called status")


def mixed(flag: bool) -> None:
    if flag:
        raise FromCall()
    raise FixesUnresolved()


def raise_init_passes_only_detail() -> None:
    raise InitPassesOnlyDetail()
