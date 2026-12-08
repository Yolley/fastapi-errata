from pydantic import BaseModel, ConfigDict


class ListingIn(BaseModel):
    slug: str
    price: int


class ListingUpdate(BaseModel):
    price: int | None = None


class ListingOut(BaseModel):
    model_config = ConfigDict(from_attributes=True)

    id: int
    slug: str
    price: int
