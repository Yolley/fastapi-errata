from types import TracebackType

from app.errors import Conflict, Gone, NotFound


class Client:
    def fetch(self) -> bytes:
        raise Gone()


class Session:
    def __enter__(self) -> "Session":
        return self

    def __exit__(
        self,
        exc_type: type[BaseException] | None,
        exc: BaseException | None,
        tb: TracebackType | None,
    ) -> None:
        return None

    def query(self) -> list[str]:
        raise NotFound()


class AsyncSession:
    async def __aenter__(self) -> "AsyncSession":
        return self

    async def __aexit__(self, *exc_info: object) -> None:
        return None

    async def query(self) -> list[str]:
        raise Conflict()


default_client = Client()
