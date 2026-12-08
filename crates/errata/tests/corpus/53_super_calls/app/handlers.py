import logging

from app.errors import BadRequest, Conflict, Gone, NotFound

logger = logging.getLogger(__name__)


class Handler:
    def handle(self) -> None:
        self.check()

    def check(self) -> None:
        raise NotFound()


class Audited(Handler):
    def handle(self) -> None:
        super().handle()
        logger.info("handled")

    def check(self) -> None:
        raise Conflict()


class Layered(Audited):
    def check(self) -> None:
        super().check()
        raise Gone()


class Base:
    def __init__(self, config: dict[str, str]) -> None:
        if not config:
            raise BadRequest()
        self.config = config


class Child(Base):
    def __init__(self, config: dict[str, str]) -> None:
        super().__init__(config)
        self.ready = True


def make_child() -> Child:
    return Child({})
