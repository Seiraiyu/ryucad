"""Locations, GridLocations, PolarLocations and Pos."""

import unittest

from ryucad.build import (
    Align,
    Axis,
    Box,
    BuildPart,
    Cylinder,
    GridLocations,
    Locations,
    Mode,
    NotSupported,
    Param,
    PolarLocations,
    Pos,
)

from build_support import Recorder


def features(body):
    p = BuildPart("p", session=Recorder(), take_over=True)
    with p:
        body(p)
    return p.features


def points(stack):
    """Where each location of ``stack`` puts a box: its placement origin."""
    def body(p):
        ctxs = [c() for c in stack]
        for c in ctxs:
            c.__enter__()
        Cylinder(1, 1)
        for c in reversed(ctxs):
            c.__exit__(None, None, None)
    return [f.get("placement", {}).get("origin") for f in features(body)]


class Points(unittest.TestCase):
    def test_locations_take_points_and_pos(self):
        self.assertEqual(points([lambda: Locations((1, 2), (3, 4, 5), Pos(6, 7, 8))]),
                         [["1 mm", "2 mm", "0 mm"], ["3 mm", "4 mm", "5 mm"],
                          ["6 mm", "7 mm", "8 mm"]])
        self.assertEqual(points([lambda: Locations([(1, 2), (0, 0)])]),
                         [["1 mm", "2 mm", "0 mm"], None])
        self.assertEqual(points([lambda: Pos(0, 0, 4)]), [["0 mm", "0 mm", "4 mm"]])

    def test_a_grid_is_centred_x_outer(self):
        self.assertEqual(points([lambda: GridLocations(10, 20, 3, 2)]),
                         [["-10 mm", "-10 mm", "0 mm"], ["-10 mm", "10 mm", "0 mm"],
                          ["0 mm", "-10 mm", "0 mm"], ["0 mm", "10 mm", "0 mm"],
                          ["10 mm", "-10 mm", "0 mm"], ["10 mm", "10 mm", "0 mm"]])
        self.assertEqual(points([lambda: GridLocations(5, 5, 2, 1)])[0],
                         ["-2.5 mm", "0 mm", "0 mm"])
        self.assertEqual(points([lambda: GridLocations(10, 10, 2, 1,
                                                       align=(Align.MIN, Align.MIN))]),
                         [None, ["10 mm", "0 mm", "0 mm"]])

    def test_a_grid_of_a_param_stays_an_expression(self):
        def body(p):
            s = Param("s", 10)
            with GridLocations(s, 4, 2, 1):
                Cylinder(1, 1)
        f = features(body)
        self.assertEqual([x["placement"]["origin"][0] for x in f], ["(-0.5 * s)", "(0.5 * s)"])

    def test_polar_points_are_exact_on_the_axes_and_ryucads_cos_off_them(self):
        self.assertEqual(points([lambda: PolarLocations(30, 4)]),
                         [["30 mm", "0 mm", "0 mm"], ["0 mm", "30 mm", "0 mm"],
                          ["-30 mm", "0 mm", "0 mm"], ["0 mm", "-30 mm", "0 mm"]])
        third = points([lambda: PolarLocations(30, 3)])
        self.assertEqual(third[1], ["(30 mm * cos(120 deg))", "(30 mm * sin(120 deg))",
                                    "0 mm"])
        self.assertEqual(points([lambda: PolarLocations(10, 3, start_angle=45,
                                                        angular_range=90, endpoint=True)])[1],
                         ["0 mm", "10 mm", "0 mm"])

    def test_nested_locations_add(self):
        self.assertEqual(points([lambda: Locations((100, 0)), lambda: GridLocations(10, 10, 2, 1)]),
                         [["95 mm", "0 mm", "0 mm"], ["105 mm", "0 mm", "0 mm"]])
        # Inside a polar location turned a quarter, points turn with it.
        self.assertEqual(points([lambda: PolarLocations(10, 4, start_angle=90),
                                 lambda: Locations((1, 0))])[0],
                         ["0 mm", "11 mm", "0 mm"])

    def test_bad_points(self):
        for bad in ((1,), (1, 2, 3, 4), object()):
            with self.assertRaises(NotSupported):
                points([lambda b=bad: Locations(b)])


class Primitives(unittest.TestCase):
    def test_one_feature_a_location_the_first_founding(self):
        def body(p):
            with Locations((0, 0), (10, 0), (20, 0)):
                Box(2, 2, 2)
        f = features(body)
        self.assertEqual([x["id"] for x in f], ["box1", "box1-2", "box1-3"])
        self.assertNotIn("operation", f[0])
        self.assertEqual((f[1]["operation"], f[1]["targets"]), ("join", ["box1"]))
        self.assertEqual(f[2]["placement"],
                         {"z": [0, 0, 1], "x": [1, 0, 0], "origin": ["20 mm", "0 mm", "0 mm"]})

    def test_polar_boxes_turn_and_round_ones_dont(self):
        def boxes(p):
            with PolarLocations(10, 4):
                Box(2, 2, 2)
        f = features(boxes)
        self.assertEqual(f[1]["placement"]["x"], [0, 1, 0])

        def odd(p):
            with PolarLocations(10, 3):
                Box(2, 2, 2)
        with self.assertRaises(NotSupported):
            features(odd)

        def round_ones(p):
            with PolarLocations(10, 3):
                Cylinder(2, 2)
        f = features(round_ones)
        self.assertEqual(f[1]["placement"]["z"], [0, 0, 1])
        self.assertEqual(f[1]["placement"]["origin"][0], "(10 mm * cos(120 deg))")

    def test_a_primitive_on_a_face_is_refused(self):
        def body(p):
            Box(10, 10, 10)
            with Locations(p.faces().sort_by(Axis.Z).last):
                Cylinder(1, 3, mode=Mode.SUBTRACT)
        with self.assertRaises(NotSupported) as e:
            features(body)
        self.assertIn("sketch on the face", str(e.exception))

    def test_outside_a_part(self):
        with self.assertRaises(NotSupported):
            Locations((1, 2))


if __name__ == "__main__":
    unittest.main()
