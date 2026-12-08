from fastapi import HTTPException


class Base(HTTPException):
    STATUS_CODE = 400
    DETAIL = "Base detail"

    def __init__(self) -> None:
        super().__init__(status_code=self.STATUS_CODE, detail=self.DETAIL)


class OAuthFailed(Base):
    pass


class HTTPError(Base):
    pass


class Sha256Mismatch(Base):
    pass


class KYCNotApproved(Base):
    pass


class Proxy2FARequired(Base):
    pass


class S3UploadFailed(Base):
    pass


class IPBlocked(Base):
    pass


class UserIDMissing(Base):
    pass


class X509Error(Base):
    pass


class APIKeyInvalid(Base):
    pass


class V2Deprecated(Base):
    pass


class Error404(Base):
    pass


class GONE(Base):
    pass


class Legacy_Error(Base):
    pass


class ListingNotFound(Base):
    pass


class ExplicitWins(Base):
    CODE = "CUSTOM"


class ChildOfExplicit(ExplicitWins):
    pass
