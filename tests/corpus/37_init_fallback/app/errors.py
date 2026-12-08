from fastapi import HTTPException, status

from app import messages


class KeywordInit(HTTPException):
    def __init__(self) -> None:
        super().__init__(status_code=404, detail="Keyword init")


class PositionalInit(HTTPException):
    def __init__(self, resource: str = "listing") -> None:
        super().__init__(409, "Positional init")


class StatusFormInit(HTTPException):
    def __init__(self) -> None:
        super().__init__(status_code=status.HTTP_403_FORBIDDEN, detail=messages.FORBIDDEN)


class DynamicDetailInit(HTTPException):
    def __init__(self, name: str = "item") -> None:
        super().__init__(status_code=404, detail=f"{name} not found")


class StatusOnlyInit(HTTPException):
    def __init__(self) -> None:
        super().__init__(status_code=401)


class InitBeatsOwnAttr(HTTPException):
    DETAIL = "From attribute"

    def __init__(self) -> None:
        super().__init__(status_code=400, detail="From init")


class AttrWhenInitOmitsDetail(HTTPException):
    DETAIL = "From attribute"

    def __init__(self) -> None:
        super().__init__(status_code=400)


class InheritsInit(KeywordInit):
    pass


class Base(HTTPException):
    STATUS_CODE = 400
    DETAIL = "Base detail"


class InitBeatsAncestorAttr(Base):
    def __init__(self) -> None:
        super().__init__(status_code=409, detail="From init")


class OwnInitWithoutArguments(KeywordInit):
    def __init__(self, extra: str = "") -> None:
        self.extra = extra
        super().__init__()


class StatusLevel(HTTPException):
    def __init__(self, detail: str | None = None) -> None:
        super().__init__(status_code=status.HTTP_409_CONFLICT, detail=detail)


class DetailLevel(StatusLevel):
    def __init__(self) -> None:
        super().__init__(detail="Detail from the subclass")


class ChainEndsAttrs(KeywordInit):
    STATUS_CODE = 418
    DETAIL = "Attributes after the chain ends"

    def __init__(self) -> None:
        self.ready = True


class ChainEndsNoAttrs(KeywordInit):
    def __init__(self) -> None:
        self.ready = True


class SubclassAttrBelowInit(KeywordInit):
    STATUS_CODE = 410
    DETAIL = "Ignored: the inherited initializer passes constants"
