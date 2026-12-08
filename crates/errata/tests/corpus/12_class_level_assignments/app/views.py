from app.errors import AnnotatedOnly, AnnotatedValue, TupleAssigned


def annotated_only() -> None:
    raise AnnotatedOnly()


def annotated_value() -> None:
    raise AnnotatedValue()


def tuple_assigned() -> None:
    raise TupleAssigned()
