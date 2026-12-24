"""build123d's primitives, fillet and chamfer, each one ryucad feature."""

from __future__ import annotations

from collections.abc import Sequence
from typing import Any

from ._context import current
from ._enums import Align, Mode
from ._errors import NotSupported
from ._param import Value
from ._param import length as _length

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


def _placement(rotation: Sequence[Value]) -> dict[str, Any] | None:
    """build123d's rotation (``Rotation``'s default order, intrinsic XYZ:
    about X, then the turned Y, then the turned Z, so a vector is turned
    by Z first about the fixed axes) as an exact placement; ``None`` with
    none."""
    if len(rotation) != 3:
        raise NotSupported("rotation takes three angles in degrees, about X, Y and Z")
    q = [_quarter(r) for r in rotation]
    if not any(q):
        return None
    z, x = [0, 0, 1], [1, 0, 0]
    for axis in (2, 1, 0):
        z, x = _turn(z, axis, q[axis]), _turn(x, axis, q[axis])
    zero = _length(0)
    return {"origin": [zero, zero, zero], "z": z, "x": x}


def solid(kind: str, params: dict[str, str], *, rotation: Sequence[Value], align: AlignArg,
          mode: Mode, label: str | None) -> dict[str, Any]:
    """Records one primitive, combined with the part by ``mode``."""
    p = current(kind.capitalize())
    feature: dict[str, Any] = {"id": p.next_id(kind, label), "type": kind, "params": params}
    words = _align(kind, align)
    if words is not None:
        feature["align"] = words
    placement = _placement(rotation)
    if placement is not None:
        feature["placement"] = placement
    combine(p, feature, mode)
    return p.append(feature)  # type: ignore[no-any-return]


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

