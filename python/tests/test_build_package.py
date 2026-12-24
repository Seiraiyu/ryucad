"""ryucad.build: a separate import, its errors and build123d's enums."""

import os
import subprocess
import sys
import unittest

import ryucad
import ryucad.build as build
from ryucad.build import Align, Axis, GeomType, NotExpressible, Plane

from support import SRC


class Package(unittest.TestCase):
    def test_import_ryucad_leaves_the_layer_alone(self):
        out = subprocess.run(
            [sys.executable, "-c", "import ryucad, sys; print('ryucad.build' in sys.modules)"],
            env=dict(os.environ, PYTHONPATH=SRC), capture_output=True, text=True, check=True)
        self.assertEqual(out.stdout.strip(), "False")

    def test_star_imports_exactly_all(self):
        scope: dict[str, object] = {}
        exec("from ryucad.build import *", scope)
        self.assertEqual(sorted(k for k in scope if k != "__builtins__"), sorted(build.__all__))
        for name in build.__all__:
            self.assertNotIn(name, ryucad.__all__, name)

    def test_errors_are_the_clients(self):
        for name in ("BuildError", "NotSupported", "NotExpressible", "ParamInPython",
                     "HandEdited", "BuildFailed"):
            self.assertTrue(issubclass(getattr(build, name), ryucad.Error), name)
        e = build.HandEdited("changed", {"chamfer1": "deleted"}, {"chamfer1": "deleted"})
        self.assertEqual((e.features, e.edits), ({"chamfer1": "deleted"},) * 2)
        self.assertEqual(str(e), "changed")


class Enums(unittest.TestCase):
    def test_align_words(self):
        self.assertEqual([a.value for a in (Align.MIN, Align.CENTER, Align.MAX)],
                         ["min", "center", "max"])

    def test_axes(self):
        self.assertEqual((Axis.X.letter, Axis.Y.letter, Axis.Z.letter), ("x", "y", "z"))
        self.assertEqual(Axis((1, 2, 3), (0, 0, -1)), Axis((0, 0, 0), (0, 0, -1)))
        self.assertNotEqual(Axis((0, 0, 0), (0, 0, -1)), Axis.Z)
        with self.assertRaises(NotExpressible) as e:
            Axis((0, 0, 0), (1, 1, 0))
        self.assertIn("where(normal=", str(e.exception))

    def test_planes_are_build123ds(self):
        self.assertEqual(Plane.XY.normal, (0, 0, 1))
        self.assertEqual(Plane.XZ.normal, (0, -1, 0))
        self.assertEqual(Plane.YZ.normal, (1, 0, 0))
        # A reverse flips the normal and keeps x, as build123d's does; YX
        # faces the same way with its x along +y (54.B: planes are frames).
        self.assertEqual(Plane.XY.reverse().normal, Plane.YX.normal)
        self.assertEqual(Plane.XY.reverse().x_dir, (1, 0, 0))
        self.assertNotEqual(Plane.XY.reverse(), Plane.YX)
        self.assertEqual((Plane.XZ.x_dir, Plane.XZ.y_dir), ((1, 0, 0), (0, 0, 1)))
        self.assertEqual((Plane.YZ.x_dir, Plane.YZ.y_dir), ((0, 1, 0), (0, 0, 1)))
        self.assertEqual((Plane.ZX.x_dir, Plane.ZX.y_dir), ((0, 0, 1), (1, 0, 0)))

    def test_geom_types(self):
        self.assertEqual((GeomType.BSPLINE.query, GeomType.CIRCLE.kind), ("nurbs", "edge"))
        self.assertEqual((GeomType.PLANE.query, GeomType.PLANE.kind), ("plane", "face"))
        self.assertIsNone(GeomType.BEZIER.query)


if __name__ == "__main__":
    unittest.main()
