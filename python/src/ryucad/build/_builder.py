"""``BuildPart``: the part a script writes, one feature dict per call, sent
as one ``part.ensure`` in one ``batch`` when the ``with`` block ends."""

from __future__ import annotations

import os
import re
import sys
from collections.abc import Mapping
from typing import Any

from .. import _session
from .._errors import Conflict, RyucadError
from . import _record, _report
from ._context import _current, active
from ._enums import Select
from ._errors import BuildFailed, HandEdited, NotSupported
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


def _folder(project: str | None, session: Any) -> str:
    """The project folder, absolute: ``project``, else the session's
    (``-C``'s), else the current folder. Given both, they must agree."""
    own = getattr(session, "folder", None) if session is not None else None
    if project is None:
        return os.path.abspath(own) if isinstance(own, str) else os.getcwd()
    folder = os.path.abspath(os.path.expanduser(project))
    if isinstance(own, str) and os.path.realpath(own) != os.path.realpath(folder):
        raise NotSupported(
            f"project {folder} isn't the session's folder {own}: leave project out, "
            "or connect to the project"
        )
    return folder


class BuildPart:
    """One ryucad part in build123d's builder idiom::

        with BuildPart("housing", project="~/work/housing") as p:
            Box(100, 100, 12)

    Calls inside the block record features; leaving it without an
    exception builds the part (one ``part.ensure`` in one ``batch``).
    ``session`` is an open :func:`ryucad.connect` session to build on
    (else one is opened on ``project`` for the build); the project folder,
    where the ownership record goes, is ``project``, else the session's,
    else the current folder; ``unit`` is what a
    bare number means; ``take_over`` builds over changes the script
    didn't make; ``strict`` makes a feature that changes nothing an
    error."""

    def __init__(self, part: str, *, project: str | None = None, session: Any = None,
                 unit: str = "mm", take_over: bool = False, strict: bool = False) -> None:
        self.part = check_id(part, "part")
        if unit not in LENGTH_UNITS:
            units = ", ".join(LENGTH_UNITS)
            raise NotSupported(f"unit {unit!r} isn't a length ryucad has: {units}")
        self.project = _folder(project, session)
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
        self.lines: dict[str, str] = {}
        # Sketches and locations (ryucad 54.B).
        self.sketch_open: Any = None
        self.pending: dict[str, Any] | None = None
        self.pending_plane: Any = None
        self.location_stack: list[Any] = []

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
        """A feature whose ``id`` is set, in order, with the script line
        that made it."""
        self.features.append(feature)
        frame = sys._getframe(1)
        while frame.f_back is not None and \
                str(frame.f_globals.get("__name__", "")).startswith("ryucad.build"):
            frame = frame.f_back
        self.lines[feature["id"]] = f"{os.path.basename(frame.f_code.co_filename)}:{frame.f_lineno}"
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

    def ensure_op(self, expected_revision: str | None = None) -> dict[str, Any]:
        """The ``part.ensure`` op of a ``batch`` this builder makes. It
        always says ``allow_no_effect``: a feature that changes nothing is
        the report's to judge, a warning or, with ``strict``, ``BuildFailed``
        (ryucad 57)."""
        params: dict[str, Any] = {"part": self.part,
                                  "features": [dict(f) for f in self.features],
                                  "allow_no_effect": True}
        if self.params:
            params["params"] = dict(self.params)
        if expected_revision is not None:
            params["expected_revision"] = expected_revision
        return _session.op("part.ensure", **params)

    def build(self) -> Any:
        """Builds the part: one ``part.ensure`` in one ``batch``."""
        return build_all([self])[0]


_FEATURE = re.compile(r"^/ops/(\d+)/params/features/(\d+)(/|$)")


def _named(error: RyucadError, builders: list[BuildPart]) -> RyucadError:
    """``error`` with the feature its pointer names said in its message."""
    m = _FEATURE.match(error.pointer or "")
    if m:
        i, j = int(m.group(1)), int(m.group(2))
        if i < len(builders) and j < len(builders[i].features):
            fid = builders[i].features[j]["id"]
            line = builders[i].lines.get(fid)
            error.message = f"{error.message} (feature {fid}" + (f", {line})" if line else ")")
    return error


def build_all(builders: list[BuildPart]) -> list[Any]:
    """Builds every part in one ``batch`` on their one session (or one
    opened on the first's project), so they are one change and one undo."""
    if not builders:
        return []
    for b in builders:
        if b.sketch_open is not None:
            raise NotSupported(f"a BuildSketch of {b.part} was never closed: open it with "
                               "`with BuildSketch(...):`")
        if not b.features:
            raise NotSupported(
                f"{b.part} has no features: add a primitive, or p.add({{...}}) a raw feature"
            )
        if b.pending is not None:
            raise NotSupported(
                f"sketch {b.pending['id']} of {b.part} isn't used: extrude or revolve it"
            )
    session = builders[0].session
    if any(b.session is not session for b in builders):
        raise NotSupported("build_all builds parts on one session: give them the same session=")
    own = session is None
    if own:
        session = _session.connect(builders[0].project)
    try:
        expected = {b.part: _guard(b, session) for b in builders}
        try:
            answer = session.batch([b.ensure_op(expected[b.part]) for b in builders])
        except Conflict as e:
            at = e.op if e.op is not None and e.op < len(builders) else 0
            raise _hand_edited(builders[at], session) from None
        except RyucadError as e:
            raise _named(e, builders) from None
        for b in builders:
            revision = answer.get("parts", {}).get(b.part, {}).get("revision")
            if isinstance(revision, str):
                _record.write(b.project, _record.Record(b.part, revision,
                                                        [f["id"] for f in b.features]))
        for i, b in enumerate(builders):
            b.report = _report.report(answer, i, b.part, session, b.lines)
        for b in builders:
            bad = b.report.failed or (b.strict and b.report.no_effect())
            if bad:
                raise BuildFailed(f"{b.part} didn't build as the script says:\n{b.report}",
                                  b.report)
        return [b.report for b in builders]
    finally:
        if own:
            session.close()


def _guard(b: BuildPart, session: Any) -> str | None:
    """The revision the build expects: the record's. With no record, a
    dry run must show the build would make the part or change nothing."""
    if b.take_over:
        return None
    record = _record.read(b.project, b.part)
    if record is not None:
        return record.revision
    dry = session.batch([b.ensure_op()], dry_run=True)
    status = dry.get("parts", {}).get(b.part, {}).get("status")
    if status in ("created", "unchanged"):
        return None
    raise _edited(b, dry, record=None)


def _hand_edited(b: BuildPart, session: Any) -> HandEdited:
    return _edited(b, session.batch([b.ensure_op()], dry_run=True),
                   record=_record.read(b.project, b.part))


def _edited(b: BuildPart, dry: Any, record: _record.Record | None) -> HandEdited:
    ops = dry.get("ops") or [{}]
    statuses = (ops[0].get("result") or {}).get("features") or {}
    changed = {k: v for k, v in sorted(statuses.items()) if v != "unchanged"}
    declared = {f["id"] for f in b.features}
    edits = {k: v for k, v in changed.items() if k not in declared}
    said = [f"{k} would be {v}" + (" (not the script's)" if k in edits else "")
            for k, v in changed.items()]
    why = ("since this script last built it" if record
           else "and this script has no record of building it")
    return HandEdited(
        f"part {b.part} changed outside this script {why}: "
        f"{'; '.join(said) or 'its files differ'}. Build with take_over=True to make it "
        f"exactly what the script says (undo takes that back), or fold the edits into "
        f"the script", changed, edits)
