"""Primitives, modes, align and rotation; fillet and chamfer."""

import unittest

from ryucad.build import (
    Align,
    Box,
    BuildPart,
    Cone,
    Cylinder,
    Mode,
    NotSupported,
    Param,
    Sphere,
    Torus,
)

from build_support import Recorder

MIN, CEN, MAX = Align.MIN, Align.CENTER, Align.MAX


def features(body):
    p = BuildPart("p", session=Recorder())
    with p:
        body(p)
    return p.features


class Primitives(unittest.TestCase):
    def test_each_primitive_centred_by_default(self):
        f = features(lambda p: (Box(10, 20, 30), Cylinder(5, 8, mode=Mode.PRIVATE),
                                Cone(5, 0, 8, mode=Mode.PRIVATE),
                                Cone(5, 2, 8, mode=Mode.PRIVATE),
                                Sphere(4, mode=Mode.PRIVATE), Torus(10, 2, mode=Mode.PRIVATE)))
        self.assertEqual(f, [
            {"id": "box1", "type": "box", "params": {"x": "10 mm", "y": "20 mm", "z": "30 mm"},
             "align": ["center", "center", "center"]},
            {"id": "cylinder1", "type": "cylinder", "params": {"radius": "5 mm", "height": "8 mm"},
             "align": ["center", "center", "center"]},
            {"id": "cone1", "type": "cone", "params": {"radius": "5 mm", "height": "8 mm"},
             "align": ["center", "center", "center"]},
            {"id": "cone2", "type": "cone",
             "params": {"radius": "5 mm", "height": "8 mm", "top_radius": "2 mm"},
             "align": ["center", "center", "center"]},
            {"id": "sphere1", "type": "sphere", "params": {"radius": "4 mm"}},
            {"id": "torus1", "type": "torus",
             "params": {"major_radius": "10 mm", "minor_radius": "2 mm"}},
        ])

    def test_the_skills_flange(self):
        # ryucad-python's housing: a w x w x 10 box from its corner.
        def body(p):
            w = Param("w", 80)
            Box(w, w, 10, align=(MIN, MIN, MIN), label="flange")
            Cylinder(25, 30, align=(CEN, CEN, MIN), label="boss")
        f = features(body)
        self.assertEqual(f[0], {"id": "flange", "type": "box",
                                "params": {"x": "w", "y": "w", "z": "10 mm"}})
        self.assertEqual(f[1], {"id": "boss", "type": "cylinder",
                                "params": {"radius": "25 mm", "height": "30 mm"},
                                "operation": "join", "targets": ["flange"]})

    def test_align_none_is_natural_and_max_is_said(self):
        f = features(lambda p: Box(1, 1, 1, align=(Align.NONE, MAX, CEN)))
        self.assertEqual(f[0]["align"], ["min", "max", "center"])
        f = features(lambda p: Box(1, 1, 1, align=Align.NONE))
        self.assertNotIn("align", f[0])
        with self.assertRaises(NotSupported):
            features(lambda p: Box(1, 1, 1, align=(MIN, MIN)))

    def test_rotations_are_exact_quarters(self):
        def placement(rotation):
            return features(lambda p: Box(1, 1, 1, rotation=rotation))[0].get("placement")
        zero = ["0 mm", "0 mm", "0 mm"]
        self.assertIsNone(placement((0, 0, 360)))
        self.assertEqual(placement((90, 0, 0)), {"origin": zero, "z": [0, -1, 0], "x": [1, 0, 0]})
        self.assertEqual(placement((0, 90, 0)), {"origin": zero, "z": [1, 0, 0], "x": [0, 0, -1]})
        self.assertEqual(placement((0, 0, 270)), {"origin": zero, "z": [0, 0, 1], "x": [0, -1, 0]})
        # Intrinsic XYZ: X, then the turned Y.
        self.assertEqual(placement((90, 90, 0)), {"origin": zero, "z": [1, 0, 0], "x": [0, 1, 0]})
        with self.assertRaises(NotSupported) as e:
            placement((45, 0, 0))
        self.assertIn("p.add", str(e.exception))

    def test_modes_in_order(self):
        f = features(lambda p: (Box(10, 10, 10), Cylinder(2, 20, mode=Mode.SUBTRACT),
                                Sphere(6, mode=Mode.INTERSECT), Box(1, 1, 1, mode=Mode.PRIVATE),
                                Box(2, 2, 2)))
        self.assertEqual([(x.get("operation"), x.get("targets")) for x in f], [
            (None, None), ("cut", ["box1"]), ("intersect", ["box1"]), (None, None),
            ("join", ["box1"])])
        for mode in (Mode.SUBTRACT, Mode.INTERSECT):
            with self.assertRaises(NotSupported):
                features(lambda p, m=mode: Box(1, 1, 1, mode=m))
        with self.assertRaises(NotSupported):
            features(lambda p: (Box(1, 1, 1), Box(1, 1, 1, mode=Mode.REPLACE)))

    def test_partial_primitives_are_refused(self):
        for make in (lambda: Cylinder(1, 1, arc_size=180), lambda: Sphere(1, arc_size3=90),
                     lambda: Torus(5, 1, major_angle=90)):
            with self.assertRaises(NotSupported):
                features(lambda p, m=make: m())

    def test_outside_a_builder(self):
        with self.assertRaises(NotSupported) as e:
            Box(1, 1, 1)
        self.assertIn("builder mode", str(e.exception))


if __name__ == "__main__":
    unittest.main()
