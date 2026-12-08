from fastapi import FastAPI

from app.warehouses.router import router as warehouses_router
from app.health import router as health_router
from app.listings.router import router as listings_router
from app.payouts.router import router as payouts_router
from app.users.router import router as users_router

app = FastAPI(title="Marketplace")
app.include_router(health_router)
app.include_router(listings_router, prefix="/v1")
app.include_router(users_router, prefix="/v1")
app.include_router(warehouses_router, prefix="/v1")
app.include_router(payouts_router, prefix="/v1")
