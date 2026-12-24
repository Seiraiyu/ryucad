"""BuildSketch on planes and faces, its shapes, extrude and revolve."""

import unittest

from ryucad.build import (
    Align,
    Axis,
    Box,
    BuildPart,
    BuildSketch,
    Circle,
    Locations,
    Mode,
    NotSupported,
    Param,
    Plane,
    PolarLocations,
    Polygon,
    Polyline,
    Rectangle,
    RectangleRounded,
    extrude,
    revolve,
)

from build_support import Recorder


def features(body):
    p = BuildPart("p", session=Recorder(), take_over=True)
    with p:
        body(p)
    return p.features


def sketch_of(body, plane=None):
    """The one sketch feature a body draws, extruded so the part builds."""
    def run(p):
        with BuildSketch(*([plane] if plane is not None else [])):
            body(p)
        extrude(amount=1)
    return features(run)[0]


def add(kind, eid, **fields):
    return {"op": "add", "type": kind, "id": eid, **fields}


def held(eid, x, y):
    """A point and the two dimensions that hold it from the origin."""
    return [add("point", eid, at=[x, y]),
            add("distance_x", f"{eid}-x", a="o", b=eid, value=x),
            add("distance_y", f"{eid}-y", a="o", b=eid, value=y)]


ORIGIN = [add("point", "o", at=["0 mm", "0 mm"]), add("fix", "o-fix", a="o")]


class Planes(unittest.TestCase):
    def test_xy_is_the_origin_plane(self):
        s = sketch_of(lambda p: Circle(5))
        self.assertEqual((s["id"], s["type"], s["plane"]), ("sketch1", "sketch", "xy"))
        self.assertNotIn("placement", s)

    def test_other_planes_are_exact_placements(self):
        for plane, z, x in ((Plane.XZ, [0, -1, 0], [1, 0, 0]), (Plane.YZ, [1, 0, 0], [0, 1, 0]),
                            (Plane.ZX, [0, 1, 0], [0, 0, 1]),
                            (Plane.XY.reverse(), [0, 0, -1], [1, 0, 0])):
            s = sketch_of(lambda p: Circle(5), plane)
            self.assertEqual(s["placement"],
                             {"origin": ["0 mm", "0 mm", "0 mm"], "z": z, "x": x}, plane)

    def test_offsets_move_along_the_normal(self):
        s = sketch_of(lambda p: Circle(5), Plane.XY.offset(5))
        self.assertEqual(s["placement"]["origin"], ["0 mm", "0 mm", "5 mm"])
        s = sketch_of(lambda p: Circle(5), Plane.XZ.offset(3))
        self.assertEqual(s["placement"]["origin"], ["0 mm", "-3 mm", "0 mm"])

        def body(p):
            t = Param("t", 12)
            with BuildSketch(Plane.XY.offset(t)):
                Circle(5)
            extrude(amount=1)
        self.assertEqual(features(body)[0]["placement"]["origin"], ["0 mm", "0 mm", "t"])

    def test_a_face_by_selection_sits_at_its_centre(self):
        def body(p):
            Box(10, 10, 10)
            with BuildSketch(p.faces().sort_by(Axis.Z).last):
                Circle(2)
            extrude(amount=-1, mode=Mode.SUBTRACT)
        s = features(body)[1]
        self.assertEqual((s["face"], s["face_origin"]), ("query:face z=max one", "centre"))
        self.assertNotIn("plane", s)

    def test_a_sketch_in_a_face_location_lies_on_it(self):
        def body(p):
            Box(10, 10, 10)
            with Locations(p.faces().sort_by(Axis.Z).first), BuildSketch():
                Circle(2)
            extrude(amount=-1, mode=Mode.SUBTRACT)
        self.assertEqual(features(body)[1]["face"], "query:face z=min one")

    def test_a_sketch_at_part_points_is_refused(self):
        def body(p):
            with Locations((5, 0)), BuildSketch():
                Circle(2)
        with self.assertRaises(NotSupported) as e:
            features(body)
        self.assertIn("workplane", str(e.exception))

    def test_bad_workplanes(self):
        for args in ((Plane.XY, Plane.XZ), (42,)):
            with self.assertRaises(NotSupported):
                features(lambda p, a=args: BuildSketch(*a).__enter__())


