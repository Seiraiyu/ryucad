"""build123d's location contexts: ``Locations``, ``GridLocations``,
``PolarLocations`` and ``Pos``. Each pushes its points onto the open
builder (the sketch, inside ``BuildSketch``; else the part); nested ones
compose. A primitive repeats at each point, a sketch shape draws at each,
and a hole drills at each."""

from __future__ import annotations

from collections.abc import Sequence
from dataclasses import dataclass
from typing import Any

from ._context import current
from ._coords import Coord, coord, plus, tidy, times, zero
from ._enums import Align
from ._errors import NotSupported
from ._param import Expr, number
from ._select import Selection


@dataclass(frozen=True)
class Loc:
    """A location: a face it sits on (a ``query:``, at the face's centre)
    or none, an offset from that (or from the origin), and a turn about
    its z in degrees."""

    face: str | None = None
    x: Coord = 0
    y: Coord = 0
    z: Coord = 0
    angle: int | float = 0

    @property
    def at_origin(self) -> bool:
        return all(zero(c) for c in (self.x, self.y, self.z))


ORIGIN = Loc()


class Pos:
    """build123d's ``Pos(x, y, z)``: one point; ``with Pos(...)`` is
    ``with Locations(Pos(...))``."""

    def __init__(self, x: Any = 0, y: Any = 0, z: Any = 0) -> None:
        if isinstance(x, (tuple, list)):
            x, y, z = (*x, 0, 0, 0)[:3]
        self.xyz = (x, y, z)
        self._ctx: _Locations | None = None

    def __enter__(self) -> Pos:
        self._ctx = Locations(self)
        self._ctx.__enter__()
        return self

    def __exit__(self, *exc: object) -> None:
        assert self._ctx is not None
        self._ctx.__exit__(*exc)
        self._ctx = None

    def __repr__(self) -> str:
        return f"Pos{self.xyz!r}"


class _Locations:
    """A context of locations on the innermost open builder."""

    def __init__(self, locs: list[Loc]) -> None:
        self.locations = locs
        self._holder: Any = None

    def __enter__(self) -> _Locations:
        p = current(type(self).__name__)
        holder = p.sketch_open or p
        holder.location_stack.append(self.locations)
        self._holder = holder
        return self

    def __exit__(self, *exc: object) -> None:
        self._holder.location_stack.pop()
        self._holder = None


def _unit() -> str:
    return str(current("a location").unit)


def _point(v: Any, unit: str) -> Loc:
    if isinstance(v, Pos):
        v = v.xyz
    if isinstance(v, (Selection, str)):
        face = v.query() if isinstance(v, Selection) else v
        if not face.startswith("query:face") and isinstance(v, Selection):
            raise NotSupported(f"Locations({v!r}): a location on a face takes faces")
        return Loc(face=face)
    if isinstance(v, Sequence) and len(v) in (2, 3):
        c = [coord(a, unit) for a in v]
        return Loc(x=c[0], y=c[1], z=c[2] if len(c) == 3 else 0)
    raise NotSupported(
        f"Locations({v!r}): ryucad.build locates at points (x, y[, z]), Pos(...), or one "
        "face (a selection's .last or .first); rotated Locations aren't in it")


class Locations(_Locations):
    """build123d's ``Locations(*points_or_faces)``: points ``(x, y[, z])``
    or ``Pos``, or faces, each at the centre of its box (ryucad 54.B's
    ``face_origin: "centre"``; build123d's area centroid, the same point
    on a symmetric face)."""

    def __init__(self, *pts: Any) -> None:
        unit = _unit()
        if len(pts) == 1 and isinstance(pts[0], list):
            pts = tuple(pts[0])
        super().__init__([_point(v, unit) for v in pts])


def _centred(count: int, align: Align) -> list[int | float]:
    """Steps from the first point: centred on the origin, as build123d's."""
    if count < 1:
        raise NotSupported("a count is 1 or more")
    first = {Align.CENTER: -(count - 1) / 2, Align.MIN: 0,
             Align.MAX: -(count - 1)}.get(align)
    if first is None:
        raise NotSupported(f"align {align} for a grid: MIN, CENTER or MAX")
    return [tidy(first + i) for i in range(count)]


