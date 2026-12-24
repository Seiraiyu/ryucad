"""``BuildSketch`` and its shapes, ``extrude`` and ``revolve``.

A sketch is one ryucad ``sketch`` feature carrying its ops. Every point is
placed by ``distance_x`` and ``distance_y`` dimensions from a fixed origin
point ``o``, their values numbers or expressions, so a sketch is fully
constrained and a ``Param`` reaches every size; arcs' centres are left free
with their radii held (the ``ryucad-python`` skill's rounded pocket). The
next ``extrude`` or ``revolve`` takes the sketch, as build123d's take the
pending one."""

from __future__ import annotations

from collections.abc import Sequence
from typing import Any

from ._context import current
from ._coords import Coord, coord, half, minus, neg, plus, text, times, zero
from ._enums import Align, Axis, Mode, Plane
from ._errors import NotSupported
from ._locations import Loc, resolve
from ._param import Expr
from ._param import angle as _angle
from ._param import length as _length
from ._select import Selection, Sorted
from ._solids import combine

_TOP = "query:face type=plane normal=+z z=max one"


def _op(kind: str, eid: str, **fields: Any) -> dict[str, Any]:
    return {"op": "add", "type": kind, "id": eid, **fields}


def _face_query(v: Any) -> str:
    if isinstance(v, Sorted):
        raise NotSupported("a sorted selection itself isn't a face: take .last or .first")
    if isinstance(v, Selection):
        return v.query()
    return str(v)


def _plane_fields(plane: Plane, unit: str) -> dict[str, Any]:
    """An origin plane, or its exact placement."""
    if plane.normal == (0, 0, 1) and plane.x_dir == (1, 0, 0) and \
            all(zero(c) for c in plane.origin):
        return {"plane": "xy"}
    return {"placement": {"origin": [text(coord(c, unit), unit) for c in plane.origin],
                          "z": list(plane.normal), "x": list(plane.x_dir)}}


def add_point(ops: list[dict[str, Any]], unit: str, eid: str, x: Coord, y: Coord, *,
              held: bool = True) -> str:
    """A point at ``(x, y)`` added to ``ops``; ``held``: dimensioned there
    from the sketch's origin ``o``."""
    at = [text(x, unit), text(y, unit)]
    ops.append(_op("point", eid, at=at))
    if held:
        ops.append(_op("distance_x", f"{eid}-x", a="o", b=eid, value=at[0]))
        ops.append(_op("distance_y", f"{eid}-y", a="o", b=eid, value=at[1]))
    return eid


