import asyncio

import anyio.to_thread
from fastapi import BackgroundTasks
from fastapi.concurrency import run_in_threadpool
from starlette.concurrency import run_in_threadpool as starlette_run

from app import sync_work
from app.sync_work import notify, render, resize


async def to_thread() -> bytes:
    return await asyncio.to_thread(render, 1)


async def fastapi_pool() -> bytes:
    return await run_in_threadpool(resize, 2)


async def starlette_pool() -> bytes:
    return await starlette_run(sync_work.render, 3)


async def anyio_pool() -> bytes:
    return await anyio.to_thread.run_sync(resize)


async def background(tasks: BackgroundTasks) -> None:
    tasks.add_task(notify, "done")


async def executor() -> bytes:
    loop = asyncio.get_running_loop()
    return await loop.run_in_executor(None, render, 1)


async def to_thread_lambda() -> bytes:
    return await asyncio.to_thread(lambda: resize(5000))


async def background_lambda(tasks: BackgroundTasks) -> None:
    tasks.add_task(lambda: notify(""))


def reference_only() -> list[object]:
    return [render, resize]
