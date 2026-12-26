"""An optional layer over the ryucad client: write a part in build123d's
builder idiom, and the layer writes it as one ``part.ensure`` in one
``batch`` (ryucad 54, #1642).

    from ryucad.build import *

    with BuildPart("housing", project="~/work/housing") as p:
        t = Param("t", 12)
        Box(100, 100, t, align=(Align.CENTER, Align.CENTER, Align.MIN))
        fillet(p.edges().filter_by(Axis.Z), radius=10)

    print(p.report)

``import ryucad`` never imports it; the client stays a thin protocol
client.
"""

from typing import NoReturn

from ._builder import BuildPart, build_all
from ._enums import Align, Axis, GeomType, Mode, Plane, Select
from ._errors import (
    BuildError,
    BuildFailed,
    HandEdited,
    NotExpressible,
    NotSupported,
    ParamInPython,
)
from ._holes import CounterBoreHole, CounterSinkHole, Hole
from ._locations import GridLocations, Locations, PolarLocations, Pos
from ._param import Expr, Param
from ._sketch import (
    BuildSketch,
    Circle,
    Polygon,
    Polyline,
    Rectangle,
    RectangleRounded,
    extrude,
    revolve,
)
from ._solids import Box, Cone, Cylinder, Sphere, Torus, chamfer, fillet

__all__ = [
    "Align",
    "Axis",
    "Box",
    "BuildError",
    "BuildFailed",
    "BuildPart",
    "BuildSketch",
    "Circle",
    "Cone",
    "CounterBoreHole",
    "CounterSinkHole",
    "Cylinder",
    "Expr",
    "GeomType",
    "GridLocations",
    "HandEdited",
    "Hole",
    "Locations",
    "Mode",
    "NotExpressible",
    "NotSupported",
    "Param",
    "ParamInPython",
    "Plane",
    "PolarLocations",
    "Polygon",
    "Polyline",
    "Pos",
    "Rectangle",
    "RectangleRounded",
    "Select",
    "Sphere",
    "Torus",
    "build_all",
    "chamfer",
    "extrude",
    "fillet",
    "revolve",
]


def __getattr__(name: str) -> NoReturn:
    from ._unknown import way

    text = way(name)
    if text is None:
        raise AttributeError(f"module 'ryucad.build' has no attribute {name!r}")
    raise NotSupported(text)
