from fastapi import Depends, FastAPI, HTTPException, WebSocket
from starlette.requests import Request
from starlette.responses import PlainTextResponse
from starlette.types import Receive, Scope, Send

from sample_app.billing.router import router as billing_router
from sample_app.dependencies import admin_auth
from sample_app.errors import OAuthFailed
from sample_app.routers import admin, hidden, listings


def exchange_code(code: str) -> str:
    if code == "timeout":
        raise HTTPException(status_code=502, detail="Upstream timeout")
    if code == "bad":
        raise OAuthFailed()
    return "token"


async def oauth_callback(code: str, state: str | None = None) -> dict[str, str]:
    if state is None:
        raise HTTPException(status_code=400, detail="Missing state")
    return {"token": exchange_code(code)}


async def health(request: Request) -> PlainTextResponse:
    return PlainTextResponse("ok")


async def static_app(scope: Scope, receive: Receive, send: Send) -> None:
    await PlainTextResponse("static")(scope, receive, send)


def create_app() -> FastAPI:
    app = FastAPI(title="Sample", version="1.0.0")
    app.include_router(listings.router)
    app.include_router(admin.router, prefix="/admin", dependencies=[Depends(admin_auth)])
    app.include_router(hidden.router, prefix="/hidden", include_in_schema=False)
    app.include_router(billing_router)
    app.add_api_route("/oauth/callback", oauth_callback, methods=["GET"])
    app.add_route("/health", health)
    app.mount("/static", static_app)

    @app.websocket("/ws")
    async def socket(websocket: WebSocket) -> None:
        await websocket.close()

    return app
