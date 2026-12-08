"""Admin routes: included by the app under `/admin` with an include-level auth dependency."""

from fastapi import APIRouter, Depends, HTTPException

from sample_app.dependencies import provide_listing
from sample_app.errors import NotFound

reports = APIRouter(prefix="/reports")


@reports.get("/{report_id}")
async def get_report(report_id: int) -> dict[str, int]:
    if report_id == 0:
        raise HTTPException(status_code=404, detail="Report not found")
    if report_id < 0:
        raise HTTPException(status_code=422, detail=f"Report {report_id} is not ready")
    return {"id": report_id}


router = APIRouter()


@router.get("/users/{user_id}")
async def get_user(user_id: int) -> dict[str, int]:
    if user_id != 1:
        raise NotFound()
    return {"id": user_id}


@router.delete("/listings/{listing_id}")
async def delete_listing(listing: dict[str, object] = Depends(provide_listing)) -> None:
    return None


# Included last: classic FastAPI copies the routes that exist at inclusion time.
router.include_router(reports, prefix="/v1")
