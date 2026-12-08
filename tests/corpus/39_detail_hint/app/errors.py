from fastapi import HTTPException, status

from app.messages import ErrorText


class ReasonAppending(HTTPException):
    STATUS_CODE = status.HTTP_402_PAYMENT_REQUIRED
    DETAIL = "Payment failed"

    def __init__(self, reason: str) -> None:
        super().__init__(status_code=self.STATUS_CODE, detail=f"{self.DETAIL}: {reason}")


class InheritsHint(ReasonAppending):
    pass


class OverridesHint(ReasonAppending):
    DETAIL = "Card declined"


class HintFromConstant(ReasonAppending):
    DETAIL = ErrorText.CARD_EXPIRED


class HintFromLowerCase(HTTPException):
    STATUS_CODE = 402
    detail = "Lower-case message"

    def __init__(self, reason: str) -> None:
        super().__init__(status_code=self.STATUS_CODE, detail=reason)


class DetailOrDefault(HTTPException):
    STATUS_CODE = 404
    DETAIL = "Not found"

    def __init__(self, detail: str | None = None) -> None:
        super().__init__(status_code=self.STATUS_CODE, detail=detail or self.DETAIL)


class ParamDefaultDetail(HTTPException):
    STATUS_CODE = 409
    DETAIL = "Conflict message"

    def __init__(self, detail: str = "Default argument") -> None:
        super().__init__(status_code=self.STATUS_CODE, detail=detail)


class ConstantDetailNoHint(HTTPException):
    STATUS_CODE = 400
    DETAIL = "Attribute message"

    def __init__(self) -> None:
        super().__init__(status_code=self.STATUS_CODE, detail="Constant from init")


class AttributeDetailNoHint(HTTPException):
    STATUS_CODE = 400
    DETAIL = "Plain attribute"


class NoAttributeNoHint(HTTPException):
    def __init__(self, reason: str) -> None:
        super().__init__(status_code=400, detail=reason)


class NonConstantAttributeNoHint(HTTPException):
    STATUS_CODE = 400
    DETAIL = "Prefix " + "suffix"

    def __init__(self, reason: str) -> None:
        super().__init__(status_code=self.STATUS_CODE, detail=f"{self.DETAIL}{reason}")


class ShadowedByFString(ReasonAppending):
    """The nearest DETAIL is not a constant; the base's constant is shadowed, so it is not the hint."""

    DETAIL = f"Payment failed ({ReasonAppending.STATUS_CODE})"
