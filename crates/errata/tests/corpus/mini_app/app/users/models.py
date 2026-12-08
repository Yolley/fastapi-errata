from dataclasses import dataclass

from sqlalchemy.orm import Mapped, mapped_column

from app.lib.db import Base


@dataclass
class User:
    id: int
    email: str
    banned: bool = False
    kyc_approved: bool = False
    is_admin: bool = False


class UserRecord(Base):
    __tablename__ = "users"

    id: Mapped[int] = mapped_column(primary_key=True)
    email: Mapped[str] = mapped_column(unique=True)
