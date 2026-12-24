"""Selectors as ryucad queries (#1636): ``p.edges().filter_by(Axis.Z)`` is
``query:edge parallel=z``, which ryucad resolves when the feature is
written, against what the features before it built, and writes as the
stable names it matched. What a query can't say is refused when the
script says it (:class:`NotExpressible`)."""

from __future__ import annotations

from collections.abc import Iterator, Mapping, Sequence
from typing import Any, NoReturn

from ._enums import Axis, GeomType, Plane
from ._errors import NotExpressible
from ._param import Expr, number

_WAY = ("say it with where(radius=, length=, x=, y=, z=, normal=, axis=, parallel=, "
        "feature=, solid=), a raw 'query:...' string, or a stable name")


def _refuse(what: str) -> NoReturn:
    raise NotExpressible(f"{what}: ryucad picks by geometry, not by position in a list; {_WAY}")


def _length(value: Any, unit: str) -> str:
    """A length as a query term's value: no space outside brackets."""
    if isinstance(value, Expr):
        return value.text if " " not in value.text or value.text.startswith(("(", "abs(")) \
            else f"({value.text})"
    if isinstance(value, str):
        return value if value in ("min", "max") or " " not in value.strip() \
            else f"({value.strip()})"
    return f"{number(value)}{unit}"


def _direction(value: Any, signed: bool) -> str:
    if isinstance(value, Axis):
        return ("+" if value.sign > 0 else "-") + value.letter if signed else value.letter
    if isinstance(value, str):
        return value
    if isinstance(value, Sequence) and len(value) == 3:
        return "[" + ", ".join(number(c) for c in value) + "]"
    raise NotExpressible(f"{value!r} isn't a direction: Axis.Z, '+z' or [a, b, c]")


class Selection:
    """Edges or faces of the part, narrowed by each method, as build123d's
    ShapeList chains narrow; written as one ``query:`` per alternative."""

    def __init__(self, kind: str, unit: str,
                 alternatives: tuple[tuple[str, ...], ...] = ((),)) -> None:
        self.kind = kind
        self.unit = unit
        self.alternatives = alternatives

    def _with(self, *choices: tuple[str, ...]) -> Selection:
        alts = tuple(a + c for a in self.alternatives for c in choices)
        return Selection(self.kind, self.unit, alts)

    def filter_by(self, by: Any, reverse: bool = False, tolerance: float = 1e-5) -> Selection:
        """By an ``Axis`` (edges along it, faces facing either way along
        it), a ``Plane`` (faces parallel to it) or a ``GeomType``."""
        if reverse:
            _refuse("filter_by(..., reverse=True)")
        if isinstance(by, Plane):
            if self.kind == "edge":
                raise NotExpressible(
                    f"edges filtered by {by!r} (in the plane, any direction): {_WAY}")
            by = Axis(direction=by.normal)
        if isinstance(by, Axis):
            if self.kind == "edge":
                return self._with((f"parallel={by.letter}",))
            return self._with((f"normal=+{by.letter}",), (f"normal=-{by.letter}",))
        if isinstance(by, GeomType):
            if by.query is None:
                raise NotExpressible(f"{by}: ryucad's queries name line, circle, ellipse, "
                                     "plane, cylinder, cone, sphere, torus and nurbs")
            if by.kind is not None and by.kind != self.kind:
                raise NotExpressible(f"{by} is a type of {by.kind}, and these are {self.kind}s")
            return self._with((f"type={by.query}",))
        _refuse(f"filter_by({by!r})")

    def where(self, *, radius: Any = None, length: Any = None, x: Any = None, y: Any = None,
              z: Any = None, normal: Any = None, axis: Any = None, parallel: Any = None,
              feature: Any = None, solid: Any = None) -> Selection:
        """ryucad's own narrowing (build123d has no such method): each term
        as ``ryucad docs edges-and-faces`` names it, values exact."""
        terms: list[str] = []
        for key, value in (("radius", radius), ("length", length), ("x", x), ("y", y),
                           ("z", z)):
            if value is not None:
                terms.append(f"{key}={_length(value, self.unit)}")
        if normal is not None:
            terms.append(f"normal={_direction(normal, True)}")
        for key, value in (("axis", axis), ("parallel", parallel)):
            if value is not None:
                terms.append(f"{key}={_direction(value, False)}")
        for key, value in (("feature", feature), ("solid", solid)):
            if value is not None:
                terms.append(f"{key}={value['id'] if isinstance(value, Mapping) else value}")
        return self._with(tuple(terms))

    def sort_by(self, by: Any = None, reverse: bool = False) -> Sorted:
        """Sorted along an ``Axis``: ``.last`` and ``.first`` (``[-1]``,
        ``[0]``) are the one highest and lowest along it."""
        if not isinstance(by, Axis):
            _refuse(f"sort_by({by!r})")
        return Sorted(self, by, reverse)

    def queries(self) -> list[str]:
        """One ``query:`` string per alternative."""
        return ["query:" + " ".join((self.kind, *alt)) for alt in self.alternatives]

    def query(self) -> str:
        """The one ``query:`` string a single-reference field takes."""
        qs = self.queries()
        if len(qs) != 1:
            raise NotExpressible(
                f"{' or '.join(qs)} are {len(qs)} queries where one is taken: "
                "say which way with where(normal='+z')")
        return qs[0]

    @property
    def first(self) -> Selection:
        _refuse("first of an unsorted selection (use sort_by(Axis.Z).first)")

    @property
    def last(self) -> Selection:
        _refuse("last of an unsorted selection (use sort_by(Axis.Z).last)")

    def __getitem__(self, i: Any) -> Selection:
        _refuse(f"item {i!r} of an unsorted selection")

    def group_by(self, *args: Any, **kwargs: Any) -> NoReturn:
        _refuse("group_by")

    def filter_by_position(self, *args: Any, **kwargs: Any) -> NoReturn:
        _refuse("filter_by_position (a range)")

    def __sub__(self, other: object) -> NoReturn:
        _refuse("a difference of selections")

    def __and__(self, other: object) -> NoReturn:
        _refuse("an intersection of selections")

    def __or__(self, other: object) -> NoReturn:
        _refuse("a union of selections")

    def __add__(self, other: object) -> NoReturn:
        _refuse("a sum of selections (pass a list of them instead)")

    def __len__(self) -> int:
        _refuse("len() of a selection (ryucad resolves it when the feature is written; "
                "cad.call('inspect', part=..., edges=...) counts matches)")

    def __iter__(self) -> Iterator[Any]:
        _refuse("iterating a selection")

    def __repr__(self) -> str:
        return f"Selection({self.queries()!r})"


