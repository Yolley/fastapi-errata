from ..errors import BadRequest, Conflict


def shared_check() -> None:
    raise Conflict()


def common_check() -> None:
    raise BadRequest()