class Pending(unittest.TestCase):
    def test_outside_a_part(self):
        with self.assertRaises(NotSupported) as e:
            BuildSketch().__enter__()
        self.assertIn("builder mode", str(e.exception))

    def test_a_sketch_inside_a_sketch(self):
        def body(p):
            with BuildSketch(), BuildSketch():
                Circle(1)
        with self.assertRaises(NotSupported):
            features(body)

    def test_an_unused_sketch_is_refused_at_the_next_and_at_the_end(self):
        def two(p):
            with BuildSketch():
                Circle(1)
            with BuildSketch():
                Circle(2)
        with self.assertRaises(NotSupported) as e:
            features(two)
        self.assertIn("isn't used yet", str(e.exception))

        def unused(p):
            Box(1, 1, 1)
            with BuildSketch():
                Circle(1)
        with self.assertRaises(NotSupported) as e:
            features(unused)
        self.assertIn("extrude or revolve it", str(e.exception))

    def test_an_empty_sketch(self):
        def body(p):
            with BuildSketch():
                pass
        with self.assertRaises(NotSupported) as e:
            features(body)
        self.assertIn("no shapes", str(e.exception))

    def test_extrude_with_no_sketch(self):
        with self.assertRaises(NotSupported) as e:
            features(lambda p: extrude(amount=3))
        self.assertIn("no sketch", str(e.exception))

    def test_shapes_and_primitives_in_the_wrong_builder(self):
        with self.assertRaises(NotSupported):
            features(lambda p: Rectangle(1, 1))

        def body(p):
            with BuildSketch():
                Box(1, 1, 1)
        with self.assertRaises(NotSupported):
            features(body)


