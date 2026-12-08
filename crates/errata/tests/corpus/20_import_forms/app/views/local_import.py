def lazy() -> None:
    from app.errors import Gone

    raise Gone()


def lazy_module() -> dict[str, int]:
    import app.services.listing as svc

    return svc.get_listing(4)
