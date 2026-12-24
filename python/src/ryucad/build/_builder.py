"""``BuildPart``: the part a script writes, one feature dict per call, sent
as one ``part.ensure`` in one ``batch`` when the ``with`` block ends."""

from __future__ import annotations

import re
from collections.abc import Mapping
from typing import Any

from .. import _session
from ._context import _current, active
from ._enums import Select
from ._errors import NotSupported
from ._param import LENGTH_UNITS
from ._select import Selection, render

_ID = re.compile(r"^[a-z0-9][a-z0-9_-]{0,62}$")


def check_id(value: str, what: str) -> str:
    if not isinstance(value, str) or not _ID.match(value):
        raise NotSupported(
            f"{what} {value!r} isn't a ryucad ID: use 1 to 63 of a-z, 0-9, _ and -, "
            "starting with a letter or digit"
        )
    return value


class BuildPart:
    """One ryucad part in build123d's builder idiom::

        with BuildPart("housing", project="~/work/housing") as p:
            Box(100, 100, 12)

    Calls inside the block record features; leaving it without an
    exception builds the part (one ``part.ensure`` in one ``batch``).
    ``session`` is an open :func:`ryucad.connect` session to build on
    (else one is opened on ``project`` for the build); ``unit`` is what a
    bare number means; ``take_over`` builds over changes the script
    didn't make; ``strict`` makes a feature that changes nothing an
    error."""

    def __init__(self, part: str, *, project: str = ".", session: Any = None,
                 unit: str = "mm", take_over: bool = False, strict: bool = False) -> None:
        self.part = check_id(part, "part")
        if unit not in LENGTH_UNITS:
            units = ", ".join(LENGTH_UNITS)
            raise NotSupported(f"unit {unit!r} isn't a length ryucad has: {units}")
        self.project = project
        self.session = session
        self.unit = unit
        self.take_over = take_over
        self.strict = strict
        self.params: dict[str, str] = {}
        self.features: list[dict[str, Any]] = []
        self.founder: str | None = None
        self.report: Any = None
        self._counts: dict[str, int] = {}
        self._token: Any = None

    # The block.

    def __enter__(self) -> BuildPart:
        if active() is not None:
            raise NotSupported(
                "a BuildPart inside another: build one part at a time, or several "
                "with build_all([...]) after their blocks"
            )
        self._token = _current.set(self)
        return self

    def __exit__(self, exc_type: object, exc: object, tb: object) -> None:
        _current.reset(self._token)
        self._token = None
        if exc_type is None:
            self.build()

    # What calls record.

    def declare_param(self, name: str, text: str) -> None:
        if self.params.get(name, text) != text:
            raise NotSupported(
                f"parameter {name} is already {self.params[name]}; one Param per name"
            )
        self.params[name] = text

    def _taken(self) -> set[str]:
        return {f["id"] for f in self.features}

    def next_id(self, kind: str, label: str | None = None) -> str:
        """``label`` checked, else ``<kind><n>``, counted per kind."""
        taken = self._taken()
        if label is not None:
            check_id(label, "label")
            if label in taken:
                raise NotSupported(f"label {label!r} is already a feature of {self.part}")
            return label
        n = self._counts.get(kind, 0)
        while True:
            n += 1
            candidate = f"{kind}{n}"
            if candidate not in taken:
                break
        self._counts[kind] = n
        return check_id(candidate, "feature id")

    def append(self, feature: dict[str, Any]) -> dict[str, Any]:
        """A feature whose ``id`` is set, in order."""
        self.features.append(feature)
        return feature

    def add(self, feature: Mapping[str, Any]) -> str:
        """The raw escape: any ``part.ensure`` feature as it is (``ryucad
        feature types`` lists them), its ``id`` the one given or one made.
        Selections in it are written as queries. Returns its id."""
        if "type" not in feature:
            raise NotSupported("a feature dict names its type: {'type': 'shell', ...}")
        given = feature.get("id")
        made = {k: render(v) for k, v in feature.items()}
        made["id"] = self.next_id(str(feature["type"]), given)
        self.append(made)
        return str(made["id"])

    def _selection(self, kind: str, select: Select) -> Selection:
        sel = Selection(kind, self.unit)
        if select is Select.LAST:
            if self.last is None:
                raise NotSupported(f"{kind}s(Select.LAST) before any feature")
            sel = sel.where(feature=self.last)
        return sel

    def edges(self, select: Select = Select.ALL) -> Selection:
        """The part's edges, as the features before the next one leave
        them; ``Select.LAST``: only those the last feature made."""
        return self._selection("edge", select)

    def faces(self, select: Select = Select.ALL) -> Selection:
        """The part's faces; ``Select.LAST`` as for :meth:`edges`."""
        return self._selection("face", select)

    @property
    def last(self) -> str | None:
        """The id of the last feature recorded."""
        return self.features[-1]["id"] if self.features else None

    # Sending.

    def ensure_op(self) -> dict[str, Any]:
        """The ``part.ensure`` op of a ``batch`` this builder makes."""
        params: dict[str, Any] = {"part": self.part,
                                  "features": [dict(f) for f in self.features]}
        if self.params:
            params["params"] = dict(self.params)
        return _session.op("part.ensure", **params)

    def build(self) -> Any:
        """Builds the part (plan 54.A Task 9)."""
        return self.ensure_op()
