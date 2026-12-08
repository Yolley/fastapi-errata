import app.errors
import app.services.listing


def raise_conflict() -> None:
    raise app.errors.Conflict()


def call_listing() -> dict[str, int]:
    return app.services.listing.get_listing(1)
