import observability.decorators as obs
from fastapi import APIRouter
from observability.decorators import log_exceptions
from observability.decorators import log_exceptions as swallow
from observability.decorators import retry_on_failure

from app.calls import fails_all
from app.errors import NotFound
from app.lib import resilience
from app.lib.reexport import safe
from app.lib.resilience import passthrough, swallow_errors

router = APIRouter()


@retry_on_failure
def external_not_configured() -> None:
    fails_all(0)


@passthrough
def scanned_not_configured() -> None:
    fails_all(0)


@swallow_errors
def scanned_configured() -> None:
    fails_all(0)


@resilience.swallow_errors
def scanned_configured_via_module() -> None:
    fails_all(0)


@swallow
def aliased_import() -> None:
    fails_all(0)


@obs.log_exceptions(exception=NotFound)
def module_alias() -> None:
    fails_all(0)


@safe
def via_scanned_reexport() -> None:
    fails_all(0)


@router.get("/stacked-above")
@log_exceptions
async def stacked_below_route() -> None:
    fails_all(0)


@log_exceptions(exception=NotFound)
@retry_on_failure
def stacked_above_other() -> None:
    fails_all(0)


class Worker:
    @log_exceptions
    def run(self) -> None:
        fails_all(0)

    @staticmethod
    @log_exceptions(exception=NotFound)
    def static_run() -> None:
        fails_all(0)

    def calls_run(self) -> None:
        self.run()


def nested_definition() -> None:
    @log_exceptions
    def inner() -> None:
        fails_all(0)

    inner()
