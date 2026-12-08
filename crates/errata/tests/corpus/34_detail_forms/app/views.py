from app.errors import (
    ClassConst,
    ClassConstParenthesised,
    Concatenated,
    ConstChain,
    FString,
    Formatted,
    FromCall,
    ImplicitConcat,
    InheritedDetail,
    LocalModuleConst,
    ModuleConst,
    ModuleConstViaModule,
    NoDetail,
    Parenthesised,
    PlainLiteral,
    StrEnumMember,
    TripleQuoted,
)


def raise_plain_literal() -> None:
    raise PlainLiteral()


def raise_implicit_concat() -> None:
    raise ImplicitConcat()


def raise_parenthesised() -> None:
    raise Parenthesised()


def raise_triple_quoted() -> None:
    raise TripleQuoted()


def raise_module_const() -> None:
    raise ModuleConst()


def raise_module_const_via_module() -> None:
    raise ModuleConstViaModule()


def raise_local_module_const() -> None:
    raise LocalModuleConst()


def raise_const_chain() -> None:
    raise ConstChain()


def raise_class_const() -> None:
    raise ClassConst()


def raise_class_const_parenthesised() -> None:
    raise ClassConstParenthesised()


def raise_str_enum_member() -> None:
    raise StrEnumMember()


def raise_f_string() -> None:
    raise FString()


def raise_concatenated() -> None:
    raise Concatenated()


def raise_formatted() -> None:
    raise Formatted()


def raise_from_call() -> None:
    raise FromCall()


def raise_inherited_detail() -> None:
    raise InheritedDetail()


def raise_no_detail() -> None:
    raise NoDetail()
