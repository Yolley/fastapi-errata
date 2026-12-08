from app.errors import NotFound


def get_item(item_id: int) -> dict[str, int]:
    if item_id < 0:
        raise NotFound()
    return {"id": item_id}


def list_items() -> list[dict[str, int]]:
    return [get_item(1), get_item(2)]
