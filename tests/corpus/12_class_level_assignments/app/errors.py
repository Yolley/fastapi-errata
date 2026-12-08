from fastapi import HTTPException


class Base(HTTPException):
    STATUS_CODE = 400
    DETAIL = "Base detail"

    def __init__(self) -> None:
        super().__init__(status_code=self.STATUS_CODE, detail=self.DETAIL)


class AnnotatedOnly(Base):
    STATUS_CODE: int
    DETAIL: str


class AnnotatedValue(Base):
    STATUS_CODE: int = 422
    DETAIL: str = "Annotated value"


class TupleAssigned(Base):
    STATUS_CODE, DETAIL = 409, "Tuple"
