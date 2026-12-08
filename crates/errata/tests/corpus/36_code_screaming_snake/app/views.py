from fastapi import HTTPException

from app.errors import (
    APIKeyInvalid,
    Base,
    ChildOfExplicit,
    Error404,
    ExplicitWins,
    GONE,
    HTTPError,
    IPBlocked,
    KYCNotApproved,
    Legacy_Error,
    ListingNotFound,
    OAuthFailed,
    Proxy2FARequired,
    S3UploadFailed,
    Sha256Mismatch,
    UserIDMissing,
    V2Deprecated,
    X509Error,
)


def raise_00() -> None:
    raise OAuthFailed()


def raise_01() -> None:
    raise HTTPError()


def raise_02() -> None:
    raise Sha256Mismatch()


def raise_03() -> None:
    raise KYCNotApproved()


def raise_04() -> None:
    raise Proxy2FARequired()


def raise_05() -> None:
    raise S3UploadFailed()


def raise_06() -> None:
    raise IPBlocked()


def raise_07() -> None:
    raise UserIDMissing()


def raise_08() -> None:
    raise X509Error()


def raise_09() -> None:
    raise APIKeyInvalid()


def raise_10() -> None:
    raise V2Deprecated()


def raise_11() -> None:
    raise Error404()


def raise_12() -> None:
    raise GONE()


def raise_13() -> None:
    raise Legacy_Error()


def raise_14() -> None:
    raise ListingNotFound()


def raise_15() -> None:
    raise Base()


def raise_16() -> None:
    raise ExplicitWins()


def raise_17() -> None:
    raise ChildOfExplicit()


def inline() -> None:
    raise HTTPException(status_code=400, detail="Inline")
