from fastapi import HTTPException


class BareClass(HTTPException):
    """A class error whose detail is never given stays null: the reason-phrase rule is for inline calls only."""

    STATUS_CODE = 404