class Sorted:
    """A selection sorted along an axis: only its ends are expressible."""

    def __init__(self, sel: Selection, axis: Axis, reverse: bool) -> None:
        self._sel = sel
        self._axis = axis
        self._high = "max" if (axis.sign > 0) != reverse else "min"
        self._low = "min" if self._high == "max" else "max"

    def _end(self, which: str) -> Selection:
        return self._sel._with((f"{self._axis.letter}={which}", "one"))

    @property
    def last(self) -> Selection:
        return self._end(self._high)

    @property
    def first(self) -> Selection:
        return self._end(self._low)

    def __getitem__(self, i: Any) -> Selection:
        if i == -1:
            return self.last
        if i == 0:
            return self.first
        _refuse(f"item {i!r} of a sorted selection (only [0] and [-1], .first and .last)")

    def __len__(self) -> int:
        _refuse("len() of a selection")

    def __iter__(self) -> Iterator[Any]:
        _refuse("iterating a selection")


def queries(objects: Any) -> list[str]:
    """What a list field takes: every selection's queries, strings as given."""
    if isinstance(objects, (Selection, str)):
        objects = [objects]
    if isinstance(objects, Sorted):
        _refuse("a sorted selection itself (take .first or .last)")
    out: list[str] = []
    for o in objects:
        if isinstance(o, Selection):
            out.extend(o.queries())
        elif isinstance(o, str):
            out.append(o)
        else:
            raise NotExpressible(f"{o!r} isn't a selection, a 'query:...' string or a name")
    return out


def render(value: Any) -> Any:
    """``value`` with every selection in it written as queries: inside a
    list, all of a selection's; anywhere else, its one."""
    if isinstance(value, Selection):
        return value.query()
    if isinstance(value, Mapping):
        return {k: render(v) for k, v in value.items()}
    if isinstance(value, (list, tuple)):
        out: list[Any] = []
        for v in value:
            if isinstance(v, Selection):
                out.extend(v.queries())
            else:
                out.append(render(v))
        return out
    if isinstance(value, Expr):
        return value.text
    return value
