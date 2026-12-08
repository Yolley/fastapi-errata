from fastapi import HTTPException

from app import messages
from app.messages import ALIAS_OF_CONSTANT, LISTING_GONE, ErrorCode, ErrorText

LIMIT = 10
LOCAL_MESSAGE = "Defined next to the class"


class Base(HTTPException):
    STATUS_CODE = 400
    DETAIL = "Base detail"

    def __init__(self) -> None:
        super().__init__(status_code=self.STATUS_CODE, detail=self.DETAIL)


class PlainLiteral(Base):
    DETAIL = "Plain literal"


class ImplicitConcat(Base):
    DETAIL = "Implicit " "concatenation"


class Parenthesised(Base):
    DETAIL = (
        "A long message that "
        "spans lines"
    )


class TripleQuoted(Base):
    DETAIL = """Triple quoted"""


class ModuleConst(Base):
    DETAIL = LISTING_GONE


class ModuleConstViaModule(Base):
    DETAIL = messages.LISTING_GONE


class LocalModuleConst(Base):
    DETAIL = LOCAL_MESSAGE


class ConstChain(Base):
    DETAIL = ALIAS_OF_CONSTANT


class ClassConst(Base):
    DETAIL = ErrorCode.MISSION_NOT_FOUND


class ClassConstParenthesised(Base):
    DETAIL = ErrorCode.WRAPPED


class StrEnumMember(Base):
    DETAIL = ErrorText.RATE_LIMITED


class FString(Base):
    DETAIL = f"Limit is {LIMIT}"


class Concatenated(Base):
    DETAIL = "Listing " + "gone"


class Formatted(Base):
    DETAIL = "{} gone".format("Listing")


class FromCall(Base):
    DETAIL = str(LIMIT)


class InheritedDetail(PlainLiteral):
    STATUS_CODE = 422


class NoDetail(HTTPException):
    STATUS_CODE = 404

    def __init__(self) -> None:
        super().__init__(status_code=self.STATUS_CODE)
