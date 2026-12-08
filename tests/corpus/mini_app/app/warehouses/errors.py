from app.lib.errors import NotFound, ServiceUnavailable


class WarehouseDoesNotExist(NotFound):
    DETAIL = "Warehouse does not exist"


class WarehouseApiUnavailable(ServiceUnavailable):
    DETAIL = "Warehouse API unavailable"
