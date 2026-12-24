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

from ._enums import Align, Axis, GeomType, Mode, Plane, Select
from ._errors import (
    BuildError,
    BuildFailed,
    HandEdited,
    NotExpressible,
    NotSupported,
    ParamInPython,
)

__all__ = [
    "Align",
    "Axis",
    "BuildError",
    "BuildFailed",
    "GeomType",
    "HandEdited",
    "Mode",
    "NotExpressible",
    "NotSupported",
    "ParamInPython",
    "Plane",
    "Select",
]