class Shapes(unittest.TestCase):
    def test_a_rectangle_is_four_held_points_and_its_lines(self):
        def body(p):
            w = Param("w", 40)
            Rectangle(w, 20)
        s = sketch_of(body)
        a, b = "(w / 2)", "(-(w / 2))"
        want = ORIGIN + held("rect1-p1", b, "-10 mm") + held("rect1-p2", a, "-10 mm") \
            + held("rect1-p3", a, "10 mm") + held("rect1-p4", b, "10 mm") + [
                add("line", "rect1-l1", start="rect1-p1", end="rect1-p2"),
                add("line", "rect1-l2", start="rect1-p2", end="rect1-p3"),
                add("line", "rect1-l3", start="rect1-p3", end="rect1-p4"),
                add("line", "rect1-l4", start="rect1-p4", end="rect1-p1")]
        self.assertEqual(s["ops"], want)

    def test_align_and_rotation(self):
        s = sketch_of(lambda p: Rectangle(10, 4, align=(Align.MIN, Align.MIN)))
        self.assertEqual(s["ops"][2]["at"], ["0 mm", "0 mm"])
        self.assertEqual(s["ops"][8]["at"], ["10 mm", "4 mm"])
        s = sketch_of(lambda p: Rectangle(10, 4, rotation=90))
        self.assertEqual(s["ops"][2]["at"], ["2 mm", "-5 mm"])
        with self.assertRaises(NotSupported):
            sketch_of(lambda p: Rectangle(10, 4, rotation=30))

    def test_a_circle_is_a_held_centre_and_a_radius(self):
        s = sketch_of(lambda p: Circle(Param("r", 5)))
        self.assertEqual(s["ops"], ORIGIN + held("circle1-c", "0 mm", "0 mm") + [
            add("circle", "circle1", center="circle1-c", r="r"),
            add("radius", "circle1-r", a="circle1", value="r")])
        s = sketch_of(lambda p: Circle(5, align=(Align.MIN, Align.MIN)))
        self.assertEqual(s["ops"][2]["at"], ["5 mm", "5 mm"])

    def test_a_rounded_rectangle_holds_its_tangents_and_radii(self):
        s = sketch_of(lambda p: RectangleRounded(40, 26, 4))
        ops = s["ops"]
        kinds = [o["type"] for o in ops]
        self.assertEqual((kinds.count("point"), kinds.count("distance_x")), (13, 8))
        self.assertEqual((kinds.count("line"), kinds.count("arc"), kinds.count("radius")),
                         (4, 4, 4))
        by = {o["id"]: o for o in ops}
        self.assertEqual(by["rrect1-p1"]["at"], ["-16 mm", "-13 mm"])
        self.assertEqual(by["rrect1-c1"]["at"], ["16 mm", "-9 mm"])
        self.assertNotIn("rrect1-c1-x", by)
        self.assertEqual(by["rrect1-a1"],
                         add("arc", "rrect1-a1", center="rrect1-c1", start="rrect1-p2",
                             end="rrect1-p3"))
        self.assertEqual(by["rrect1-a4"]["end"], "rrect1-p1")
        self.assertEqual(by["rrect1-a4-r"]["value"], "4 mm")

    def test_polygons_centre_on_their_box(self):
        s = sketch_of(lambda p: Polygon((0, 0), (10, 0), (10, 4)))
        self.assertEqual([o["at"] for o in s["ops"] if o["type"] == "point"][1:],
                         [["-5 mm", "-2 mm"], ["5 mm", "-2 mm"], ["5 mm", "2 mm"]])
        s = sketch_of(lambda p: Polygon([(0, 0), (10, 0), (10, 4)], align=None))
        self.assertEqual(s["ops"][2]["at"], ["0 mm", "0 mm"])

        def expr(p):
            Polygon((0, 0), (Param("w", 3), 0), (0, 3))
        with self.assertRaises(NotSupported) as e:
            sketch_of(expr)
        self.assertIn("align=None", str(e.exception))
        with self.assertRaises(NotSupported):
            sketch_of(lambda p: Polygon((0, 0), (1, 0)))

    def test_polyline_closes_or_is_refused(self):
        s = sketch_of(lambda p: Polyline((0, 0), (10, 0), (0, 4), close=True))
        self.assertEqual(s["ops"][2]["at"], ["0 mm", "0 mm"])
        with self.assertRaises(NotSupported) as e:
            sketch_of(lambda p: Polyline((0, 0), (10, 0), (0, 4)))
        self.assertIn("close=True", str(e.exception))

    def test_a_subtracted_shape_is_an_inner_loop_and_other_modes_refused(self):
        def body(p):
            Rectangle(20, 20)
            Circle(3, mode=Mode.SUBTRACT)
        s = sketch_of(body)
        self.assertIn("circle1", {o["id"] for o in s["ops"]})
        with self.assertRaises(NotSupported):
            sketch_of(lambda p: Circle(3, mode=Mode.INTERSECT))

    def test_circles_on_a_polar_bolt_circle(self):
        def body(p):
            with PolarLocations(20, 6):
                Circle(3)
        s = sketch_of(body)
        centres = [o["at"] for o in s["ops"] if o["type"] == "point"][1:]
        self.assertEqual(len(centres), 6)
        self.assertEqual(centres[0], ["20 mm", "0 mm"])
        self.assertEqual(centres[1], ["(20 mm * cos(60 deg))", "(20 mm * sin(60 deg))"])

        def turned(p):
            with PolarLocations(20, 6):
                Rectangle(2, 4)
        with self.assertRaises(NotSupported):
            sketch_of(turned)

    def test_shapes_at_sketch_locations(self):
        def body(p):
            with Locations((10, 0), (-10, 0)):
                Circle(2)
        s = sketch_of(body)
        by = {o["id"]: o for o in s["ops"]}
        self.assertEqual((by["circle1-c"]["at"], by["circle2-c"]["at"]),
                         (["10 mm", "0 mm"], ["-10 mm", "0 mm"]))


