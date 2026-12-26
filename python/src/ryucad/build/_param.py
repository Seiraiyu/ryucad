"""Parameters and expressions: ``Param("t", 12)`` declares the part
parameter ``t``, and arithmetic on it writes ryucad expression text, so
``t + 40`` is ``(t + 40 mm)`` and the part stays parametric."""

from __future__ import annotations

import math
import re
from typing import NoReturn, TypeAlias

from ._context import current
from ._errors import NotSupported, ParamInPython

LENGTH_UNITS = ("m", "cm", "mm", "um", "in", "ft")
_UNITS = (*LENGTH_UNITS, "deg", "rad")
_NAME = re.compile(r"^[a-z_][a-z0-9_]{0,62}$")
_QUANTITY = re.compile(r"^\s*[-+]?(\d+\.?\d*|\.\d+)([eE][-+]?\d+)?\s*([a-z]+)\s*$")

Number: TypeAlias = int | float
Value: TypeAlias = "int | float | str | Expr"


def number(x: Number) -> str:
    """A number as the script gave it: an int as itself, a float as its
    shortest round-trip form, the same on every platform."""
    if isinstance(x, bool) or not isinstance(x, (int, float)):
        raise TypeError(f"{x!r} isn't a number")
    if isinstance(x, float) and not math.isfinite(x):
        raise NotSupported(f"{x!r} isn't a size ryucad takes")
    return str(x) if isinstance(x, int) else repr(x)


def text(x: Value, unit: str | None) -> str:
    """A field's text: an expression's own, a string as given, a number
    with ``unit`` (``None``: a plain number)."""
    if isinstance(x, Expr):
        return x.text
    if isinstance(x, str):
        return x
    n = number(x)
    return f"{n} {unit}" if unit else n


def length(x: Value) -> str:
    """A length: a bare number in the builder's unit."""
    return text(x, current("a size").unit)


def angle(x: Value) -> str:
    """An angle: a bare number in degrees, as build123d's."""
    return text(x, "deg")


def _unit_of(s: str) -> str | None:
    m = _QUANTITY.match(s)
    return m.group(3) if m and m.group(3) in _UNITS else None


class Expr:
    """ryucad expression text. Arithmetic with numbers and other
    expressions builds more of it; a Python value of it is refused
    (:class:`ParamInPython`)."""

    __slots__ = ("text", "unit")
    __hash__ = None  # type: ignore[assignment]

    def __init__(self, text: str, unit: str | None) -> None:
        self.text = text
        self.unit = unit

    def _join(self, op: str, other: Value, *, keep: bool, reverse: bool = False,
              number_unit: bool = False) -> Expr:
        """``(self op other)``, or reversed. A bare number takes the
        expression's unit where ``number_unit`` (a sum); the result keeps
        the unit where ``keep`` and the other side doesn't change it."""
        if isinstance(other, bool) or not isinstance(other, (Expr, int, float, str)):
            raise TypeError(f"{other!r} isn't a number or a ryucad expression")
        side = text(other, self.unit if number_unit else None)
        left, right = (side, self.text) if reverse else (self.text, side)
        if isinstance(other, Expr):
            keep = keep and other.unit == self.unit
        return Expr(f"({left} {op} {right})", self.unit if keep else None)

    def __add__(self, o: Number | Expr) -> Expr:
        return self._join("+", o, keep=True, number_unit=True)

    def __radd__(self, o: Number | Expr) -> Expr:
        return self._join("+", o, keep=True, number_unit=True, reverse=True)

    def __sub__(self, o: Number | Expr) -> Expr:
        return self._join("-", o, keep=True, number_unit=True)

    def __rsub__(self, o: Number | Expr) -> Expr:
        return self._join("-", o, keep=True, number_unit=True, reverse=True)

    def __mul__(self, o: Number | Expr) -> Expr:
        return self._join("*", o, keep=not isinstance(o, (Expr, str)))

    def __rmul__(self, o: Number | Expr) -> Expr:
        return self._join("*", o, keep=not isinstance(o, (Expr, str)), reverse=True)

    def __truediv__(self, o: Number | Expr) -> Expr:
        return self._join("/", o, keep=not isinstance(o, (Expr, str)))

    def __rtruediv__(self, o: Number | Expr) -> Expr:
        return self._join("/", o, keep=False, reverse=True)

    def __pow__(self, o: Number | Expr) -> Expr:
        return self._join("^", o, keep=False)

    def __rpow__(self, o: Number | Expr) -> Expr:
        return self._join("^", o, keep=False, reverse=True)

    def __neg__(self) -> Expr:
        return Expr(f"(-{self.text})", self.unit)

    def __pos__(self) -> Expr:
        return self

    def __abs__(self) -> Expr:
        return Expr(f"abs({self.text})", self.unit)

    def _refuse(self, what: str) -> NoReturn:
        raise ParamInPython(
            f"{self.text} is a ryucad expression, so {what} would freeze the part at one "
            "value: keep it in the expression, or branch on Param.value (the number given)"
        )

    def __bool__(self) -> bool:
        self._refuse("a truth value of it")

    def __float__(self) -> float:
        self._refuse("float() of it")

    def __int__(self) -> int:
        self._refuse("int() of it")

    def __round__(self, n: int | None = None) -> int:
        self._refuse("round() of it")

    def __eq__(self, o: object) -> bool:
        self._refuse("comparing it")

    def __ne__(self, o: object) -> bool:
        self._refuse("comparing it")

    def __lt__(self, o: object) -> bool:
        self._refuse("comparing it")

    def __le__(self, o: object) -> bool:
        self._refuse("comparing it")

    def __gt__(self, o: object) -> bool:
        self._refuse("comparing it")

    def __ge__(self, o: object) -> bool:
        self._refuse("comparing it")

    def __str__(self) -> str:
        return self.text

    def __repr__(self) -> str:
        return f"Expr({self.text!r})"


class Param(Expr):
    """``Param(name, value)``: the part parameter ``name``, its value a
    number in the builder's unit (``unit=`` another) or a quantity string
    as given (``"30 deg"``). ``value`` is the value given, for a script
    that must branch in Python."""

    __slots__ = ("name", "value")

    def __init__(self, name: str, value: Value, unit: str | None = None) -> None:
        builder = current("Param")
        if not _NAME.match(name):
            raise NotSupported(
                f"parameter name {name!r} must be lowercase letters, digits and _, "
                "not starting with a digit, at most 63 long"
            )
        if unit is not None and unit not in _UNITS:
            raise NotSupported(f"unit {unit!r} isn't one ryucad has: {', '.join(_UNITS)}")
        if isinstance(value, str):
            written, own = value, _unit_of(value)
        elif isinstance(value, Expr):
            written, own = value.text, value.unit
        else:
            own = unit or builder.unit
            written = text(value, own)
        builder.declare_param(name, written)
        super().__init__(name, own)
        self.name = name
        self.value = value

    def __repr__(self) -> str:
        return f"Param({self.name!r}, {self.value!r})"
