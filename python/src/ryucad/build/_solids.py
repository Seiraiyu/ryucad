"""build123d's primitives, fillet and chamfer, each one ryucad feature."""

from __future__ import annotations

from collections.abc import Sequence
from typing import Any

from ._context import current
from ._enums import Align, Mode
from ._errors import NotSupported
from ._param import Value
from ._param import angle as _angle
from ._param import length as _length
from ._select import Selection, queries

AlignArg = Align | Sequence[Align] | None

# A primitive's natural align in ryucad (ryucad 52.C): where it sits with none.
_NATURAL = {
    "box": ("min", "min", "min"),
    "cylinder": ("center", "center", "min"),
    "cone": ("center", "center", "min"),
    "sphere": ("center", "center", "center"),
    "torus": ("center", "center", "center"),
}
_CENTRED = (Align.CENTER, Align.CENTER, Align.CENTER)


def _align(kind: str, align: AlignArg) -> list[str] | None:
    """ryucad's three words, or ``None`` where they are the natural ones."""
    if align is None:
        words = list(_NATURAL[kind])
    else:
        three = (align,) * 3 if isinstance(align, Align) else tuple(align)
        if len(three) != 3 or not all(isinstance(a, Align) for a in three):
            raise NotSupported("align takes one Align or three, one per axis")
        words = [_NATURAL[kind][i] if a is Align.NONE else a.value for i, a in enumerate(three)]
    return None if tuple(words) == _NATURAL[kind] else words


