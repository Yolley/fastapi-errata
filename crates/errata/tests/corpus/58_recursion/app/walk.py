from app.errors import BadRequest, Conflict, Gone, NotFound


def countdown(n: int) -> None:
    if n == 0:
        raise NotFound()
    countdown(n - 1)


def ping(n: int) -> None:
    if n > 3:
        raise Conflict()
    pong(n + 1)


def pong(n: int) -> None:
    if n > 5:
        raise Gone()
    ping(n + 1)


def p(n: int) -> None:
    if n < 0:
        raise BadRequest()
    q(n)


def q(n: int) -> None:
    r(n)


def r(n: int) -> None:
    if n > 10:
        raise Gone()
    try:
        p(n + 1)
    except BadRequest:
        return
