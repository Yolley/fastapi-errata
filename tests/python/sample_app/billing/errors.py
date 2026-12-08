"""A second error module whose class name clashes with `sample_app.errors.NotFound`."""

from sample_app.errors import DetailedHTTPException


class NotFound(DetailedHTTPException):
    STATUS_CODE = 404
    DETAIL = "Invoice not found"
