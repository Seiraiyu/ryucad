"""BuildPart: ids, labels, the raw escape and the ensure op."""

import os
import shutil
import sys
import tempfile
import unittest

import ryucad
from ryucad.build import Box, BuildPart, NotSupported, Param
from support import FAKE

from build_support import Recorder


class Builder(unittest.TestCase):
    def test_ids_count_per_kind_and_labels_win(self):
        p = BuildPart("p", session=Recorder(), take_over=True)
        self.assertEqual([p.next_id("box"), p.next_id("box"), p.next_id("fillet")],
                         ["box1", "box2", "fillet1"])
        for i in ("box1", "box2", "fillet1"):
            p.append({"id": i, "type": "x"})
        self.assertEqual(p.next_id("box", "base"), "base")
        p.append({"id": "box4", "type": "box"})
        self.assertEqual(p.next_id("box"), "box3")
        self.assertEqual(p.next_id("box"), "box5")
        with self.assertRaises(NotSupported):
            p.next_id("box", "box1")
        with self.assertRaises(NotSupported):
            p.next_id("box", "Base")

    def test_bad_part_and_unit(self):
        with self.assertRaises(NotSupported):
            BuildPart("My Part")
        with self.assertRaises(NotSupported):
            BuildPart("p", unit="deg")

    def test_add_keeps_or_makes_its_id(self):
        p = BuildPart("p", session=Recorder(), take_over=True)
        self.assertEqual(p.add({"type": "shell", "thickness": "1 mm"}), "shell1")
        self.assertEqual(p.add({"type": "shell", "id": "wall"}), "wall")
        self.assertEqual(p.features[0], {"type": "shell", "thickness": "1 mm", "id": "shell1"})
        self.assertEqual(p.last, "wall")
        with self.assertRaises(NotSupported):
            p.add({"thickness": "1 mm"})

    def test_the_ensure_op(self):
        p = BuildPart("p", session=Recorder(), take_over=True)
        with p:
            Param("t", 12)
            p.add({"type": "box", "id": "b", "params": {"x": "t", "y": "t", "z": "t"}})
        self.assertEqual(p.ensure_op(), {"method": "part.ensure", "params": {
            "part": "p", "params": {"t": "12 mm"},
            "features": [{"type": "box", "id": "b", "params": {"x": "t", "y": "t", "z": "t"}}],
            "allow_no_effect": True}})

    def test_one_param_per_name(self):
        with self.assertRaises(NotSupported):
            with BuildPart("p", session=Recorder(), take_over=True):
                Param("t", 12)
                Param("t", 13)

    def test_nested_and_failed_blocks(self):
        s = Recorder()
        with self.assertRaises(NotSupported):
            with BuildPart("a", session=s, take_over=True), BuildPart("b", session=s, take_over=True):
                pass
        with self.assertRaises(ZeroDivisionError):
            with BuildPart("p", session=s, take_over=True) as p:
                p.add({"type": "box"})
                1 / 0
        self.assertEqual(s.sent, [])


class Folders(unittest.TestCase):
    def test_a_session_knows_its_folder(self):
        from support import fake

        with fake() as cad:
            self.assertEqual(cad.folder, os.getcwd())
        here = tempfile.mkdtemp(prefix="ryucad-build-folder-")
        try:
            with ryucad.connect(here, exe=[sys.executable, FAKE]) as cad:
                self.assertEqual(cad.folder, os.path.abspath(here))
                self.assertEqual(BuildPart("p", session=cad).project, os.path.abspath(here))
        finally:
            shutil.rmtree(here, ignore_errors=True)

    def test_a_recording_build_never_writes_into_the_working_folder(self):
        answer = {"ops": [{"result": {"features": {}}}],
                  "parts": {"p": {"status": "created", "revision": "r1"}}}
        s = Recorder(answer)
        with BuildPart("p", session=s, take_over=True):
            Box(1, 1, 1)
        self.assertTrue(os.path.exists(os.path.join(s.folder, ".ryucad-build", "p.json")))
        self.assertFalse(os.path.exists(os.path.join(os.getcwd(), ".ryucad-build")))


if __name__ == "__main__":
    unittest.main()
