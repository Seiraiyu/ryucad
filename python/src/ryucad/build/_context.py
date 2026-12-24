"""The builder a call is made in: one per context (thread or task)."""

from __future__ import annotations

from contextvars import ContextVar
from typing import Any

from ._errors import NotSupported

_current: ContextVar[Any] = ContextVar("ryucad_build_part", default=None)


def current(what: str) -> Any:
    """The open ``BuildPart``; ``NotSupported`` outside one, as build123d's
    builder calls need their builder."""
    builder = _current.get()
    if builder is None:
        raise NotSupported(
            f"{what} is called inside `with BuildPart(...) as p:`; ryucad.build has "
            "build123d's builder mode only (not its algebra mode, nor CadQuery's chains)"
        )
    return builder


def active() -> Any:
    """The open ``BuildPart``, or ``None``."""
    return _current.get()