class GridLocations(_Locations):
    """build123d's ``GridLocations(x_spacing, y_spacing, x_count, y_count)``,
    centred, in its order (x outer, y inner)."""

    def __init__(self, x_spacing: Any, y_spacing: Any, x_count: int, y_count: int,
                 align: Any = (Align.CENTER, Align.CENTER)) -> None:
        unit = _unit()
        ax, ay = (align, align) if isinstance(align, Align) else tuple(align)
        sx, sy = coord(x_spacing, unit), coord(y_spacing, unit)
        super().__init__([Loc(x=times(i, sx), y=times(j, sy))
                          for i in _centred(x_count, ax) for j in _centred(y_count, ay)])


def _polar(r: Coord, deg: int | float, unit: str) -> tuple[Coord, Coord]:
    """A point at ``r`` and ``deg``: exact on the axes, else ryucad's
    ``cos`` and ``sin`` of the angle, never Python's."""
    quarter = deg % 360
    if quarter % 90 == 0:
        c, s = {0: (1, 0), 90: (0, 1), 180: (-1, 0), 270: (0, -1)}[int(quarter)]
        return times(c, r), times(s, r)
    rt = r.text if isinstance(r, Expr) else f"{number(r)} {unit}"
    a = number(tidy(deg))
    return Expr(f"({rt} * cos({a} deg))", unit), Expr(f"({rt} * sin({a} deg))", unit)


class PolarLocations(_Locations):
    """build123d's ``PolarLocations(radius, count, start_angle=0,
    angular_range=360, rotate=True, endpoint=False)``: points written as
    ryucad expressions in ``cos`` and ``sin`` (exact at multiples of 90°)."""

    def __init__(self, radius: Any, count: int, start_angle: int | float = 0,
                 angular_range: int | float = 360, rotate: bool = True,
                 endpoint: bool = False) -> None:
        unit = _unit()
        if count < 1:
            raise NotSupported("a count is 1 or more")
        for a in (start_angle, angular_range):
            if isinstance(a, bool) or not isinstance(a, (int, float)):
                raise NotSupported(
                    f"an angle of {a!r}: PolarLocations takes angles as numbers of degrees")
        r = coord(radius, unit)
        steps = count - 1 if endpoint and count > 1 else count
        step = angular_range / steps if steps else 0
        locs = []
        for i in range(count):
            deg = tidy(start_angle + i * step)
            x, y = _polar(r, deg, unit)
            locs.append(Loc(x=x, y=y, angle=deg if rotate else 0))
        super().__init__(locs)


def _compose(a: Loc, b: Loc) -> Loc:
    """``b`` within ``a``."""
    if b.face is not None:
        if a.face is not None or not a.at_origin:
            raise NotSupported("a face location inside another location: locate on the face "
                               "first, then points within it")
        return Loc(face=b.face, angle=b.angle)
    if not zero(a.angle) and not b.at_origin:
        q = a.angle % 360
        if q % 90 != 0:
            raise NotSupported("points inside a PolarLocations turned by a non-right angle: "
                               "write them as one PolarLocations")
        c, s = {0: (1, 0), 90: (0, 1), 180: (-1, 0), 270: (0, -1)}[int(q)]
        bx = plus(times(c, b.x), times(-s, b.y))
        by = plus(times(s, b.x), times(c, b.y))
        b = Loc(None, bx, by, b.z, b.angle)
    return Loc(a.face, plus(a.x, b.x), plus(a.y, b.y), plus(a.z, b.z), tidy(a.angle + b.angle))


def resolve(stack: list[list[Loc]]) -> list[Loc]:
    """Every location the stack makes, outer to inner: the origin with none."""
    acc = [ORIGIN]
    for level in stack:
        acc = [_compose(a, b) for a in acc for b in level]
    return acc
