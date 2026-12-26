"""Coordinates as numbers or expressions: sums and halves of sizes that
stay ryucad expressions when a ``Param`` is in them, and plain numbers
(sums, differences and halves only, exact on every platform) when not."""

from __future__ import annotations

from typing import Any, TypeAlias

from ._errors import NotSupported
from ._param import Expr, number

Coord: TypeAlias = "int | float | Expr"


def coord(v: Any, unit: str) -> Coord:
    """A size or position as a coordinate: a quantity string becomes an
    expression."""
    if isinstance(v, bool):
        raise NotSupported(f"{v!r} isn't a size")
    if isinstance(v, Expr):
        return v
    if isinstance(v, (int, float)):
        return tidy(v)
    if isinstance(v, str):
        return Expr(v.strip(), unit)
    raise NotSupported(f"{v!r} isn't a size: a number, a Param or an expression")


def tidy(v: int | float) -> int | float:
    """A float that is a whole number as an int, so ``100 / 2`` is ``50``."""
    if isinstance(v, float) and v.is_integer() and abs(v) < 2.0**53:
        return int(v)
    return v


def zero(v: Any) -> bool:
    return isinstance(v, (int, float)) and not isinstance(v, bool) and v == 0


def plus(a: Coord, b: Coord) -> Coord:
    if zero(a):
        return b
    if zero(b):
        return a
    if isinstance(a, Expr) or isinstance(b, Expr):
        return a + b
    return tidy(a + b)


def neg(a: Coord) -> Coord:
    if isinstance(a, Expr):
        return -a
    return tidy(-a) if not zero(a) else 0


def minus(a: Coord, b: Coord) -> Coord:
    if zero(b):
        return a
    if zero(a):
        return neg(b)
    if isinstance(a, Expr) or isinstance(b, Expr):
        return a - b
    return tidy(a - b)


def times(k: int | float, a: Coord) -> Coord:
    """``k * a``: ``k`` a number the layer chose (a half, a grid step)."""
    if zero(k) or zero(a):
        return 0
    if k == 1:
        return a
    if k == -1:
        return neg(a)
    if isinstance(a, Expr):
        return tidy(k) * a
    return tidy(k * a)


def half(a: Coord) -> Coord:
    if isinstance(a, Expr):
        return a / 2
    return tidy(a / 2)


def text(a: Coord, unit: str) -> str:
    """As a field holds it: an expression's text, a number with ``unit``."""
    if isinstance(a, Expr):
        return a.text
    return f"{number(tidy(a))} {unit}"
