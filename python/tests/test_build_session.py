"""ryucad.build against a real ryucad (RYUCAD_EXE), through the daemon and
in process, each test in a new project outside every Git repository (the
set-up is test_session's)."""

import math
import os
import unittest

import ryucad
import test_session as base
from ryucad.build import (
    Align,
    Axis,
    Box,
    BuildFailed,
    BuildPart,
    BuildSketch,
    Circle,
    CounterBoreHole,
    Cylinder,
    GeomType,
    GridLocations,
    HandEdited,
    Hole,
    Locations,
    Mode,
    Param,
    Plane,
    PolarLocations,
    Polygon,
    RectangleRounded,
    Select,
    extrude,
    fillet,
    revolve,
)

CEN, MIN = Align.CENTER, Align.MIN


def housing(p, t_value):
    """#1642's bake-off housing up to its fillets (its counterbore is 54.B's)."""
    t = Param("t", t_value)
    Box(100, 100, t, align=(CEN, CEN, MIN))
    fillet(p.edges().filter_by(Axis.Z), radius=10)
    Cylinder(radius=30, height=t + 40, align=(CEN, CEN, MIN))
    fillet(p.edges().filter_by(GeomType.CIRCLE).where(radius=30, z=t), radius=2)


BY_HAND = [
    {"id": "box1", "type": "box", "params": {"x": "100 mm", "y": "100 mm", "z": "t"},
     "align": ["center", "center", "min"]},
    {"id": "fillet1", "type": "fillet",
     "groups": [{"radius": "10 mm", "edges": ["query:edge parallel=z"]}]},
    {"id": "cylinder1", "type": "cylinder", "params": {"radius": "30 mm", "height": "(t + 40 mm)"},
     "operation": "join", "targets": ["box1"]},
    {"id": "fillet2", "type": "fillet", "groups": [
        {"radius": "2 mm", "edges": ["query:edge type=circle radius=30mm z=t"]}]},
]


def files(folder, part):
    root = os.path.join(folder, "parts", part)
    out = {}
    for here, _, names in os.walk(root):
        for n in names:
            if n == "part.json":
                continue
            path = os.path.join(here, n)
            with open(path, "rb") as f:
                out[os.path.relpath(path, root)] = f.read()
    return out


