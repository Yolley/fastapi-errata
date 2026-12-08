from app.clients import AsyncSession, Client, Session, default_client


def constructed() -> bytes:
    client = Client()
    return client.fetch()


def module_instance() -> bytes:
    return default_client.fetch()


def with_statement() -> list[str]:
    with Session() as session:
        return session.query()


async def async_with_statement() -> list[str]:
    async with AsyncSession() as session:
        return await session.query()


def reassigned_untyped(source: object) -> bytes:
    client = source
    return client.fetch()


class Service:
    def __init__(self, client: Client) -> None:
        self.client = client
        self.session = Session()

    def run(self) -> bytes:
        return self.client.fetch()

    def lookup(self) -> list[str]:
        return self.session.query()