class BuildSketch:
    """build123d's ``BuildSketch(workplane)``: on ``Plane.XY`` (the
    default), another ``Plane`` (``.offset(d)`` too), or one face (a
    selection's ``.last`` or ``.first``), its origin at the face's
    centre. A ``BuildSketch`` with no workplane inside ``Locations(face)``
    lies on that face."""

    def __init__(self, *workplanes: Any, mode: Mode = Mode.ADD,
                 label: str | None = None) -> None:
        if mode is not Mode.ADD:
            raise NotSupported(f"BuildSketch(mode={mode}): the solid's mode goes on extrude "
                               "or revolve")
        self.workplanes = workplanes
        self.label = label
        self.plane: Plane | None = None
        self.face: str | None = None
        self.ops: list[dict[str, Any]] = []
        self.location_stack: list[list[Loc]] = []
        self.shapes = 0
        self._counts: dict[str, int] = {}
        self._p: Any = None

    def __enter__(self) -> BuildSketch:
        p = current("BuildSketch")
        if p.sketch_open is not None:
            raise NotSupported("a BuildSketch inside another: close the first")
        if p.pending is not None:
            raise NotSupported(
                f"sketch {p.pending['id']} isn't used yet: extrude or revolve it before the "
                "next BuildSketch")
        self.unit = p.unit
        self._where(p)
        self.id = p.next_id("sketch", self.label)
        zero_mm = f"0 {self.unit}"
        self.ops = [_op("point", "o", at=[zero_mm, zero_mm]), _op("fix", "o-fix", a="o")]
        self._p = p
        p.sketch_open = self
        return self

    def _where(self, p: Any) -> None:
        if len(self.workplanes) > 1:
            raise NotSupported("BuildSketch on several workplanes: one sketch per workplane")
        if self.workplanes:
            w = self.workplanes[0]
            if isinstance(w, Plane):
                self.plane = w
            elif isinstance(w, (Selection, Sorted, str)):
                self.face = _face_query(w)
            else:
                raise NotSupported(f"BuildSketch({w!r}): a Plane or one face")
            return
        locs = resolve(p.location_stack)
        if len(locs) == 1 and locs[0].face is not None and locs[0].at_origin:
            self.face = locs[0].face
        elif len(locs) == 1 and locs[0] == Loc():
            self.plane = Plane.XY
        else:
            raise NotSupported("BuildSketch inside part Locations: pass its workplane "
                               "(Plane.XY.offset(d), or a face), one sketch each")

    def __exit__(self, exc_type: object, exc: object, tb: object) -> None:
        p = self._p
        p.sketch_open = None
        self._p = None
        if exc_type is not None:
            return
        if self.shapes == 0:
            raise NotSupported(f"sketch {self.id} has no shapes: draw a Rectangle, Circle, ...")
        feature: dict[str, Any] = {"id": self.id, "type": "sketch"}
        if self.face is not None:
            feature.update({"face": self.face, "face_origin": "centre"})
        else:
            assert self.plane is not None
            feature.update(_plane_fields(self.plane, self.unit))
        feature["ops"] = self.ops
        p.append(feature)
        p.pending = feature
        p.pending_plane = self.plane

    # What shapes call.

    def name(self, kind: str) -> str:
        n = self._counts.get(kind, 0) + 1
        self._counts[kind] = n
        return f"{kind}{n}"

    def point(self, eid: str, x: Coord, y: Coord, *, held: bool = True) -> str:
        """A point at ``(x, y)``; ``held``: dimensioned there from ``o``."""
        return add_point(self.ops, self.unit, eid, x, y, held=held)

    def locations(self) -> list[Loc]:
        locs = resolve(self.location_stack)
        for loc in locs:
            if loc.face is not None or not zero(loc.z):
                raise NotSupported("a location in a sketch is a point (x, y) of the sketch")
        return locs


def _open(what: str) -> BuildSketch:
    p = current(what)
    s = p.sketch_open
    if s is None:
        raise NotSupported(f"{what} is drawn inside `with BuildSketch(...):`")
    return s  # type: ignore[no-any-return]


def _mode(mode: Mode, what: str) -> None:
    if mode not in (Mode.ADD, Mode.SUBTRACT):
        raise NotSupported(f"{what}(mode={mode}): a sketch adds shapes, or subtracts one "
                           "inside another (an inner loop)")


