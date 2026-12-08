import app.services
from app import NotFound
from app.errors import ListingMissing
from app.services import get_listing
from app.services import listing as listing_service


def via_top_level_reexport() -> None:
    raise NotFound()


def via_package_function() -> dict[str, int]:
    return get_listing(1)


def via_submodule_alias() -> dict[str, int]:
    return listing_service.get_listing(1)


def via_dotted_package() -> dict[str, int]:
    return app.services.get_listing(1)


def via_renamed_reexport() -> None:
    raise ListingMissing()
