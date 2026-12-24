"""build123d's enums, by their names, as far as ryucad means the same."""

from __future__ import annotations

from enum import Enum
from typing import ClassVar

from ._errors import NotExpressible


class Align(Enum):
    """Where a primitive's extent sits on its origin, per axis."""

    MIN = "min"
    CENTER = "center"
    MAX = "max"
    NONE = "none"


class Mode(Enum):
    """How a call's solid combines with the part."""

    ADD = "add"
    SUBTRACT = "subtract"
    INTERSECT = "intersect"
    PRIVATE = "private"
    REPLACE = "replace"


class Select(Enum):
    """``p.edges(Select.LAST)``: only what the last feature made."""

    ALL = "all"
    LAST = "last"


_AXES = {(1, 0, 0): "x", (0, 1, 0): "y", (0, 0, 1): "z"}


def _axis_letter(direction: tuple[float, float, float]) -> tuple[str, int]:
    for unit, letter in _AXES.items():
        if tuple(direction) == unit:
            return letter, 1
        if tuple(-c for c in direction) == unit:
            return letter, -1
    raise NotExpressible(
        f"a direction of {direction} isn't along x, y or z: ryucad queries take "
        "any direction as where(normal=[a, b, c]) or where(axis=[a, b, c])"
    )


class Axis:
    """An axis by its direction: ``Axis.X``, ``Axis.Y``, ``Axis.Z``, or
    ``Axis(origin, direction)`` along one of them (the origin isn't used
    by selectors, which read directions only)."""

    X: ClassVar[Axis]
    Y: ClassVar[Axis]
    Z: ClassVar[Axis]

    def __init__(self, origin: tuple[float, float, float] = (0, 0, 0),
                 direction: tuple[float, float, float] = (0, 0, 1)) -> None:
        self.origin = tuple(origin)
        self.letter, self.sign = _axis_letter(direction)

    def __eq__(self, other: object) -> bool:
        return (isinstance(other, Axis) and (self.letter, self.sign) == (other.letter, other.sign))

    def __hash__(self) -> int:
        return hash((self.letter, self.sign))

    def __repr__(self) -> str:
        return f"Axis.{self.letter.upper()}" if self.sign > 0 else f"-Axis.{self.letter.upper()}"


Axis.X = Axis(direction=(1, 0, 0))
Axis.Y = Axis(direction=(0, 1, 0))
Axis.Z = Axis(direction=(0, 0, 1))


class Plane:
    """A plane by its normal, build123d's named ones: ``Plane.XY`` (+z),
    ``Plane.XZ`` (-y), ``Plane.YZ`` (+x), and ``YX``, ``ZX``, ``ZY``
    (their reverses). ``reverse()`` flips it."""

    XY: ClassVar[Plane]
    YX: ClassVar[Plane]
    XZ: ClassVar[Plane]
    ZX: ClassVar[Plane]
    YZ: ClassVar[Plane]
    ZY: ClassVar[Plane]

    def __init__(self, name: str, normal: tuple[int, int, int]) -> None:
        self.name = name
        self.normal = normal
        self.letter, self.sign = _axis_letter(normal)

    def reverse(self) -> Plane:
        n = self.normal
        return Plane(f"{self.name}.reverse()", (-n[0], -n[1], -n[2]))

    def __eq__(self, other: object) -> bool:
        return isinstance(other, Plane) and self.normal == other.normal

    def __hash__(self) -> int:
        return hash(self.normal)

    def __repr__(self) -> str:
        return f"Plane.{self.name}"


Plane.XY = Plane("XY", (0, 0, 1))
Plane.YX = Plane("YX", (0, 0, -1))
Plane.XZ = Plane("XZ", (0, -1, 0))
Plane.ZX = Plane("ZX", (0, 1, 0))
Plane.YZ = Plane("YZ", (1, 0, 0))
Plane.ZY = Plane("ZY", (-1, 0, 0))


class GeomType(Enum):
    """build123d's geometry types. ``query`` is inspect's type name, and
    ``kind`` whether it is an edge's or a face's; ``None`` for a type
    ryucad's queries can't name."""

    LINE = "line"
    CIRCLE = "circle"
    ELLIPSE = "ellipse"
    HYPERBOLA = "hyperbola"
    PARABOLA = "parabola"
    BEZIER = "bezier"
    BSPLINE = "bspline"
    OFFSET = "offset"
    PLANE = "plane"
    CYLINDER = "cylinder"
    CONE = "cone"
    SPHERE = "sphere"
    TORUS = "torus"
    EXTRUSION = "extrusion"
    REVOLUTION = "revolution"
    OTHER = "other"

    @property
    def query(self) -> str | None:
        return _GEOM_QUERY.get(self.value)

    @property
    def kind(self) -> str | None:
        if self.value in ("line", "circle", "ellipse"):
            return "edge"
        if self.value in ("plane", "cylinder", "cone", "sphere", "torus"):
            return "face"
        return None


_GEOM_QUERY = {
    "line": "line", "circle": "circle", "ellipse": "ellipse", "bspline": "nurbs",
    "plane": "plane", "cylinder": "cylinder", "cone": "cone", "sphere": "sphere",
    "torus": "torus",
}