def _quarter(deg: Value) -> int:
    if isinstance(deg, bool) or not isinstance(deg, (int, float)) or deg % 90 != 0:
        raise NotSupported(
            f"a rotation of {deg!r} degrees: ryucad.build turns primitives by multiples of "
            "90 only (exact directions); write another with p.add({..., 'placement': "
            "{'origin': [...], 'z': [...], 'x': [...]}})"
        )
    return int(deg // 90) % 4


def _turn(v: list[int], axis: int, quarters: int) -> list[int]:
    """``v`` turned a quarter at a time about axis 0, 1 or 2, right-handed."""
    for _ in range(quarters):
        a, b = [(1, 2), (2, 0), (0, 1)][axis]
        v = list(v)
        v[a], v[b] = -v[b], v[a]
    return v


def _placement(rotation: Sequence[Value], turn: int = 0) -> dict[str, Any] | None:
    """build123d's rotation (``Rotation``'s default order, intrinsic XYZ:
    about X, then the turned Y, then the turned Z, so a vector is turned
    by Z first about the fixed axes) as an exact placement; ``None`` with
    none."""
    if len(rotation) != 3:
        raise NotSupported("rotation takes three angles in degrees, about X, Y and Z")
    q = [_quarter(r) for r in rotation]
    if not any(q) and not turn:
        return None
    z, x = [0, 0, 1], [1, 0, 0]
    for axis in (2, 1, 0):
        z, x = _turn(z, axis, q[axis]), _turn(x, axis, q[axis])
    # A location's turn about z, after the primitive's own.
    z, x = _turn(z, 2, turn), _turn(x, 2, turn)
    zero = _length(0)
    return {"origin": [zero, zero, zero], "z": z, "x": x}


# Primitives whose shape a turn about their own z doesn't change.
_ROUND = ("cylinder", "cone", "sphere", "torus")


def solid(kind: str, params: dict[str, str], *, rotation: Sequence[Value], align: AlignArg,
          mode: Mode, label: str | None) -> dict[str, Any]:
    """Records one primitive, combined with the part by ``mode``; inside
    locations, one feature at each (``box1``, ``box1-2``, ...)."""
    from ._coords import text as _text
    from ._locations import resolve

    p = current(kind.capitalize())
    if p.sketch_open is not None:
        raise NotSupported(f"{kind.capitalize()} inside BuildSketch: sketches take Rectangle, "
                           "Circle, ...")
    locs = resolve(p.location_stack)
    base = p.next_id(kind, label)
    words = _align(kind, align)
    first: dict[str, Any] = {}
    for i, loc in enumerate(locs):
        if loc.face is not None:
            raise NotSupported(
                f"{kind.capitalize()} at a face: ryucad.build places primitives at points in "
                "part coordinates (Locations((x, y, z))); sketch on the face and extrude")
        fid = base if i == 0 else f"{base}-{i + 1}"
        if i > 0 and fid in p._taken():
            raise NotSupported(f"{fid} is already a feature: label the {kind} another way")
        feature: dict[str, Any] = {"id": fid, "type": kind, "params": dict(params)}
        if words is not None:
            feature["align"] = words
        turn = 0 if kind in _ROUND and not any(rotation) else _quarter(loc.angle)
        placement = _placement(rotation, turn)
        if not loc.at_origin:
            placement = placement or {"z": [0, 0, 1], "x": [1, 0, 0]}
            placement["origin"] = [_text(c, p.unit) for c in (loc.x, loc.y, loc.z)]
        if placement is not None:
            feature["placement"] = placement
        combine(p, feature, mode)
        p.append(feature)
        first = first or feature
    return first


def combine(p: Any, feature: dict[str, Any], mode: Mode) -> None:
    """``operation`` and ``targets`` for ``mode``: the first solid added
    founds the part, every later one joins, cuts or intersects it."""
    if mode is Mode.REPLACE:
        raise NotSupported("Mode.REPLACE: ryucad has no replace; delete the features instead")
    if mode is Mode.PRIVATE:
        return
    if p.founder is None:
        if mode is not Mode.ADD:
            raise NotSupported(
                f"{mode} before any solid: add one first (build123d refuses this too)"
            )
        p.founder = feature["id"]
        return
    feature["operation"] = {Mode.ADD: "join", Mode.SUBTRACT: "cut",
                            Mode.INTERSECT: "intersect"}[mode]
    feature["targets"] = [p.founder]


def Box(length: Value, width: Value, height: Value, rotation: Sequence[Value] = (0, 0, 0),
        align: AlignArg = _CENTRED, mode: Mode = Mode.ADD, *,
        label: str | None = None) -> dict[str, Any]:
    """build123d's ``Box(length, width, height)``: centred by default."""
    return solid("box", {"x": _length(length), "y": _length(width), "z": _length(height)},
                 rotation=rotation, align=align, mode=mode, label=label)


def Cylinder(radius: Value, height: Value, arc_size: Value = 360,
             rotation: Sequence[Value] = (0, 0, 0), align: AlignArg = _CENTRED,
             mode: Mode = Mode.ADD, *, label: str | None = None) -> dict[str, Any]:
    """build123d's ``Cylinder(radius, height)``: centred by default."""
    _whole(arc_size)
    return solid("cylinder", {"radius": _length(radius), "height": _length(height)},
                 rotation=rotation, align=align, mode=mode, label=label)


def Cone(bottom_radius: Value, top_radius: Value, height: Value, arc_size: Value = 360,
         rotation: Sequence[Value] = (0, 0, 0), align: AlignArg = _CENTRED,
         mode: Mode = Mode.ADD, *, label: str | None = None) -> dict[str, Any]:
    """build123d's ``Cone(bottom_radius, top_radius, height)``."""
    _whole(arc_size)
    params = {"radius": _length(bottom_radius), "height": _length(height)}
    if not (isinstance(top_radius, (int, float)) and top_radius == 0):
        params["top_radius"] = _length(top_radius)
    return solid("cone", params, rotation=rotation, align=align, mode=mode, label=label)


def Sphere(radius: Value, arc_size1: Value = -90, arc_size2: Value = 90,
           arc_size3: Value = 360, rotation: Sequence[Value] = (0, 0, 0),
           align: AlignArg = _CENTRED, mode: Mode = Mode.ADD, *,
           label: str | None = None) -> dict[str, Any]:
    """build123d's ``Sphere(radius)``: centred."""
    if (arc_size1, arc_size2, arc_size3) != (-90, 90, 360):
        raise NotSupported("a partial sphere: ryucad's sphere is whole; cut it with a Box")
    return solid("sphere", {"radius": _length(radius)}, rotation=rotation, align=align,
                 mode=mode, label=label)


def Torus(major_radius: Value, minor_radius: Value, minor_start_angle: Value = 0,
          minor_end_angle: Value = 360, major_angle: Value = 360,
          rotation: Sequence[Value] = (0, 0, 0), align: AlignArg = _CENTRED,
          mode: Mode = Mode.ADD, *, label: str | None = None) -> dict[str, Any]:
    """build123d's ``Torus(major_radius, minor_radius)``: centred."""
    if (minor_start_angle, minor_end_angle, major_angle) != (0, 360, 360):
        raise NotSupported("a partial torus: ryucad's torus is whole; cut it with a Box")
    return solid("torus", {"major_radius": _length(major_radius),
                           "minor_radius": _length(minor_radius)},
                 rotation=rotation, align=align, mode=mode, label=label)


def _whole(arc: Value) -> None:
    if arc != 360:
        raise NotSupported(f"an arc_size of {arc!r}: ryucad's primitives are whole; "
                           "revolve a sketch for part of one")



def _edges(objects: Any) -> list[str]:
    return queries(objects)


def _face(reference: Any) -> str:
    if isinstance(reference, Selection):
        return reference.query()
    if isinstance(reference, str):
        return reference
    raise NotSupported(f"{reference!r} isn't a face: a selection of one, or its name")


def fillet(objects: Any, radius: Value, *, label: str | None = None) -> dict[str, Any]:
    """build123d's ``fillet(objects, radius)``: one ryucad ``fillet``."""
    p = current("fillet")
    feature = {"id": p.next_id("fillet", label), "type": "fillet",
               "groups": [{"radius": _length(radius), "edges": _edges(objects)}]}
    return p.append(feature)  # type: ignore[no-any-return]


def chamfer(objects: Any, length: Value, length2: Value | None = None,
            angle: Value | None = None, reference: Any = None, *,
            label: str | None = None) -> dict[str, Any]:
    """build123d's ``chamfer(objects, length, length2, angle, reference)``:
    equal sides; two distances, ``length`` along ``reference``; or a
    distance along ``reference`` and an angle."""
    p = current("chamfer")
    group: dict[str, Any]
    if length2 is not None and angle is not None:
        raise NotSupported("chamfer takes length2 or angle, not both")
    if length2 is None and angle is None:
        group = {"form": "equal", "d": _length(length)}
    elif reference is None:
        raise NotSupported(
            "a chamfer with length2 or angle measures length along a face: pass "
            "reference=p.faces()... (ryucad's chamfer face)")
    elif length2 is not None:
        group = {"form": "distances", "d1": _length(length), "d2": _length(length2),
                 "face": _face(reference)}
    else:
        assert angle is not None
        group = {"form": "distance_angle", "d": _length(length), "angle": _angle(angle),
                 "face": _face(reference)}
    group["edges"] = _edges(objects)
    feature = {"id": p.next_id("chamfer", label), "type": "chamfer", "groups": [group]}
    return p.append(feature)  # type: ignore[no-any-return]