class Extrude(unittest.TestCase):
    def test_the_first_extrude_founds_the_part(self):
        with self.assertRaises(NotSupported) as e:
            features(lambda p: (BuildSketch().__enter__(), Circle(3)))
        self.assertIn("never closed", str(e.exception))

        def body(p):
            with BuildSketch():
                Circle(3)
            extrude(amount=10)
        f = features(body)
        self.assertEqual(f[1], {"id": "extrude1", "type": "extrude", "sketch": "sketch1",
                                "extent": {"length": "10 mm"}})

    def test_a_negative_cut_reverses(self):
        def body(p):
            Box(20, 20, 20)
            with BuildSketch(p.faces().sort_by(Axis.Z).last):
                Circle(3)
            extrude(amount=-8, mode=Mode.SUBTRACT, label="pocket")
        self.assertEqual(features(body)[2],
                         {"id": "pocket", "type": "extrude", "sketch": "sketch1",
                          "extent": {"length": "8 mm"}, "reverse": True, "operation": "cut",
                          "targets": ["box1"]})

    def test_a_negated_param_reverses_too(self):
        def body(p):
            Box(20, 20, 20)
            t = Param("t", 8)
            with BuildSketch(p.faces().sort_by(Axis.Z).last):
                Circle(3)
            extrude(amount=-t, mode=Mode.SUBTRACT)
            with BuildSketch(p.faces().sort_by(Axis.Z).first):
                Circle(2)
            extrude(amount=-(t + 2) * 1, mode=Mode.SUBTRACT)
        f = features(body)
        self.assertEqual((f[2]["extent"], f[2].get("reverse")), ({"length": "t"}, True))
        # A sign inside a larger expression is ryucad's to evaluate: as written.
        self.assertEqual((f[4]["extent"], f[4].get("reverse")),
                         ({"length": "((-(t + 2 mm)) * 1)"}, None))

    def test_both_is_symmetric_twice_the_amount(self):
        def body(p):
            t = Param("t", 4)
            with BuildSketch():
                Circle(3)
            extrude(amount=t, both=True)
        self.assertEqual(features(body)[1]["extent"],
                         {"type": "symmetric", "length": "(2 * t)"})

    def test_what_extrude_refuses(self):
        for kwargs, word in (({"amount": 1, "taper": 5}, "draft"),
                             ({"amount": 1, "until": "next"}, "up_to"),
                             ({"amount": 1, "dir": (1, 0, 0)}, "normal"),
                             ({}, "amount=")):
            def body(p, k=kwargs):
                with BuildSketch():
                    Circle(3)
                extrude(**k)
            with self.assertRaises(NotSupported) as e:
                features(body)
            self.assertIn(word, str(e.exception))


class Revolve(unittest.TestCase):
    def shaft(self, plane, axis, **kwargs):
        def body(p):
            with BuildSketch(plane):
                Rectangle(10, 20, align=(Align.MIN, Align.MIN))
            revolve(axis=axis, **kwargs)
        return features(body)

    def test_about_an_axis_in_the_plane_through_a_construction_line(self):
        s, r = self.shaft(Plane.XZ, Axis.Z)
        self.assertEqual(s["ops"][-7:], held("axis-a", "0 mm", "0 mm")
                         + held("axis-b", "0 mm", "10 mm")
                         + [add("line", "axis", start="axis-a", end="axis-b",
                                construction=True)])
        self.assertEqual(r, {"id": "revolve1", "type": "revolve", "sketch": "sketch1",
                             "axis": "axis", "angle": "full"})
        _, r = self.shaft(Plane.XY, Axis.X, revolution_arc=90)
        self.assertEqual(r["angle"], "90 deg")
        s, _ = self.shaft(Plane.XY, Axis((0, 5, 0), (-1, 0, 0)))
        self.assertEqual([o["at"] for o in s["ops"] if o["type"] == "point" and o["id"].startswith("axis-")],
                         [["0 mm", "5 mm"], ["-10 mm", "5 mm"]])

    def test_an_axis_off_the_plane_is_refused(self):
        with self.assertRaises(NotSupported) as e:
            self.shaft(Plane.XY, Axis.Z)
        self.assertIn("doesn't lie in", str(e.exception))
        with self.assertRaises(NotSupported):
            self.shaft(Plane.XY.offset(3), Axis.X)

    def test_a_face_sketch_is_refused(self):
        def body(p):
            Box(10, 10, 10)
            with BuildSketch(p.faces().sort_by(Axis.Z).last):
                Circle(1)
            revolve(axis=Axis.X)
        with self.assertRaises(NotSupported):
            features(body)


if __name__ == "__main__":
    unittest.main()