class ThroughTheDaemon(unittest.TestCase):
    no_daemon = False
    setUp = base.ThroughTheDaemon.setUp
    tearDown = base.ThroughTheDaemon.tearDown
    connect = base.ThroughTheDaemon.connect

    def part(self, cad, name="housing", **kw):
        return BuildPart(name, project=self.folder, session=cad, **kw)

    def test_the_housing_is_what_a_hand_written_ensure_is(self):
        with self.connect() as cad:
            with self.part(cad) as p:
                housing(p, 12)
            self.assertEqual(p.report.status, "created", p.report)
            self.assertEqual(p.report.failed, 0, p.report)
            self.assertTrue(p.report.check["passed"], p.report)
            before = files(self.folder, "housing")
            # The same features written by hand, sent to the same part (stable
            # names hash the part's name): nothing differs, byte for byte.
            answer = cad.batch([ryucad.op("part.ensure", part="housing", params={"t": "12 mm"},
                                          features=BY_HAND)])
            self.assertEqual(answer["parts"]["housing"]["status"], "unchanged", answer)
            self.assertEqual(answer["written"], 0, answer)
            self.assertEqual(files(self.folder, "housing"), before)
            self.assertEqual(p.report.volume, cad.call("mass", of="housing")["volume"]["value"])

    def test_again_writes_nothing_and_a_param_changes_its_dependents(self):
        with self.connect() as cad:
            with self.part(cad) as p:
                housing(p, 12)
            with self.part(cad) as again:
                housing(again, 12)
            self.assertEqual(again.report.status, "unchanged", again.report)
            with self.part(cad) as thicker:
                housing(thicker, 15)
            self.assertEqual(thicker.report.status, "updated", thicker.report)
            self.assertNotEqual(thicker.report.volume, p.report.volume)

    def test_a_hand_edit_is_refused_until_taken_over(self):
        with self.connect() as cad:
            with self.part(cad) as p:
                housing(p, 12)
            cad.call("feature.add", part="housing", type="box", id="extra",
                     params={"x": "1 mm", "y": "1 mm", "z": "1 mm"})
            with self.assertRaises(HandEdited) as e:
                with self.part(cad) as p:
                    housing(p, 12)
            self.assertEqual(e.exception.edits, {"extra": "deleted"})
            with self.part(cad, take_over=True) as p:
                housing(p, 12)
            self.assertEqual(p.report.status, "updated")
            extra = os.path.join(self.folder, "parts", "housing", "features", "extra.json")
            self.assertFalse(os.path.exists(extra))
            if not self.no_daemon:
                cad.undo()
                self.assertTrue(os.path.exists(extra))

    def test_an_existing_part_with_no_record_is_refused(self):
        with self.connect() as cad:
            cad.batch([ryucad.op("part.ensure", part="housing", params={"t": "12 mm"},
                                 features=BY_HAND + [{"id": "extra", "type": "box", "params": {
                                     "x": "1 mm", "y": "1 mm", "z": "1 mm"}}])])
            with self.assertRaises(HandEdited) as e:
                with self.part(cad) as p:
                    housing(p, 12)
            self.assertEqual(e.exception.features, {"extra": "deleted"})
            self.assertEqual(e.exception.edits, {"extra": "deleted"})
            self.assertIn("no record", str(e.exception))
            # The same part with nothing extra: unchanged, so it is recorded.
            cad.batch([ryucad.op("part.ensure", part="housing", params={"t": "12 mm"},
                                 features=BY_HAND)])
            with self.part(cad) as p:
                housing(p, 12)
            self.assertEqual(p.report.status, "unchanged")
            self.assertTrue(os.path.exists(os.path.join(self.folder, ".ryucad-build",
                                                        "housing.json")))

    def test_the_record_goes_to_the_sessions_project(self):
        with self.connect() as cad:
            with BuildPart("q", session=cad) as p:
                Box(1, 1, 1)
            self.assertEqual(p.report.status, "created")
            self.assertTrue(os.path.exists(os.path.join(self.folder, ".ryucad-build",
                                                        "q.json")))
            self.assertFalse(os.path.exists(os.path.join(os.getcwd(), ".ryucad-build", "q.json")))

    def test_last_refuses_a_tie_with_its_line(self):
        with self.connect() as cad:
            with self.assertRaises(ryucad.RyucadError) as e:
                with self.part(cad, name="tie", take_over=True) as p:
                    Box(10, 10, 10)
                    fillet(p.edges().sort_by(Axis.Z).last, 1)
        self.assertEqual(e.exception.code, "reference_query_ambiguous")
        self.assertRegex(str(e.exception), r"\(feature fillet1, test_build_session\.py:\d+\)")

    def test_select_last_reads_the_last_feature(self):
        with self.connect() as cad:
            with self.part(cad, name="steps") as p:
                Box(40, 40, 10, align=(CEN, CEN, MIN))
                Box(10, 10, 30, align=(CEN, CEN, MIN))
            self.assertEqual(cad.call("inspect", part="steps", edges="parallel=z")["count"], 8)
            with self.part(cad, name="steps") as p:
                Box(40, 40, 10, align=(CEN, CEN, MIN))
                Box(10, 10, 30, align=(CEN, CEN, MIN))
                fillet(p.edges(Select.LAST).filter_by(Axis.Z), 1)
            self.assertEqual(p.report.failed, 0, p.report)
            shown = cad.call("feature.show", part="steps", id="fillet1")
            self.assertEqual(len(shown["groups"][0]["edges"]), 4, shown)

    def test_a_cut_that_removes_nothing_warns_and_strict_fails(self):
        with self.connect() as cad:
            with self.part(cad, name="miss") as p:
                Box(10, 10, 10)
                Cylinder(1, 5, rotation=(0, 0, 0), align=(CEN, CEN, MIN), mode=Mode.SUBTRACT,
                         label="far")
                p.features[-1]["placement"] = {"origin": ["50 mm", "0 mm", "0 mm"]}
            codes = [w.get("code") for w in p.report.warnings]
            self.assertIn("feature_no_effect", codes, p.report)
            self.assertIn("far", str(p.report))
            with self.assertRaises(BuildFailed):
                with self.part(cad, name="miss", strict=True) as p:
                    Box(10, 10, 10)
                    Cylinder(1, 5, align=(CEN, CEN, MIN), mode=Mode.SUBTRACT, label="far")
                    p.features[-1]["placement"] = {"origin": ["50 mm", "0 mm", "0 mm"]}

    def test_doctor_and_check_leave_the_record_alone(self):
        with self.connect() as cad:
            with self.part(cad) as p:
                housing(p, 12)
            self.assertTrue(os.path.exists(os.path.join(self.folder, ".ryucad-build",
                                                        "housing.json")))
            doctor = cad.call("doctor")
            self.assertNotIn("unknown_file", str(doctor))
            self.assertNotIn(".ryucad-build", str(doctor))
            self.assertTrue(cad.call("check")["passed"])


