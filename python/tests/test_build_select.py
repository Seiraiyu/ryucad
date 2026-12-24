"""Selectors as queries: every row of design 1684's table, and every
selector a query can't say refused when it is said."""

import unittest

from ryucad.build import (
    Axis,
    Box,
    BuildPart,
    Cylinder,
    GeomType,
    NotExpressible,
    NotSupported,
    Param,
    Plane,
    Select,
)
from ryucad.build._select import queries, render

from build_support import Recorder


class Selectors(unittest.TestCase):
    def setUp(self):
        self.p = BuildPart("p", session=Recorder(), take_over=True)

    def test_the_designs_table(self):
        e, f = self.p.edges(), self.p.faces()
        self.assertEqual(e.filter_by(Axis.Z).queries(), ["query:edge parallel=z"])
        self.assertEqual(f.filter_by(Axis.Z).queries(),
                         ["query:face normal=+z", "query:face normal=-z"])
        self.assertEqual(f.filter_by(Plane.XY).queries(), f.filter_by(Axis.Z).queries())
        self.assertEqual(e.filter_by(GeomType.CIRCLE).queries(), ["query:edge type=circle"])
        self.assertEqual(f.filter_by(GeomType.BSPLINE).queries(), ["query:face type=nurbs"])
        self.assertEqual(f.sort_by(Axis.Z).last.queries(), ["query:face z=max one"])
        self.assertEqual(f.sort_by(Axis.Z)[-1].queries(), ["query:face z=max one"])
        self.assertEqual(f.sort_by(Axis.X).first.queries(), ["query:face x=min one"])
        self.assertEqual(f.sort_by(Axis.Y)[0].queries(), ["query:face y=min one"])
        self.assertEqual(f.sort_by(Axis.Z, reverse=True).last.queries(),
                         ["query:face z=min one"])

    def test_where_says_ryucads_terms(self):
        with self.p:
            t = Param("t", 12)
            sel = (self.p.edges().filter_by(GeomType.CIRCLE)
                   .where(radius=30, z=t, normal=None, axis=Axis.Z))
            self.assertEqual(sel.queries(),
                             ["query:edge type=circle radius=30mm z=t axis=z"])
            self.assertEqual(self.p.edges().where(z=t + 40).query(),
                             "query:edge z=(t + 40 mm)")
            self.assertEqual(self.p.faces().where(normal=[0, 1, 1], x="max", length="2 in")
                             .query(), "query:face length=(2 in) x=max normal=[0, 1, 1]")
            self.assertEqual(self.p.faces().where(normal=Axis.Z, feature="boss").query(),
                             "query:face normal=+z feature=boss")
            self.p.add({"type": "box", "id": "b"})

    def test_select_last_names_the_last_feature(self):
        with self.assertRaises(NotSupported):
            self.p.edges(Select.LAST)
        with self.p:
            Box(10, 10, 10)
            Cylinder(2, 20)
            self.assertEqual(self.p.edges(Select.LAST).query(),
                             "query:edge feature=cylinder1")
            self.p.add({"type": "box", "id": "x"})

    def test_what_a_query_cant_say(self):
        e, f = self.p.edges(), self.p.faces()
        for say in (lambda: f.sort_by(Axis.Z)[1], lambda: f.sort_by(Axis.Z)[1:],
                    lambda: e[0], lambda: e.last, lambda: e.first, lambda: e.group_by(Axis.Z),
                    lambda: e.filter_by_position(Axis.Z, 0, 5), lambda: e - f, lambda: e & f,
                    lambda: e | f, lambda: e + f, lambda: e.filter_by(lambda x: True),
                    lambda: len(e), lambda: list(e), lambda: e.filter_by(Plane.XY),
                    lambda: e.filter_by(GeomType.PLANE), lambda: e.filter_by(GeomType.BEZIER),
                    lambda: e.sort_by(GeomType.CIRCLE), lambda: f.filter_by(Axis.Z).query(),
                    lambda: e.filter_by(Axis.X, reverse=True)):
            with self.assertRaises(NotExpressible):
                say()
        with self.assertRaises(NotExpressible) as raised:
            f.sort_by(Axis.Z)[2]
        self.assertIn("where(", str(raised.exception))

    def test_strings_pass_through(self):
        e = self.p.edges().filter_by(Axis.Z)
        self.assertEqual(queries([e, "query:edge z=max", "p/box1/e3"]),
                         ["query:edge parallel=z", "query:edge z=max", "p/box1/e3"])
        self.assertEqual(render({"face": self.p.faces().sort_by(Axis.Z).last, "n": 2,
                                 "edges": [e, "p/box1/e3"]}),
                         {"face": "query:face z=max one", "n": 2,
                          "edges": ["query:edge parallel=z", "p/box1/e3"]})


if __name__ == "__main__":
    unittest.main()
