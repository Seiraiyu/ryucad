"""The build report, strict, and script lines in messages."""

import unittest

import ryucad
from ryucad.build import Axis, Box, BuildFailed, BuildPart, fillet

from build_support import Recorder

ANSWER = {
    "ops": [{"method": "part.ensure", "result": {"features": {"box1": "created",
                                                               "fillet1": "created"}}}],
    "parts": {"p": {"status": "created", "revision": "0123456789abcdef"}},
    "rebuild": {"parts": [{"part": "p", "features": [
        {"id": "box1", "ok": True},
        {"id": "fillet1", "ok": True, "warnings": [
            {"code": "feature_no_effect", "part": "p", "message": "the tool changed nothing"}]},
    ]}], "failed": 0},
}
MASS = {"volume": {"value": "1000 mm^3"}}
INSPECT = {"bodies": [{"bounds": {"min": [-5, -5, -5], "max": [5, 5, 5]}}]}
CHECK = {"passed": True, "errors": 0, "warnings": 0}


def build(*answers, **kw):
    s = Recorder(*answers)
    p = BuildPart("p", session=s, take_over=True, **kw)
    with p:
        Box(10, 10, 10)
        fillet(p.edges().filter_by(Axis.Z), 1)
    return p, s


class Reports(unittest.TestCase):
    def test_the_report(self):
        p, s = build(ANSWER, MASS, INSPECT, CHECK)
        self.assertEqual(s.methods(), ["batch", "mass", "inspect", "check"])
        r = p.report
        self.assertEqual((r.status, r.volume, r.failed), ("created", "1000 mm^3", 0))
        self.assertEqual(r.features, {"box1": "created", "fillet1": "created"})
        line = r.lines["fillet1"]
        self.assertRegex(line, r"^test_build_report\.py:\d+$")
        self.assertEqual(str(r), "\n".join([
            "p: created at 0123456789ab",
            "  volume 1000 mm^3",
            "  bounds [-5, -5, -5] .. [5, 5, 5]",
            "  check passed (0 errors, 0 warnings)",
            f"  warning feature_no_effect: the tool changed nothing (fillet1, {line})",
        ]))

    def test_an_unchanged_part_reads_its_rebuild(self):
        unchanged = {"ops": ANSWER["ops"], "parts": {"p": {"status": "unchanged",
                                                           "revision": "0123"}}}
        with self.assertRaises(BuildFailed):
            build(unchanged, ANSWER["rebuild"], MASS, INSPECT, CHECK, strict=True)

    def test_strict_fails_on_no_effect(self):
        with self.assertRaises(BuildFailed) as e:
            build(ANSWER, MASS, INSPECT, CHECK, strict=True)
        self.assertIn("feature_no_effect", str(e.exception))
        self.assertEqual(e.exception.report.status, "created")

    def test_a_failed_feature_fails_the_build(self):
        failed = {**ANSWER, "rebuild": {"parts": [{"part": "p", "features": [
            {"id": "box1", "ok": True}, {"id": "fillet1", "ok": False}]}], "failed": 1}}
        check = ryucad.RyucadError("check_failed", "no", {"errors": 2})
        with self.assertRaises(BuildFailed) as e:
            build(failed, MASS, INSPECT, check)
        self.assertEqual(e.exception.report.failed, 1)
        self.assertEqual(e.exception.report.check["passed"], False)

    def test_what_fails_because_of_another_is_counted(self):
        # The part's rebuild can't be read: the batch's warnings count.
        warnings = [
            {"code": "feature_failed", "part": "p", "feature": "fillet1", "message": "too big",
             "dependents": {"count": 3, "first": ["a", "b", "c"]}},
            {"code": "feature_failed", "part": "p", "feature": "box1", "message": "no"},
            {"code": "feature_failed", "part": "q", "feature": "box1", "message": "no",
             "dependents": {"count": 7, "first": []}},
        ]
        answer = {**ANSWER, "rebuild": None, "warnings": warnings}
        gone = ryucad.RyucadError("io", "no")
        with self.assertRaises(BuildFailed) as e:
            build(answer, gone, MASS, INSPECT, CHECK)
        self.assertEqual(e.exception.report.failed, 5)

    def test_a_refusal_names_its_script_line(self):
        refusal = ryucad.RyucadError("reference_query_ambiguous", "two match",
                                     {"pointer": "/ops/0/params/features/1/groups/0/edges/0"})
        with self.assertRaises(ryucad.RyucadError) as e:
            build(refusal)
        self.assertRegex(str(e.exception), r"\(feature fillet1, test_build_report\.py:\d+\)")


if __name__ == "__main__":
    unittest.main()
