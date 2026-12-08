from sqlalchemy.orm import Mapped, mapped_column

from app.lib.db import Base


class Listing(Base):
    __tablename__ = "listings"

    id: Mapped[int] = mapped_column(primary_key=True)
    slug: Mapped[str] = mapped_column(unique=True)
    owner_id: Mapped[int]
    price: Mapped[int]
    archived: Mapped[bool] = mapped_column(default=False)
