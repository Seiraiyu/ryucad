"""build123d's ``Hole``, ``CounterBoreHole`` and ``CounterSinkHole``: one
sketch of points, ``<hole>-at``, and one ryucad ``hole`` drilling at each,
into the face of the enclosing ``Locations`` (at its centre) or, with
none, into the part's top face at the points given in part coordinates."""

from __future__ import annotations

from typing import Any

from ._context import current
from ._coords import coord, text, times, zero
from ._enums import Mode
from ._errors import NotSupported
from ._locations import resolve
from ._param import angle as _angle
from ._sketch import _TOP, _op, add_point


def _diameter(radius: Any, unit: str) -> str:
    return text(times(2, coord(radius, unit)), unit)


def _hole(what: str, radius: Any, depth: Any, form: dict[str, Any], mode: Mode,
          label: str | None) -> dict[str, Any]:
    p = current(what)
    if p.sketch_open is not None:
        raise NotSupported(f"{what} inside BuildSketch: drill after the sketch's block")
    if mode is not Mode.SUBTRACT:
        raise NotSupported(f"{what}(mode={mode}): a hole subtracts")
    locs = resolve(p.location_stack)
    faces = {loc.face for loc in locs}
    if len(faces) > 1:
        raise NotSupported(f"{what} at locations on several faces: one call per face")
    face = faces.pop()
    hid = p.next_id("hole", label)
    sid = f"{hid}-at"
    if sid in {f["id"] for f in p.features}:
        raise NotSupported(f"{sid} is already a feature: label the hole another way")
    zero_mm = f"0 {p.unit}"
    ops = [_op("point", "o", at=[zero_mm, zero_mm]), _op("fix", "o-fix", a="o")]
    for i, loc in enumerate(locs, 1):
        if not zero(loc.z):
            raise NotSupported(f"{what} at a z of {loc.z!r}: a hole starts on a face; "
                               "locate on the face (Locations(top)) and give x and y")
        add_point(ops, p.unit, f"h{i}", loc.x, loc.y)
    sketch: dict[str, Any] = {"id": sid, "type": "sketch",
                              "face": face if face is not None else _TOP,
                              "face_origin": "centre" if face is not None else "",
                              "ops": ops}
    p.append(sketch)
    feature: dict[str, Any] = {"id": hid, "type": "hole", "sketch": sid,
                               "points": [f"h{i}" for i in range(1, len(locs) + 1)], **form,
                               "diameter": _diameter(radius, p.unit)}
    feature["depth"] = "through_all" if depth is None else text(coord(depth, p.unit), p.unit)
    return p.append(feature)  # type: ignore[no-any-return]


def Hole(radius: Any, depth: Any = None, mode: Mode = Mode.SUBTRACT, *,
         label: str | None = None) -> dict[str, Any]:
    """build123d's ``Hole(radius, depth=None)``: through all with no depth."""
    return _hole("Hole", radius, depth, {"form": "simple"}, mode, label)


def CounterBoreHole(radius: Any, counter_bore_radius: Any, counter_bore_depth: Any,
                    depth: Any = None, mode: Mode = Mode.SUBTRACT, *,
                    label: str | None = None) -> dict[str, Any]:
    """build123d's ``CounterBoreHole(radius, counter_bore_radius,
    counter_bore_depth, depth=None)``."""
    unit = current("CounterBoreHole").unit
    form = {"form": "counterbore",
            "counterbore": {"diameter": _diameter(counter_bore_radius, unit),
                            "depth": text(coord(counter_bore_depth, unit), unit)}}
    return _hole("CounterBoreHole", radius, depth, form, mode, label)


def CounterSinkHole(radius: Any, counter_sink_radius: Any, depth: Any = None,
                    counter_sink_angle: Any = 82, mode: Mode = Mode.SUBTRACT, *,
                    label: str | None = None) -> dict[str, Any]:
    """build123d's ``CounterSinkHole(radius, counter_sink_radius,
    depth=None, counter_sink_angle=82)``."""
    unit = current("CounterSinkHole").unit
    form = {"form": "countersink",
            "countersink": {"diameter": _diameter(counter_sink_radius, unit),
                            "angle": _angle(counter_sink_angle)}}
    return _hole("CounterSinkHole", radius, depth, form, mode, label)
