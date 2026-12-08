from app.errors import *


class ItemLocked(Conflict):
    DETAIL = "Item locked"