def whole_housing(p, t_value):
    """#1642's bake-off housing, its counterbore at the top face's centre."""
    housing(p, t_value)
    top = p.faces().sort_by(Axis.Z).last
    with Locations(top):
        CounterBoreHole(radius=15, counter_bore_radius=23.5, counter_bore_depth=14)


def _held(eid, x, y):
    return [{"op": "add", "type": "point", "id": eid, "at": [x, y]},
            {"op": "add", "type": "distance_x", "id": f"{eid}-x", "a": "o", "b": eid,
             "value": x},
            {"op": "add", "type": "distance_y", "id": f"{eid}-y", "a": "o", "b": eid,
             "value": y}]


WHOLE_BY_HAND = BY_HAND + [
    {"id": "hole1-at", "type": "sketch", "face": "query:face z=max one", "face_origin": "centre",
     "ops": [{"op": "add", "type": "point", "id": "o", "at": ["0 mm", "0 mm"]},
             {"op": "add", "type": "fix", "id": "o-fix", "a": "o"}] + _held("h1", "0 mm", "0 mm")},
    {"id": "hole1", "type": "hole", "sketch": "hole1-at", "points": ["h1"], "form": "counterbore",
     "counterbore": {"diameter": "47 mm", "depth": "14 mm"}, "diameter": "30 mm",
     "depth": "through_all"},
]


def housing_volume(t):
    """The whole housing in closed form, mm^3: the flange less its four R10
    corners, the boss above it, the R2 root fillet by Pappus, less the bore
    through and the counterbore."""
    flange = t * (100 * 100 - 4 * 100 * (1 - math.pi / 4))
    boss = math.pi * 30**2 * 40
    area = 4 * (1 - math.pi / 4)
    centroid = 2 * (10 - 3 * math.pi) / (3 * (4 - math.pi))
    root = area * 2 * math.pi * (30 + centroid)
    bore = math.pi * 15**2 * (t + 40)
    counterbore = math.pi * (23.5**2 - 15**2) * 14
    return flange + boss + root - bore - counterbore


def mm3(report):
    return float(report.volume.split()[0])