def _quarters(deg: Any) -> int:
    if isinstance(deg, bool) or not isinstance(deg, (int, float)) or deg % 90 != 0:
        raise NotSupported(f"a rotation of {deg!r} degrees: sketch shapes turn by multiples of "
                           "90 only (exact directions)")
    return int(deg // 90) % 4


def _turned(x: Coord, y: Coord, quarters: int) -> tuple[Coord, Coord]:
    for _ in range(quarters):
        x, y = neg(y), x
    return x, y


def _shift(size: Coord, a: Align) -> Coord:
    """Where the middle sits from the origin for ``a``."""
    if a is Align.CENTER or a is Align.NONE:
        return 0
    if a is Align.MIN:
        return half(size)
    if a is Align.MAX:
        return neg(half(size))
    raise NotSupported(f"align {a!r}")


def _aligns(align: Any) -> tuple[Align, Align]:
    if align is None:
        return Align.NONE, Align.NONE
    if isinstance(align, Align):
        return align, align
    two = tuple(align)
    if len(two) != 2 or not all(isinstance(a, Align) for a in two):
        raise NotSupported("a sketch shape's align takes one Align or two")
    return two[0], two[1]


def _place(s: BuildSketch, local: list[tuple[Coord, Coord]], rotation: Any,
           loc: Loc) -> list[tuple[Coord, Coord]]:
    q = (_quarters(rotation) + _quarters(loc.angle)) % 4
    out = []
    for x, y in local:
        tx, ty = _turned(x, y, q)
        out.append((plus(loc.x, tx), plus(loc.y, ty)))
    return out


def _loop(s: BuildSketch, base: str, pts: list[tuple[Coord, Coord]]) -> None:
    ids = [s.point(f"{base}-p{i}", x, y) for i, (x, y) in enumerate(pts, 1)]
    for i, a in enumerate(ids):
        s.ops.append(_op("line", f"{base}-l{i + 1}", start=a, end=ids[(i + 1) % len(ids)]))


def Rectangle(width: Any, height: Any, rotation: Any = 0,
              align: Any = (Align.CENTER, Align.CENTER), mode: Mode = Mode.ADD) -> None:
    """build123d's ``Rectangle(width, height)``: centred by default."""
    s = _open("Rectangle")
    _mode(mode, "Rectangle")
    w, h = coord(width, s.unit), coord(height, s.unit)
    ax, ay = _aligns(align)
    cx, cy = _shift(w, ax), _shift(h, ay)
    a, b = half(w), half(h)
    corners = [(minus(cx, a), minus(cy, b)), (plus(cx, a), minus(cy, b)),
               (plus(cx, a), plus(cy, b)), (minus(cx, a), plus(cy, b))]
    for loc in s.locations():
        _loop(s, s.name("rect"), _place(s, corners, rotation, loc))
        s.shapes += 1


def RectangleRounded(width: Any, height: Any, radius: Any, rotation: Any = 0,
                     align: Any = (Align.CENTER, Align.CENTER),
                     mode: Mode = Mode.ADD) -> None:
    """build123d's ``RectangleRounded(width, height, radius)``: its eight
    tangent points held, each arc's centre free and its radius held."""
    s = _open("RectangleRounded")
    _mode(mode, "RectangleRounded")
    w, h, r = coord(width, s.unit), coord(height, s.unit), coord(radius, s.unit)
    ax, ay = _aligns(align)
    cx, cy = _shift(w, ax), _shift(h, ay)
    a, b = half(w), half(h)
    left, right, low, high = minus(cx, a), plus(cx, a), minus(cy, b), plus(cy, b)
    ends = [(plus(left, r), low), (minus(right, r), low), (right, plus(low, r)),
            (right, minus(high, r)), (minus(right, r), high), (plus(left, r), high),
            (left, minus(high, r)), (left, plus(low, r))]
    centres = [(minus(right, r), plus(low, r)), (minus(right, r), minus(high, r)),
               (plus(left, r), minus(high, r)), (plus(left, r), plus(low, r))]
    rt = text(r, s.unit)
    for loc in s.locations():
        base = s.name("rrect")
        pe = _place(s, ends, rotation, loc)
        pc = _place(s, centres, rotation, loc)
        ids = [s.point(f"{base}-p{i}", x, y) for i, (x, y) in enumerate(pe, 1)]
        cids = [s.point(f"{base}-c{i}", x, y, held=False) for i, (x, y) in enumerate(pc, 1)]
        for i in range(4):
            s.ops.append(_op("line", f"{base}-l{i + 1}", start=ids[2 * i], end=ids[2 * i + 1]))
            arc = f"{base}-a{i + 1}"
            s.ops.append(_op("arc", arc, center=cids[i], start=ids[2 * i + 1],
                             end=ids[(2 * i + 2) % 8]))
            s.ops.append(_op("radius", f"{arc}-r", a=arc, value=rt))
        s.shapes += 1


def Circle(radius: Any, align: Any = (Align.CENTER, Align.CENTER),
           mode: Mode = Mode.ADD) -> None:
    """build123d's ``Circle(radius)``: centred by default."""
    s = _open("Circle")
    _mode(mode, "Circle")
    r = coord(radius, s.unit)
    ax, ay = _aligns(align)
    d = times(2, r)
    cx, cy = _shift(d, ax), _shift(d, ay)
    rt = text(r, s.unit)
    for loc in s.locations():
        base = s.name("circle")
        # A turn (a PolarLocations' rotate) can't change a centred circle.
        if zero(cx) and zero(cy):
            loc = Loc(loc.face, loc.x, loc.y, loc.z, 0)
        (x, y), = _place(s, [(cx, cy)], 0, loc)
        c = s.point(f"{base}-c", x, y)
        s.ops.append(_op("circle", base, center=c, r=rt))
        s.ops.append(_op("radius", f"{base}-r", a=base, value=rt))
        s.shapes += 1


def _points(pts: Sequence[Any], unit: str) -> list[tuple[Coord, Coord]]:
    if len(pts) == 1 and isinstance(pts[0], list):
        pts = pts[0]
    out = []
    for p in pts:
        if not isinstance(p, (tuple, list)) or len(p) != 2:
            raise NotSupported(f"{p!r} isn't a point (x, y) of a sketch")
        out.append((coord(p[0], unit), coord(p[1], unit)))
    if len(out) < 3:
        raise NotSupported("a polygon has three points or more")
    return out


def Polygon(*pts: Any, rotation: Any = 0, align: Any = (Align.CENTER, Align.CENTER),
            mode: Mode = Mode.ADD) -> None:
    """build123d's ``Polygon(*pts)``: centred on its box by default (numbers
    only; ``align=None`` keeps the points where they are)."""
    s = _open("Polygon")
    _mode(mode, "Polygon")
    local = _points(pts, s.unit)
    ax, ay = _aligns(align)
    if (ax, ay) != (Align.NONE, Align.NONE):
        if any(isinstance(c, Expr) for xy in local for c in xy):
            raise NotSupported("a Polygon with expressions in its points is placed where they "
                               "are: pass align=None")
        dx = _box_shift([float(x) for x, _ in local], ax)
        dy = _box_shift([float(y) for _, y in local], ay)
        local = [(plus(x, dx), plus(y, dy)) for x, y in local]
    for loc in s.locations():
        _loop(s, s.name("poly"), _place(s, local, rotation, loc))
        s.shapes += 1


def _box_shift(vs: list[float], a: Align) -> Coord:
    lo, hi = min(vs), max(vs)
    if a is Align.NONE:
        return 0
    if a is Align.MIN:
        return neg(lo)
    if a is Align.MAX:
        return neg(hi)
    return neg(half(plus(lo, hi)))


def Polyline(*pts: Any, close: bool = False, mode: Mode = Mode.ADD) -> None:
    """A closed polyline in a sketch: the points as given (build123d's is a
    ``BuildLine`` object; here it must close)."""
    if not close:
        raise NotSupported("an open Polyline: ryucad.build draws closed loops in a sketch; "
                           "pass close=True, or use Polygon")
    Polygon(*pts, align=None, mode=mode)


# Solids from the sketch.


def _pending(what: str) -> tuple[Any, dict[str, Any]]:
    p = current(what)
    if p.sketch_open is not None:
        raise NotSupported(f"{what} inside BuildSketch: call it after the sketch's block")
    if p.pending is None:
        raise NotSupported(f"{what} with no sketch: draw one with `with BuildSketch(...):` "
                           "first")
    return p, p.pending


def extrude(to_extrude: Any = None, amount: Any = None, dir: Any = None, until: Any = None,
            target: Any = None, both: bool = False, taper: Any = 0, clean: bool = True,
            mode: Mode = Mode.ADD, *, label: str | None = None) -> dict[str, Any]:
    """build123d's ``extrude(amount=, both=, mode=)`` of the pending sketch,
    along its normal (a negative amount the other way)."""
    p, sketch = _pending("extrude")
    if to_extrude is not None:
        raise NotSupported("extrude(to_extrude): ryucad.build extrudes the sketch just drawn")
    if until is not None or target is not None:
        raise NotSupported("extrude(until=...): write an up_to extent with "
                           "p.add({'type': 'extrude', 'extent': {'type': 'up_to', ...}})")
    if dir is not None:
        raise NotSupported("extrude(dir=...): ryucad extrudes along the sketch's normal; "
                           "sketch on a plane facing the way you want")
    if not zero(taper):
        raise NotSupported("extrude(taper=...): add a draft after it, "
                           "p.add({'type': 'draft', ...})")
    if amount is None:
        raise NotSupported("extrude needs amount=")
    a = coord(amount, p.unit)
    negated = _negated(a)
    reverse = isinstance(a, (int, float)) and a < 0 or negated is not None
    if negated is not None:
        a = negated
    elif reverse:
        a = neg(a)
    feature: dict[str, Any] = {"id": p.next_id("extrude", label), "type": "extrude",
                               "sketch": sketch["id"]}
    if both:
        feature["extent"] = {"type": "symmetric", "length": _length(times(2, a))}
    else:
        feature["extent"] = {"length": _length(a)}
    if reverse:
        feature["reverse"] = True
    combine(p, feature, mode)
    p.pending = None
    return p.append(feature)  # type: ignore[no-any-return]


def _negated(a: Coord) -> Expr | None:
    """``e`` where ``a`` is ``-e`` (an expression's own negation, ``(-e)``),
    so ``extrude(amount=-t)`` reverses as a number does; else ``None``. A
    sign inside a larger expression isn't known until ryucad evaluates it."""
    if not isinstance(a, Expr) or not (a.text.startswith("(-") and a.text.endswith(")")):
        return None
    inner = a.text[2:-1]
    depth = 0
    for ch in inner:
        depth += {"(": 1, ")": -1}.get(ch, 0)
        if depth < 0:
            return None
    return Expr(inner, a.unit) if depth == 0 and inner else None


def _dot(a: Sequence[Any], b: Sequence[int]) -> Any:
    out: Any = 0
    for x, k in zip(a, b, strict=True):
        out = plus(out, times(k, x))
    return out


def revolve(profiles: Any = None, axis: Axis = Axis.Z, revolution_arc: Any = 360,
            clean: bool = True, mode: Mode = Mode.ADD, *,
            label: str | None = None) -> dict[str, Any]:
    """build123d's ``revolve(axis=, revolution_arc=)`` of the pending
    sketch. The axis must lie in the sketch's plane; the layer draws it in
    the sketch as a construction line and revolves about that."""
    p, sketch = _pending("revolve")
    if profiles is not None:
        raise NotSupported("revolve(profiles): ryucad.build revolves the sketch just drawn")
    if not isinstance(axis, Axis):
        raise NotSupported(f"revolve(axis={axis!r}): an Axis")
    if "face" in sketch:
        raise NotSupported("revolve of a sketch on a face: sketch on a Plane, or "
                           "p.add({'type': 'revolve', 'axis': <an edge>, ...})")
    plane = p.pending_plane
    assert isinstance(plane, Plane)
    d = tuple(axis.sign if k == "xyz".index(axis.letter) else 0 for k in range(3))
    if _dot(d, plane.normal) != 0:
        raise NotSupported(f"revolve about {axis!r}: it doesn't lie in the sketch's plane "
                           f"{plane!r}")
    rel = [minus(coord(o, p.unit), coord(c, p.unit))
           for o, c in zip(axis.origin, plane.origin, strict=True)]
    if not zero(_dot(rel, plane.normal)):
        raise NotSupported(f"revolve about {axis!r}: it doesn't lie in the sketch's plane")
    ax, ay = _dot(rel, plane.x_dir), _dot(rel, plane.y_dir)
    dx, dy = _dot(d, plane.x_dir), _dot(d, plane.y_dir)
    a = add_point(sketch["ops"], p.unit, "axis-a", ax, ay)
    b = add_point(sketch["ops"], p.unit, "axis-b", plus(ax, times(10, dx)),
                  plus(ay, times(10, dy)))
    sketch["ops"].append(_op("line", "axis", start=a, end=b, construction=True))
    feature: dict[str, Any] = {"id": p.next_id("revolve", label), "type": "revolve",
                               "sketch": sketch["id"], "axis": "axis"}
    if revolution_arc == 360:
        feature["angle"] = "full"
    else:
        feature["angle"] = _angle(revolution_arc)
    combine(p, feature, mode)
    p.pending = None
    return p.append(feature)  # type: ignore[no-any-return]
