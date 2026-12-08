from fastapi import HTTPException

from app.errors import (
    AttributeDetailNoHint,
    ConstantDetailNoHint,
    DetailOrDefault,
    HintFromConstant,
    HintFromLowerCase,
    InheritsHint,
    NoAttributeNoHint,
    NonConstantAttributeNoHint,
    OverridesHint,
    ParamDefaultDetail,
    ReasonAppending,
    ShadowedByFString,
)


def reason_appending() -> None:
    raise ReasonAppending("card declined")


def inherits_hint() -> None:
    raise InheritsHint("card declined")


def overrides_hint() -> None:
    raise OverridesHint("insufficient funds")


def hint_from_constant() -> None:
    raise HintFromConstant("expired in 2025")


def hint_from_lower_case() -> None:
    raise HintFromLowerCase("reason")


def detail_or_default() -> None:
    raise DetailOrDefault()


def param_default_detail() -> None:
    raise ParamDefaultDetail()


def constant_detail_no_hint() -> None:
    raise ConstantDetailNoHint()


def attribute_detail_no_hint() -> None:
    raise AttributeDetailNoHint()


def no_attribute_no_hint() -> None:
    raise NoAttributeNoHint("reason")


def non_constant_attribute_no_hint() -> None:
    raise NonConstantAttributeNoHint("reason")


def shadowed_by_f_string() -> None:
    raise ShadowedByFString("reason")


def inline_dynamic(item_id: int) -> None:
    raise HTTPException(status_code=400, detail=f"Bad item {item_id}")
