from app.errors import (
    BareStatusImportedInside,
    ClsAttr,
    ConstantImportedInside,
    ConstantKeyword,
    DottedBaseInit,
    DunderClass,
    ExplicitBaseInit,
    ExplicitBasePositional,
    ExplicitParentInit,
    ExpressionStatus,
    KeywordOnlyParamDefault,
    LocalVariableDetail,
    LocalVariableStatus,
    NotABaseInitCall,
    ParamDefault,
    ParamDefaultConstantName,
    ParamDefaultNone,
    ParamNoDefault,
    Positional,
    PositionalAndKeyword,
    PositionalSelfAttrs,
    PositionalStatusOnly,
    SelfAttr,
    SelfAttrAnnotationOnly,
    SelfAttrSub,
    SelfAttrUnbound,
    SkipsParentToFramework,
    StatusImportedInside,
    TwoArgumentSuper,
    TypeOfSelf,
    TypeOfSelfSub,
)


def raise_constant_keyword() -> None:
    raise ConstantKeyword()


def raise_self_attr() -> None:
    raise SelfAttr()


def raise_self_attr_sub() -> None:
    raise SelfAttrSub()


def raise_cls_attr() -> None:
    raise ClsAttr()


def raise_type_of_self() -> None:
    raise TypeOfSelf()


def raise_type_of_self_sub() -> None:
    raise TypeOfSelfSub()


def raise_dunder_class() -> None:
    raise DunderClass()


def raise_self_attr_unbound() -> None:
    raise SelfAttrUnbound()


def raise_self_attr_annotation_only() -> None:
    raise SelfAttrAnnotationOnly()


def raise_param_default() -> None:
    raise ParamDefault()


def raise_param_default_constant_name() -> None:
    raise ParamDefaultConstantName()


def raise_keyword_only_param_default() -> None:
    raise KeywordOnlyParamDefault()


def raise_param_default_none() -> None:
    raise ParamDefaultNone()


def raise_param_no_default() -> None:
    raise ParamNoDefault()


def raise_local_variable_status() -> None:
    raise LocalVariableStatus()


def raise_local_variable_detail() -> None:
    raise LocalVariableDetail()


def raise_expression_status() -> None:
    raise ExpressionStatus()


def raise_positional() -> None:
    raise Positional()


def raise_positional_status_only() -> None:
    raise PositionalStatusOnly()


def raise_positional_and_keyword() -> None:
    raise PositionalAndKeyword()


def raise_positional_self_attrs() -> None:
    raise PositionalSelfAttrs()


def raise_status_imported_inside() -> None:
    raise StatusImportedInside()


def raise_bare_status_imported_inside() -> None:
    raise BareStatusImportedInside()


def raise_constant_imported_inside() -> None:
    raise ConstantImportedInside()


def raise_explicit_base_init() -> None:
    raise ExplicitBaseInit()


def raise_explicit_base_positional() -> None:
    raise ExplicitBasePositional()


def raise_dotted_base_init() -> None:
    raise DottedBaseInit()


def raise_explicit_parent_init() -> None:
    raise ExplicitParentInit()


def raise_skips_parent_to_framework() -> None:
    raise SkipsParentToFramework()


def raise_two_argument_super() -> None:
    raise TwoArgumentSuper()


def raise_not_a_base_init_call() -> None:
    raise NotABaseInitCall()
