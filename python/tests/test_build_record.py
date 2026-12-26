"""The ownership record: expected_revision from it, HandEdited when the
part changed outside the script, take_over to build anyway."""

import json
import os
import shutil
import tempfile
import unittest

import ryucad
from ryucad.build import Box, BuildPart, HandEdited, NotSupported

from build_support import Recorder


def written(part, revision, features):
    return {"ops": [{"method": "part.ensure", "result": {"features": features}}],
            "parts": {part: {"status": "updated", "revision": revision}}}


def dry(part, status, features):
    return {"ops": [{"method": "part.ensure", "result": {"features": features}}],
            "parts": {part: {"status": status}}, "dry_run": True}


class Record(unittest.TestCase):
    def setUp(self):
        self.project = tempfile.mkdtemp(prefix="ryucad-build-")
        self.file = os.path.join(self.project, ".ryucad-build", "p.json")

    def tearDown(self):
        shutil.rmtree(self.project, ignore_errors=True)

    def build(self, session, **kw):
        session.folder = self.project
        with BuildPart("p", session=session, **kw):
            Box(1, 1, 1)

    def record(self, revision="r1"):
        os.makedirs(os.path.dirname(self.file), exist_ok=True)
        with open(self.file, "w") as f:
            json.dump({"part": "p", "revision": revision, "features": ["box1"]}, f)

    def test_a_new_part_is_built_and_recorded(self):
        s = Recorder(dry("p", "created", {"box1": "created"}), written("p", "r1", {}))
        self.build(s)
        self.assertEqual([p.get("dry_run", False) for m, p in s.sent if m == "batch"],
                         [True, False])
        self.assertNotIn("expected_revision", s.sent[1][1]["ops"][0]["params"])
        with open(self.file, "rb") as f:
            self.assertEqual(f.read(), b'{\n  "features": [\n    "box1"\n  ],\n'
                                       b'  "part": "p",\n  "revision": "r1"\n}\n')

    def test_a_record_is_the_expected_revision(self):
        self.record("r1")
        s = Recorder(written("p", "r2", {}))
        self.build(s)
        self.assertEqual(s.sent[0][1]["ops"][0]["params"]["expected_revision"], "r1")
        with open(self.file) as f:
            self.assertEqual(json.load(f)["revision"], "r2")

    def test_a_hand_edit_is_refused_and_named(self):
        self.record("r1")
        conflict = ryucad.Conflict("conflict", "changed", {"op": 0})
        s = Recorder(conflict, dry("p", "updated", {"box1": "updated",
                                                    "chamfer1": "deleted"}))
        with self.assertRaises(HandEdited) as e:
            self.build(s)
        self.assertEqual(e.exception.features, {"box1": "updated", "chamfer1": "deleted"})
        self.assertEqual(e.exception.edits, {"chamfer1": "deleted"})
        self.assertIn("chamfer1 would be deleted (not the script's)", str(e.exception))
        self.assertIn("take_over=True", str(e.exception))
        with open(self.file) as f:
            self.assertEqual(json.load(f)["revision"], "r1")

    def test_no_record_over_an_existing_part(self):
        s = Recorder(dry("p", "unchanged", {"box1": "unchanged"}), written("p", "r1", {}))
        self.build(s)
        self.assertTrue(os.path.exists(self.file))
        os.remove(self.file)
        s = Recorder(dry("p", "updated", {"box1": "updated"}))
        with self.assertRaises(HandEdited) as e:
            self.build(s)
        self.assertIn("no record", str(e.exception))
        self.assertEqual(e.exception.edits, {})
        self.assertEqual(len(s.sent), 1)

    def test_take_over_builds_anyway(self):
        self.record("r1")
        s = Recorder(written("p", "r9", {}))
        self.build(s, take_over=True)
        self.assertEqual([m for m in s.methods() if m == "batch"], ["batch"])
        self.assertNotIn("expected_revision", s.sent[0][1]["ops"][0]["params"])
        with open(self.file) as f:
            self.assertEqual(json.load(f)["revision"], "r9")

    def test_the_record_goes_to_the_sessions_project_root(self):
        open(os.path.join(self.project, "ryucad.json"), "w").close()
        sub = os.path.join(self.project, "parts")
        os.makedirs(sub)
        s = Recorder(dry("p", "created", {}), written("p", "r1", {}), folder=sub)
        with BuildPart("p", session=s):
            Box(1, 1, 1)
        self.assertTrue(os.path.exists(self.file))
        self.assertFalse(os.path.exists(os.path.join(os.getcwd(), ".ryucad-build", "p.json")))

    def test_a_project_that_isnt_the_sessions_is_refused(self):
        with self.assertRaises(NotSupported):
            BuildPart("p", project=os.path.join(self.project, "elsewhere"),
                      session=Recorder(folder=self.project))
        same = BuildPart("p", project=self.project, session=Recorder(folder=self.project))
        self.assertEqual(same.project, os.path.abspath(self.project))

    def test_a_failed_batch_keeps_the_old_record(self):
        self.record("r1")
        s = Recorder(ryucad.RyucadError("invalid_param", "no"))
        with self.assertRaises(ryucad.RyucadError):
            self.build(s)
        with open(self.file) as f:
            self.assertEqual(json.load(f)["revision"], "r1")


if __name__ == "__main__":
    unittest.main()
