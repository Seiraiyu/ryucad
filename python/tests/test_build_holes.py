"""Hole, CounterBoreHole and CounterSinkHole: one sketch of points and one
hole each."""

import unittest

from ryucad.build import (
    Axis,
    Box,
    BuildPart,
    BuildSketch,
    CounterBoreHole,
    CounterSinkHole,
    GridLocations,
    Hole,
    Locations,
    Mode,
    NotSupported,
    Param,
)

from build_support import Recorder

TOP = "query:face type=plane normal=+z z=max one"


def features(body):
    p = BuildPart("p", session=Recorder(), take_over=True)
    with p:
        Box(100, 100, 10)
        body(p)
    return p.features[1:]


def held(eid, x, y):
    return [{"op": "add", "type": "point", "id": eid, "at": [x, y]},
            {"op": "add", "type": "distance_x", "id": f"{eid}-x", "a": "o", "b": eid,
             "value": x},
            {"op": "add", "type": "distance_y", "id": f"{eid}-y", "a": "o", "b": eid,
             "value": y}]


ORIGIN = [{"op": "add", "type": "point", "id": "o", "at": ["0 mm", "0 mm"]},
          {"op": "add", "type": "fix", "id": "o-fix", "a": "o"}]


class Holes(unittest.TestCase):
    def test_a_hole_with_no_location_drills_the_top_at_the_origin(self):
        sketch, hole = features(lambda p: Hole(2))
        self.assertEqual(sketch, {"id": "hole1-at", "type": "sketch", "face": TOP,
                                  "face_origin": "", "ops": ORIGIN + held("h1", "0 mm", "0 mm")})
        self.assertEqual(hole, {"id": "hole1", "type": "hole", "sketch": "hole1-at",
                                "points": ["h1"], "form": "simple", "diameter": "4 mm",
                                "depth": "through_all"})

    def test_a_counterbore_on_a_face_sits_at_its_centre(self):
        def body(p):
            with Locations(p.faces().sort_by(Axis.Z).last):
                CounterBoreHole(radius=15, counter_bore_radius=23.5, counter_bore_depth=14,
                                label="bore")
        sketch, hole = features(body)
        self.assertEqual((sketch["id"], sketch["face"], sketch["face_origin"]),
                         ("bore-at", "query:face z=max one", "centre"))
        self.assertEqual(hole, {"id": "bore", "type": "hole", "sketch": "bore-at",
                                "points": ["h1"], "form": "counterbore",
                                "counterbore": {"diameter": "47 mm", "depth": "14 mm"},
                                "diameter": "30 mm", "depth": "through_all"})

    def test_a_countersink_defaults_to_82_degrees(self):
        _, hole = features(lambda p: CounterSinkHole(3, 6, depth=5))
        self.assertEqual((hole["form"], hole["countersink"], hole["depth"]),
                         ("countersink", {"diameter": "12 mm", "angle": "82 deg"}, "5 mm"))

    def test_a_grid_is_one_sketch_and_one_hole(self):
        def body(p):
            with GridLocations(8, 8, 10, 10):
                Hole(1)
        sketch, hole = features(body)
        pts = [o for o in sketch["ops"] if o["type"] == "point"][1:]
        self.assertEqual(len(pts), 100)
        self.assertEqual(pts[0]["at"], ["-36 mm", "-36 mm"])
        self.assertEqual(hole["points"], [f"h{i}" for i in range(1, 101)])

    def test_a_param_radius_is_twice_it(self):
        def body(p):
            Hole(Param("r", 2), depth=Param("d", 6))
        _, hole = features(body)
        self.assertEqual((hole["diameter"], hole["depth"]), ("(2 * r)", "d"))

    def test_what_a_hole_refuses(self):
        def two_faces(p):
            with Locations(p.faces().sort_by(Axis.Z).last, p.faces().sort_by(Axis.Z).first):
                Hole(1)

        def high(p):
            with Locations((0, 0, 5)):
                Hole(1)

        def in_sketch(p):
            with BuildSketch():
                Hole(1)

        for body, word in ((lambda p: Hole(1, mode=Mode.ADD), "subtracts"),
                           (two_faces, "several faces"), (high, "starts on a face"),
                           (in_sketch, "after the sketch")):
            with self.assertRaises(NotSupported) as e:
                features(body)
            self.assertIn(word, str(e.exception))


if __name__ == "__main__":
    unittest.main()
