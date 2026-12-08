import app.errors as errs
import app.services.listing as listing_svc


def raise_gone() -> None:
    raise errs.Gone()


def call_listing() -> dict[str, int]:
    return listing_svc.get_listing(1)
