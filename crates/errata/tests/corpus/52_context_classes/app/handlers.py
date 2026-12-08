from app.base import Pipeline
from app.errors import Conflict, Gone


class Strict(Pipeline):
    def step(self) -> None:
        raise Conflict()


class Inherits(Pipeline):
    pass


class Grandchild(Strict):
    def prepare(self) -> None:
        raise Gone()
