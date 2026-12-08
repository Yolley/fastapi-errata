from app.errors import BadRequest, Conflict, Gone


class Factory:
    @classmethod
    def create(cls, raw: str) -> "Factory":
        cls.validate(raw)
        return cls()

    @classmethod
    def validate(cls, raw: str) -> None:
        if not raw:
            raise BadRequest()

    @staticmethod
    def parse(raw: str) -> int:
        if not raw.isdigit():
            raise Conflict()
        return int(raw)

    def load(self, raw: str) -> int:
        return self.parse(raw)


class StrictFactory(Factory):
    @classmethod
    def validate(cls, raw: str) -> None:
        raise Gone()
