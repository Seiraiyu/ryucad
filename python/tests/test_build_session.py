"""ryucad.build against a real ryucad (RYUCAD_EXE), through the daemon and
in process, each test in a new project outside every Git repository (the
set-up is test_session's)."""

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
    Cylinder,
    GeomType,
    HandEdited,
    Mode,
    Param,
    Select,
    fillet,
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


class InProcess(ThroughTheDaemon):
    no_daemon = True


ThroughTheDaemon = unittest.skipUnless(base.EXE, "RYUCAD_EXE names no ryucad")(ThroughTheDaemon)
InProcess = unittest.skipUnless(base.EXE, "RYUCAD_EXE names no ryucad")(InProcess)


if __name__ == "__main__":
    unittest.main()
