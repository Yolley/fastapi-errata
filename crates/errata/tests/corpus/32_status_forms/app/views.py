from app.errors import (
    BareImported,
    ClassConstant,
    ClassConstantOfHttpStatus,
    DigitsOnly,
    FastapiStatus,
    HttpStatusDotted,
    HttpStatusEnum,
    HttpStatusTeapot,
    InheritedStatus,
    IntLiteral,
    LocalConstant,
    ModuleAttrConstant,
    ModuleConstant,
    ModuleConstantOfStatus,
    StarletteDotted,
)


def raise_int_literal() -> None:
    raise IntLiteral()


def raise_fastapi_status() -> None:
    raise FastapiStatus()


def raise_starlette_dotted() -> None:
    raise StarletteDotted()


def raise_bare_imported() -> None:
    raise BareImported()


def raise_digits_only() -> None:
    raise DigitsOnly()


def raise_http_status_enum() -> None:
    raise HttpStatusEnum()


def raise_http_status_dotted() -> None:
    raise HttpStatusDotted()


def raise_http_status_teapot() -> None:
    raise HttpStatusTeapot()


def raise_module_constant() -> None:
    raise ModuleConstant()


def raise_module_constant_of_status() -> None:
    raise ModuleConstantOfStatus()


def raise_local_constant() -> None:
    raise LocalConstant()


def raise_class_constant() -> None:
    raise ClassConstant()


def raise_class_constant_of_http_status() -> None:
    raise ClassConstantOfHttpStatus()


def raise_module_attr_constant() -> None:
    raise ModuleAttrConstant()


def raise_inherited_status() -> None:
    raise InheritedStatus()
