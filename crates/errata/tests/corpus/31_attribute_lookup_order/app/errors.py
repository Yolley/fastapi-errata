from fastapi import HTTPException


class Root(HTTPException):
    STATUS_CODE = 500
    DETAIL = "Root detail"

    def __init__(self) -> None:
        super().__init__(status_code=self.STATUS_CODE, detail=self.DETAIL)


class Left(Root):
    pass


class Right(Root):
    STATUS_CODE = 409
    DETAIL = "Right detail"


class Diamond(Left, Right):
    """Depth first: Left, then Root (which binds), before Right."""


class RightFirst(Right, Left):
    pass


class CodeMixin:
    CODE = "MIXED"
    DETAIL = "Mixin detail"


class MixinLeft(CodeMixin, Right):
    pass


class MixinRight(Right, CodeMixin):
    pass


class LowerOnly(HTTPException):
    status_code = 404
    detail = "Lower-case attributes"


class MixedCase(Root):
    status_code = 404
    detail = "Lower-case on the subclass"


class AttrOnlyRoot(HTTPException):
    STATUS_CODE = 500
    DETAIL = "Attribute root"


class AttrOnlyMixedCase(AttrOnlyRoot):
    """No initializer anywhere: status-attrs order decides, STATUS_CODE on the base beats status_code here."""

    status_code = 404
    detail = "Lower-case on the subclass"
