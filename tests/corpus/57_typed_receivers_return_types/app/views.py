from app.repo import Container, get_repo, get_repo_async


def chained_call() -> dict[str, str]:
    return get_repo().get()


def via_property(container: Container) -> dict[str, str]:
    return container.repo.get()


def via_method_return(container: Container) -> dict[str, str]:
    return container.make().get()


async def awaited() -> dict[str, str]:
    return (await get_repo_async()).get()


async def awaited_assignment() -> dict[str, str]:
    repo = await get_repo_async()
    return repo.get()


def assigned_call() -> dict[str, str]:
    repo = get_repo()
    return repo.get()


def property_access_only(container: Container) -> int:
    return container.broken


def via_cached_property(container: Container) -> dict[str, str]:
    return container.cached_repo.get()


def via_dotted_cached_property(container: Container) -> dict[str, str]:
    return container.dotted_cached_repo.get()


def cached_property_access_only(container: Container) -> int:
    return container.broken_cached


def assigned_method_call(container: Container) -> dict[str, str]:
    repo = container.make()
    return repo.get()
