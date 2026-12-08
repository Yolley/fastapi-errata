from http import HTTPStatus

from fastapi import status

TEAPOT = 418
UNAVAILABLE = status.HTTP_503_SERVICE_UNAVAILABLE


class Codes:
    GONE = 410
    LOCKED = HTTPStatus.LOCKED
