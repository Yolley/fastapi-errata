from app.factories import (
    Errors,
    factory_that_raises,
    make_either,
    make_generic,
    make_not_found,
    make_optional,
    make_string,
    make_unannotated,
)


def raise_factory() -> None:
    raise make_not_found()


def raise_either(flag: bool) -> None:
    raise make_either(flag)


def raise_optional() -> None:
    raise make_optional(True)


def raise_string() -> None:
    raise make_string()


def raise_generic() -> None:
    raise make_generic()


def raise_unannotated() -> None:
    raise make_unannotated()


def raise_from_raising_factory() -> None:
    raise factory_that_raises()


def raise_static_factory() -> None:
    raise Errors.conflict()
