import fastapi
from fastapi import HTTPException, status

from app import codes


class ConstantKeyword(HTTPException):
    def __init__(self) -> None:
        super().__init__(status_code=status.HTTP_404_NOT_FOUND, detail=codes.GONE_TEXT)


class SelfAttr(HTTPException):
    STATUS_CODE = 409
    DETAIL = "Via self"

    def __init__(self) -> None:
        super().__init__(status_code=self.STATUS_CODE, detail=self.DETAIL)


class SelfAttrSub(SelfAttr):
    STATUS_CODE = 423


class ClsAttr(HTTPException):
    """X need not be one of status-attrs / detail-attrs: the argument names the attribute."""

    STATUS = 410
    MESSAGE = "Via cls"

    def __init__(cls) -> None:
        super().__init__(status_code=cls.STATUS, detail=cls.MESSAGE)


class TypeOfSelf(HTTPException):
    STATUS_CODE = 403
    DETAIL = "Via type(self)"

    def __init__(self) -> None:
        super().__init__(status_code=type(self).STATUS_CODE, detail=type(self).DETAIL)


class TypeOfSelfSub(TypeOfSelf):
    DETAIL = "Subclass via type(self)"


class DunderClass(HTTPException):
    """self.__class__.X is the same lookup as type(self).X."""

    STATUS_CODE = 400
    DETAIL = "Via __class__"

    def __init__(self) -> None:
        super().__init__(status_code=self.__class__.STATUS_CODE, detail=self.DETAIL)


class SelfAttrUnbound(HTTPException):
    STATUS_CODE = 400

    def __init__(self) -> None:
        super().__init__(status_code=self.MISSING, detail="Unbound attribute")


class SelfAttrAnnotationOnly(HTTPException):
    LEVEL: int

    def __init__(self) -> None:
        super().__init__(status_code=self.LEVEL, detail="Annotation only")


class ParamDefault(HTTPException):
    def __init__(self, status_code: int = status.HTTP_402_PAYMENT_REQUIRED, detail: str = "Default detail") -> None:
        super().__init__(status_code=status_code, detail=detail)


class ParamDefaultConstantName(HTTPException):
    def __init__(self, code: int = codes.TEAPOT) -> None:
        super().__init__(code, "Teapot by default")


class KeywordOnlyParamDefault(HTTPException):
    def __init__(self, *, status_code: int = 404, detail: str = "Keyword-only default") -> None:
        super().__init__(status_code=status_code, detail=detail)


class ParamDefaultNone(HTTPException):
    STATUS_CODE = 400

    def __init__(self, status_code: int | None = None) -> None:
        super().__init__(status_code=status_code, detail="Default is None")


class ParamNoDefault(HTTPException):
    STATUS_CODE = 400

    def __init__(self, status_code: int, detail: str) -> None:
        super().__init__(status_code=status_code, detail=detail)


class LocalVariableStatus(HTTPException):
    def __init__(self) -> None:
        code = 404
        super().__init__(status_code=code, detail="Local status")


class LocalVariableDetail(HTTPException):
    def __init__(self) -> None:
        message = "Local detail"
        super().__init__(status_code=404, detail=message)


class ExpressionStatus(HTTPException):
    STATUS_CODE = 400

    def __init__(self) -> None:
        super().__init__(status_code=self.STATUS_CODE + 1, detail="Expression status")


class Positional(HTTPException):
    def __init__(self) -> None:
        super().__init__(status.HTTP_409_CONFLICT, "Both positional")


class PositionalStatusOnly(HTTPException):
    DETAIL = "From the attribute"

    def __init__(self) -> None:
        super().__init__(404)


class PositionalAndKeyword(HTTPException):
    def __init__(self) -> None:
        super().__init__(410, detail="Mixed")


class PositionalSelfAttrs(HTTPException):
    STATUS_CODE = 429
    DETAIL = "Positional self attributes"

    def __init__(self) -> None:
        super().__init__(self.STATUS_CODE, self.DETAIL)


class StatusImportedInside(HTTPException):
    def __init__(self) -> None:
        from fastapi import status as http_status

        super().__init__(status_code=http_status.HTTP_404_NOT_FOUND, detail="Imported inside")


class BareStatusImportedInside(HTTPException):
    def __init__(self) -> None:
        from starlette.status import HTTP_423_LOCKED

        super().__init__(status_code=HTTP_423_LOCKED, detail="Bare name imported inside")


class ConstantImportedInside(HTTPException):
    def __init__(self) -> None:
        from app.codes import TEAPOT

        super().__init__(status_code=TEAPOT, detail="Module constant imported inside")


class ExplicitBaseInit(HTTPException):
    def __init__(self) -> None:
        HTTPException.__init__(self, status_code=404, detail="Explicit base init")


class ExplicitBasePositional(HTTPException):
    def __init__(self) -> None:
        HTTPException.__init__(self, 409, "Explicit base positional")


class DottedBaseInit(fastapi.HTTPException):
    def __init__(self) -> None:
        fastapi.HTTPException.__init__(self, status_code=403, detail="Dotted base init")


class ParentWithStatus(HTTPException):
    def __init__(self, detail: str | None = None) -> None:
        super().__init__(status_code=410, detail=detail)


class ExplicitParentInit(ParentWithStatus):
    def __init__(self) -> None:
        ParentWithStatus.__init__(self, detail="Explicit parent init")


class SkipsParentToFramework(ParentWithStatus):
    def __init__(self) -> None:
        HTTPException.__init__(self, status_code=401, detail="Skips the parent")


class TwoArgumentSuper(HTTPException):
    def __init__(self) -> None:
        super(TwoArgumentSuper, self).__init__(status_code=404, detail="Two-argument super")


class NotABaseInitCall(HTTPException):
    STATUS_CODE = 400
    DETAIL = "Attribute after a non-base call"

    def __init__(self) -> None:
        self.configure(status_code=500, detail="Not a base initializer")

    def configure(self, **options: object) -> None:
        self.options = options
