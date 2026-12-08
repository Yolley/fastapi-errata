from sqlalchemy.orm import Mapped, mapped_column

from app.lib.db import Base


class Payout(Base):
    __tablename__ = "payouts"

    id: Mapped[int] = mapped_column(primary_key=True)
    amount: Mapped[int]
    digest: Mapped[bytes]
    approved: Mapped[bool] = mapped_column(default=False)
