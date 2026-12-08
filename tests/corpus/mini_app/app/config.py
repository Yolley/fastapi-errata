from pydantic_settings import BaseSettings


class Settings(BaseSettings):
    environment: str = "local"
    database_url: str = "postgresql+asyncpg://localhost/marketplace"
    redis_url: str = "redis://localhost:6379/0"
    warehouse_api_url: str = "http://warehouses.internal"
    rates_api_url: str = "http://rates.internal"
    payout_webhook_url: str = ""
    kms_key_id: str = "alias/payouts"


settings = Settings()
