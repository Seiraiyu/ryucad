"""build123d names the layer lacks say the ryucad way."""

import unittest

import ryucad.build as build
from ryucad.build import Box, NotSupported


class Unknown(unittest.TestCase):
    def check(self, name, *words):
        with self.assertRaises(NotSupported) as e:
            getattr(build, name)
        for w in words:
            self.assertIn(w, str(e.exception), name)
        with self.assertRaises(NotSupported):
            exec(f"from ryucad.build import {name}", {})

    def test_sketch_shapes_it_lacks(self):
        self.check("Ellipse", "Rectangle", "'sketch'", "ops")
        self.check("SlotOverall", "Polygon")
        self.check("HexLocations", "Locations(*points)")
        self.check("Rot", "rotation=")

    def test_54bs_names_are_here(self):
        for name in ("BuildSketch", "Rectangle", "RectangleRounded", "Circle", "Polygon",
                     "Polyline", "extrude", "revolve", "Hole", "CounterBoreHole",
                     "CounterSinkHole", "Locations", "GridLocations", "PolarLocations", "Pos"):
            self.assertIn(name, build.__all__, name)
            getattr(build, name)

    def test_raw_features(self):
        self.check("offset", "p.add", "'shell'")
        self.check("mirror", "'mirror'")

    def test_builder_mode_only(self):
        self.check("Part", "builder mode")
        self.check("Workplane", "CadQuery")
        with self.assertRaises(NotSupported) as e:
            Box(10, 10, 10) - Box(5, 5, 5)
        self.assertIn("algebra mode", str(e.exception))

    def test_cli_ways(self):
        self.check("export_step", "ryucad export")
        self.check("show", "ryucad render")

    def test_a_name_build123d_lacks_too(self):
        with self.assertRaises(AttributeError):
            build.Frobnicate  # noqa: B018


if __name__ == "__main__":
    unittest.main()
