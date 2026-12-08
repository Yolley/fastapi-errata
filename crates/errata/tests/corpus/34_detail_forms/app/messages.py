from enum import StrEnum

LISTING_GONE = "Listing is gone"
ALIAS_OF_CONSTANT = LISTING_GONE


class ErrorCode:
    MISSION_NOT_FOUND = "Mission not found"
    WRAPPED = (
        "Wrapped "
        "message"
    )


class ErrorText(StrEnum):
    RATE_LIMITED = "Slow down"
