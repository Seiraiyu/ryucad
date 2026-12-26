"""build(): one batch of one part.ensure; build_all one batch of many."""

import unittest
from unittest import mock

import ryucad
from ryucad.build import Box, BuildPart, NotSupported, build_all, fillet
from ryucad.build import Axis

from build_support import Recorder


class Build(unittest.TestCase):
    def test_one_batch_of_one_ensure(self):
        s = Recorder()
        with BuildPart("p", session=s, take_over=True) as p:
            Box(10, 10, 10)
            fillet(p.edges().filter_by(Axis.Z), 1)
        batches = [x for x in s.sent if x[0] == "batch"]
        self.assertEqual(len(batches), 1)
        self.assertEqual(batches[0][1], {"ops": [p.ensure_op()]})

    def test_build_all_is_one_batch(self):
        s = Recorder()
        a, b = BuildPart("a", session=s, take_over=True), BuildPart("b", session=s,
                                                                   take_over=True)
        with mock.patch.object(BuildPart, "build"):
            with a:
                Box(1, 1, 1)
            with b:
                Box(2, 2, 2)
        build_all([a, b])
        batches = [x for x in s.sent if x[0] == "batch"]
        self.assertEqual(len(batches), 1)
        self.assertEqual([o["params"]["part"] for o in batches[0][1]["ops"]], ["a", "b"])
        c = BuildPart("c", session=Recorder())
        c.features.append({"id": "x", "type": "box"})
        with self.assertRaises(NotSupported):
            build_all([a, c])

    def test_a_session_is_opened_and_closed_when_none_is_given(self):
        s = Recorder()
        s.close = mock.Mock()
        with mock.patch("ryucad._session.connect", return_value=s) as connect:
            with BuildPart("p", project="~/work", take_over=True):
                Box(1, 1, 1)
        connect.assert_called_once()
        self.assertFalse(connect.call_args.args[0].startswith("~"))
        s.close.assert_called_once()

    def test_a_refusal_names_its_feature(self):
        refusal = ryucad.RyucadError("reference_query_ambiguous", "two match",
                                     {"pointer": "/ops/0/params/features/1/groups/0/edges/0"})
        with self.assertRaises(ryucad.RyucadError) as e:
            with BuildPart("p", session=Recorder(refusal), take_over=True) as p:
                Box(1, 1, 1)
                fillet(p.edges().filter_by(Axis.Z), 1)
        self.assertIn("(feature fillet1", str(e.exception))

    def test_an_empty_part_is_refused(self):
        with self.assertRaises(NotSupported):
            with BuildPart("p", session=Recorder()):
                pass


if __name__ == "__main__":
    unittest.main()
