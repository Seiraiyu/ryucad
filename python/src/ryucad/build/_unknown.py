"""build123d's public names that ``ryucad.build`` doesn't have, each with
the ryucad way to say it. ``ryucad.build.<name>`` and ``from ryucad.build
import <name>`` raise :class:`NotSupported` with it."""

from __future__ import annotations

_RAW = ("write it as a raw ryucad feature: p.add({{'type': '{kind}', ...}}) "
        "(ryucad feature types {kind})")
_SOON = ("isn't in ryucad.build yet (sketches, locations and holes come in ryucad 54.B); "
         "meanwhile write p.add({{'type': '{kind}', ...}}) (ryucad feature types {kind})")
_BUILDER = ("isn't in ryucad.build, which has build123d's builder mode only: build the part "
            "inside `with BuildPart(...) as p:` with its calls")
_CLI = "isn't in ryucad.build: {way}"

_WAYS: dict[str, str] = {}

for _name, _kind in {
    "BuildSketch": "sketch", "BuildLine": "sketch", "Rectangle": "sketch",
    "RectangleRounded": "sketch", "Circle": "sketch", "Ellipse": "sketch",
    "Polygon": "sketch", "RegularPolygon": "sketch", "Polyline": "sketch", "Line": "sketch",
    "CenterArc": "sketch", "ThreePointArc": "sketch", "SlotOverall": "sketch",
    "SlotCenterToCenter": "sketch", "SlotCenterPoint": "sketch", "make_face": "sketch",
    "Trapezoid": "sketch", "Triangle": "sketch", "extrude": "extrude", "revolve": "revolve",
    "Hole": "hole", "CounterBoreHole": "hole", "CounterSinkHole": "hole",
    "Locations": "pattern", "GridLocations": "pattern", "PolarLocations": "pattern",
    "HexLocations": "pattern", "Pos": "pattern", "Rot": "pattern",
}.items():
    _WAYS[_name] = _SOON.format(kind=_kind)

for _name, _kind in {
    "offset": "shell", "mirror": "mirror", "loft": "loft", "sweep": "sweep",
    "split": "split", "thicken": "thicken", "draft": "draft", "Helix": "helix",
    "add": "insert", "section": "extract", "make_brake_formed": "base_flange",
}.items():
    _WAYS[_name] = "isn't in ryucad.build: " + _RAW.format(kind=_kind)

for _name in ("Part", "Sketch", "Curve", "Compound", "Solid", "Shape", "Shell", "Face",
              "Edge", "Wire", "Vertex", "Location", "Vector", "Workplane", "Assembly",
              "BuildPartAlgebra", "Wedge", "scale"):
    _WAYS[_name] = _BUILDER + (" (ryucad has no wedge or scale: p.add a raw feature)"
                               if _name in ("Wedge", "scale") else "")

_WAYS["Workplane"] = ("is CadQuery's: ryucad.build has build123d's builder mode only, "
                      "`with BuildPart(...) as p:`")

for _name, _way in {
    "export_step": "export with `ryucad export <part> --out part.step`",
    "export_stl": "export with `ryucad export <part> --out part.stl`",
    "export_gltf": "export with `ryucad export <part> --out part.usda` or render",
    "import_step": "import with `ryucad import <file.step>`",
    "import_stl": "ryucad imports STEP: `ryucad import <file.step>`",
    "show": "look with `ryucad render <part> --out view.png`",
    "show_object": "look with `ryucad render <part> --out view.png`",
}.items():
    _WAYS[_name] = _CLI.format(way=_way)


def way(name: str) -> str | None:
    """What ``name`` says when asked for, or ``None`` for a name build123d
    doesn't have either."""
    text = _WAYS.get(name)
    return f"build123d's {name} {text}" if text else None
