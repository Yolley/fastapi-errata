from app.errors import Conflict, Gone, NotFound


class Service:
    def run(self) -> None:
        raise NotFound()


class OtherService:
    def run(self) -> None:
        raise Conflict()


class ThirdService:
    def run(self) -> None:
        raise Gone()


def provide_service() -> Service:
    return Service()


def make_untyped():
    return Service()


def make_service_class():
    return Service
