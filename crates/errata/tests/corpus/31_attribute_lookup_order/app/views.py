from app.errors import (
    AttrOnlyMixedCase,
    Diamond,
    LowerOnly,
    MixedCase,
    MixinLeft,
    MixinRight,
    RightFirst,
)


def raise_diamond() -> None:
    raise Diamond()


def raise_right_first() -> None:
    raise RightFirst()


def raise_mixin_left() -> None:
    raise MixinLeft()


def raise_mixin_right() -> None:
    raise MixinRight()


def raise_lower_only() -> None:
    raise LowerOnly()


def raise_mixed_case() -> None:
    raise MixedCase()


def raise_attr_only_mixed_case() -> None:
    raise AttrOnlyMixedCase()
