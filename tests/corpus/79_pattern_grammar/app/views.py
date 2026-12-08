from fastapi import HTTPException

from app.errors import Conflict, Errors, ListingNotFound, Locked, NotFound, Stale, StillLocked, Überfällig


def status_exact() -> None:
    raise NotFound()  # errata: ignore[404]


def status_other() -> None:
    raise NotFound()  # errata: ignore[409]


def status_class_upper_x() -> None:
    raise Conflict()  # errata: ignore[4XX]


def status_class_mixed_x() -> None:
    raise Conflict()  # errata: ignore[4xX]


def status_class_other() -> None:
    raise Conflict()  # errata: ignore[5xx]


def status_low_bound() -> None:
    raise HTTPException(status_code=100, detail="Continue")  # errata: ignore[100]


def status_high_bound() -> None:
    raise HTTPException(status_code=599, detail="Edge")  # errata: ignore[599]


def status_inline() -> None:
    raise HTTPException(status_code=404, detail="Inline")  # errata: ignore[4xx]


def invalid_600() -> None:
    raise HTTPException(status_code=404, detail="Inline")  # errata: ignore[600, 404+]


def invalid_099() -> None:
    raise NotFound()  # errata: ignore[099]


def invalid_two_digits() -> None:
    raise NotFound()  # errata: ignore[40]


def invalid_four_digits() -> None:
    raise NotFound()  # errata: ignore[4040]


def invalid_6xx() -> None:
    raise NotFound()  # errata: ignore[6xx]


def invalid_0xx() -> None:
    raise NotFound()  # errata: ignore[0xx]


def invalid_40x() -> None:
    raise NotFound()  # errata: ignore[40x]


def invalid_4xxx() -> None:
    raise NotFound()  # errata: ignore[4xxx]


def invalid_status_class_plus() -> None:
    raise NotFound()  # errata: ignore[4xx+]


def invalid_status_plus() -> None:
    raise NotFound()  # errata: ignore[404+]


def invalid_status_space_plus() -> None:
    raise NotFound()  # errata: ignore[404 +]


def invalid_empty_brackets() -> None:
    raise NotFound()  # errata: ignore[]


def invalid_blank() -> None:
    raise NotFound()  # errata: ignore[   ]


def invalid_plus_only() -> None:
    raise NotFound()  # errata: ignore[+]


def invalid_double_plus() -> None:
    raise NotFound()  # errata: ignore[NotFound++]


def invalid_double_dot() -> None:
    raise NotFound()  # errata: ignore[app.errors..NotFound]


def invalid_a_dot_dot_b() -> None:
    raise NotFound()  # errata: ignore[a..b]


def invalid_leading_dot() -> None:
    raise NotFound()  # errata: ignore[.NotFound]


def invalid_trailing_colon() -> None:
    raise NotFound()  # errata: ignore[app.errors:]


def invalid_digit_start() -> None:
    raise NotFound()  # errata: ignore[1abc]


def invalid_hyphen() -> None:
    raise NotFound()  # errata: ignore[Not-Found]


def invalid_inner_space() -> None:
    raise NotFound()  # errata: ignore[Not Found]


def valid_and_empty(flag: bool) -> None:
    raise NotFound() if flag else Conflict()  # errata: ignore[NotFound, ]


def identifier_trimmed() -> None:
    raise NotFound()  # errata: ignore[  NotFound  ]


def identifier_no_subclasses() -> None:
    raise ListingNotFound()  # errata: ignore[NotFound]


def plus_matches_subclasses() -> None:
    raise ListingNotFound()  # errata: ignore[NotFound+]


def space_before_plus() -> None:
    raise ListingNotFound()  # errata: ignore[NotFound +]


def spaces_before_plus() -> None:
    raise ListingNotFound()  # errata: ignore[NotFound   +]


def unicode_identifier() -> None:
    raise Überfällig()  # errata: ignore[Überfällig]


def unicode_identifier_other() -> None:
    raise NotFound()  # errata: ignore[Überfällig]


def name_matches_class() -> None:
    raise Locked()  # errata: ignore[Locked]


def name_matches_code() -> None:
    raise Stale()  # errata: ignore[Locked]


def name_not_subclass() -> None:
    raise StillLocked()  # errata: ignore[Locked]


def plus_classes_only_not_code() -> None:
    raise Stale()  # errata: ignore[Locked+]


def plus_matches_subclass() -> None:
    raise StillLocked()  # errata: ignore[Locked+]


def derived_code() -> None:
    raise Locked()  # errata: ignore[LOCKED]


def derived_code_not_subclass() -> None:
    raise StillLocked()  # errata: ignore[LOCKED]


def code_with_plus_matches_no_class() -> None:
    raise Locked()  # errata: ignore[LOCKED+]


def inline_class_name() -> None:
    raise HTTPException(status_code=409, detail="Inline conflict")  # errata: ignore[Conflict]


def inline_code_like() -> None:
    raise HTTPException(status_code=409, detail="Inline conflict")  # errata: ignore[CONFLICT]


def inline_base_class_name() -> None:
    raise HTTPException(status_code=409, detail="Inline conflict")  # errata: ignore[HTTPException]


def base_class_name() -> None:
    raise NotFound()  # errata: ignore[HTTPException]


def base_class_name_plus() -> None:
    raise NotFound()  # errata: ignore[HTTPException+]


def project_base_plus() -> None:
    raise NotFound()  # errata: ignore[AppError+]


def project_base_without_plus() -> None:
    raise NotFound()  # errata: ignore[AppError]


def qualified_all_colons() -> None:
    raise NotFound()  # errata: ignore[app:errors:NotFound]


def qualified_colon_first() -> None:
    raise NotFound()  # errata: ignore[app:errors.NotFound]


def qualified_nested_colons() -> None:
    raise Errors.Nested()  # errata: ignore[app.errors:Errors:Nested]


def qualified_nested_dots() -> None:
    raise Errors.Nested()  # errata: ignore[app.errors.Errors.Nested]


def qualified_nested_name_only() -> None:
    raise Errors.Nested()  # errata: ignore[Nested]


def qualified_nested_missing_outer() -> None:
    raise Errors.Nested()  # errata: ignore[app.errors:Nested]


def qualified_partial_module() -> None:
    raise NotFound()  # errata: ignore[errors.NotFound]


def qualified_plus() -> None:
    raise ListingNotFound()  # errata: ignore[app.errors:NotFound+]


def qualified_plus_space() -> None:
    raise ListingNotFound()  # errata: ignore[app.errors.NotFound +]


def qualified_unicode() -> None:
    raise Überfällig()  # errata: ignore[app.errors:Überfällig]
