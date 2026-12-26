"""Param and expressions: ryucad expression text, never a Python value."""

import unittest
from contextlib import contextmanager

from ryucad.build import NotSupported, ParamInPython
from ryucad.build import _context
from ryucad.build._param import Param, angle, length, number


class Host:
    def __init__(self, unit="mm"):
        self.unit = unit
        self.params = {}

    def declare_param(self, name, text):
        self.params[name] = text


@contextmanager
def host(unit="mm"):
    h = Host(unit)
    token = _context._current.set(h)
    try:
        yield h
    finally:
        _context._current.reset(token)


class Params(unittest.TestCase):
    def test_a_param_is_declared_in_the_builders_unit(self):
        with host() as h:
            t = Param("t", 12)
            Param("w", 0.5, unit="in")
            Param("a", "30 deg")
        self.assertEqual(h.params, {"t": "12 mm", "w": "0.5 in", "a": "30 deg"})
        self.assertEqual((t.text, t.value), ("t", 12))
        with host("in") as h:
            Param("t", 0.1)
        self.assertEqual(h.params, {"t": "0.1 in"})

    def test_arithmetic_writes_expressions(self):
        with host():
            t = Param("t", 12)
            w = Param("w", 80)
            self.assertEqual((t + 40).text, "(t + 40 mm)")
            self.assertEqual((40 + t).text, "(40 mm + t)")
            self.assertEqual((-t / 2).text, "((-t) / 2)")
            self.assertEqual((w - 2 * t).text, "(w - (2 * t))")
            self.assertEqual(((t + 0.1) * 3).text, "((t + 0.1 mm) * 3)")
            self.assertEqual(abs(t - w).text, "abs((t - w))")
            # A product of lengths is no length: a number added is plain.
            self.assertEqual((t * w + 1).text, "((t * w) + 1)")
            self.assertEqual((t ** 2).text, "(t ^ 2)")
            self.assertEqual(length(t + 1), "(t + 1 mm)")
            self.assertEqual(length(2.5), "2.5 mm")
            self.assertEqual(angle(30), "30 deg")

    def test_numbers_are_as_given(self):
        self.assertEqual([number(x) for x in (12, 0.1, 1e-05, 2.0, -3)],
                         ["12", "0.1", "1e-05", "2.0", "-3"])
        with self.assertRaises(TypeError):
            number(True)
        with self.assertRaises(NotSupported):
            number(float("nan"))

    def test_a_python_value_is_refused(self):
        with host():
            t = Param("t", 12)
            for use in (lambda: bool(t), lambda: float(t), lambda: int(t), lambda: t > 3,
                        lambda: t == 12, lambda: round(t), lambda: {t: 1}):
                with self.assertRaises((ParamInPython, TypeError)):
                    use()
            with self.assertRaises(ParamInPython) as e:
                if t > 10:
                    pass
            self.assertIn("Param.value", str(e.exception))

    def test_bad_names_and_units(self):
        with host():
            for name in ("T", "1t", "a-b", "x" * 64):
                with self.assertRaises(NotSupported):
                    Param(name, 1)
            with self.assertRaises(NotSupported):
                Param("t", 1, unit="furlong")

    def test_outside_a_builder(self):
        with self.assertRaises(NotSupported) as e:
            Param("t", 1)
        self.assertIn("BuildPart", str(e.exception))


if __name__ == "__main__":
    unittest.main()
