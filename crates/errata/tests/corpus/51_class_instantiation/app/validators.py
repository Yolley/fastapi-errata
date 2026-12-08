from pydantic import BaseModel

from app.errors import BadRequest, Conflict, Gone


class Validator:
    def __init__(self, payload: dict[str, str]) -> None:
        self.payload = payload
        self.check(payload)

    def check(self, payload: dict[str, str]) -> None:
        if not payload:
            raise BadRequest()


class StrictValidator(Validator):
    def check(self, payload: dict[str, str]) -> None:
        raise Conflict()


class NoInit:
    def run(self) -> None:
        raise Gone()


class Payload(BaseModel):
    name: str