class Sketched(unittest.TestCase):
    """ryucad 54.B: the whole housing, a grid of holes, a revolve, a pocket."""

    no_daemon = False
    setUp = base.ThroughTheDaemon.setUp
    tearDown = base.ThroughTheDaemon.tearDown
    connect = base.ThroughTheDaemon.connect

    def part(self, cad, name, **kw):
        return BuildPart(name, project=self.folder, session=cad, **kw)

    def test_the_whole_bake_off_housing(self):
        # Not #1642's 170,752.7767 / 197,611.2725 mm^3: those are of the
        # bake-off's own part, which had more than this script (its gap
        # grows by four 9 mm bolt holes' area per mm of t).
        with self.connect() as cad:
            for t, want in ((12, "181081.6214 mm^3"), (15, "208703.5241 mm^3")):
                with self.part(cad, "housing", strict=True) as p:
                    whole_housing(p, t)
                self.assertEqual(p.report.volume, want, p.report)
                self.assertAlmostEqual(mm3(p.report), housing_volume(t), delta=0.1)
                self.assertTrue(p.report.check["passed"], p.report)
            before = files(self.folder, "housing")
            answer = cad.batch([ryucad.op("part.ensure", part="housing", params={"t": "15 mm"},
                                          features=WHOLE_BY_HAND)])
            self.assertEqual(answer["parts"]["housing"]["status"], "unchanged", answer)
            self.assertEqual(answer["written"], 0, answer)
            self.assertEqual(files(self.folder, "housing"), before)

    def test_a_plate_with_a_grid_of_holes(self):
        with self.connect() as cad:
            with self.part(cad, "plate", strict=True) as p:
                w = Param("w", 120)
                Box(w, 120, 10)
                with GridLocations(10, 10, 10, 10):
                    Hole(2)
            self.assertAlmostEqual(mm3(p.report), 120 * 120 * 10 - 100 * math.pi * 4 * 10,
                                   delta=0.01)
            self.assertEqual([f["type"] for f in p.features], ["box", "sketch", "hole"])
            holes = cad.call("inspect", part="plate", faces="type=cylinder radius=2mm")
            self.assertEqual(holes["count"], 100, holes)

    def test_a_revolved_shaft(self):
        with self.connect() as cad:
            with self.part(cad, "shaft", strict=True) as p:
                with BuildSketch(Plane.XZ):
                    Polygon((0, 0), (10, 0), (10, 20), (5, 20), (5, 40), (0, 40), align=None)
                revolve(axis=Axis.Z)
            # Pappus, or two cylinders: R10 x 20 and R5 x 20.
            self.assertAlmostEqual(mm3(p.report), math.pi * (100 * 20 + 25 * 20), delta=0.01)

    def test_circles_on_a_bolt_circle_in_a_sketch(self):
        with self.connect() as cad:
            with self.part(cad, "flange", strict=True) as p:
                with BuildSketch():
                    Circle(50)
                    with PolarLocations(40, 6):
                        Circle(4, mode=Mode.SUBTRACT)
                extrude(amount=10)
            self.assertAlmostEqual(mm3(p.report), math.pi * (2500 - 6 * 16) * 10, delta=0.01)

    def test_a_rounded_pocket(self):
        with self.connect() as cad:
            volumes = []
            for width in (80, 90):
                with self.part(cad, "manifold", strict=True) as p:
                    Box(Param("w", width), 50, 24, align=(MIN, MIN, MIN))
                    with BuildSketch(p.faces().sort_by(Axis.Z).last):
                        RectangleRounded(40, 26, 4)
                    extrude(amount=-8, mode=Mode.SUBTRACT)
                rounds = cad.call("inspect", part="manifold", faces="type=cylinder radius=4mm")
                self.assertEqual(rounds["count"], 4, rounds)
                volumes.append(mm3(p.report))
            pocket = (40 * 26 - 4 * 16 * (1 - math.pi / 4)) * 8
            self.assertAlmostEqual(volumes[0], 80 * 50 * 24 - pocket, delta=0.01)
            self.assertAlmostEqual(volumes[1] - volumes[0], 10 * 50 * 24, delta=0.01)


class SketchedInProcess(Sketched):
    no_daemon = True


class InProcess(ThroughTheDaemon):
    no_daemon = True


ThroughTheDaemon = unittest.skipUnless(base.EXE, "RYUCAD_EXE names no ryucad")(ThroughTheDaemon)
InProcess = unittest.skipUnless(base.EXE, "RYUCAD_EXE names no ryucad")(InProcess)
Sketched = unittest.skipUnless(base.EXE, "RYUCAD_EXE names no ryucad")(Sketched)
SketchedInProcess = unittest.skipUnless(base.EXE, "RYUCAD_EXE names no ryucad")(
    SketchedInProcess)


if __name__ == "__main__":
    unittest.main()
