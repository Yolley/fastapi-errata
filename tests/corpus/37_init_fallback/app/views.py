from app.errors import (
    AttrWhenInitOmitsDetail,
    ChainEndsAttrs,
    ChainEndsNoAttrs,
    DetailLevel,
    DynamicDetailInit,
    InheritsInit,
    InitBeatsAncestorAttr,
    InitBeatsOwnAttr,
    KeywordInit,
    OwnInitWithoutArguments,
    PositionalInit,
    StatusFormInit,
    StatusOnlyInit,
    SubclassAttrBelowInit,
)


def raise_keyword_init() -> None:
    raise KeywordInit()


def raise_positional_init() -> None:
    raise PositionalInit()


def raise_status_form_init() -> None:
    raise StatusFormInit()


def raise_dynamic_detail_init() -> None:
    raise DynamicDetailInit()


def raise_status_only_init() -> None:
    raise StatusOnlyInit()


def raise_init_beats_own_attr() -> None:
    raise InitBeatsOwnAttr()


def raise_attr_when_init_omits_detail() -> None:
    raise AttrWhenInitOmitsDetail()


def raise_inherits_init() -> None:
    raise InheritsInit()


def raise_init_beats_ancestor_attr() -> None:
    raise InitBeatsAncestorAttr()


def raise_own_init_without_arguments() -> None:
    raise OwnInitWithoutArguments()


def raise_detail_level() -> None:
    raise DetailLevel()


def raise_chain_ends_attrs() -> None:
    raise ChainEndsAttrs()


def raise_chain_ends_no_attrs() -> None:
    raise ChainEndsNoAttrs()


def raise_subclass_attr_below_init() -> None:
    raise SubclassAttrBelowInit()
