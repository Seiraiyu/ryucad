"""The build report: what a build wrote and what the part is now."""

from __future__ import annotations

from dataclasses import dataclass, field
from typing import Any

from .._errors import RyucadError


@dataclass
class Report:
    """``part``'s ``status`` (``created``, ``updated``, ``unchanged``) and
    ``revision``; each feature's status; its ``volume`` and each body's
    ``bounds``; ``check``'s verdict (``passed``, ``errors``,
    ``warnings``); the build's ``warnings`` (each a dict with its
    ``code``); and how many features ``failed``. ``lines`` maps each
    feature to the script line that made it."""

    part: str
    status: str | None = None
    revision: str | None = None
    features: dict[str, str] = field(default_factory=dict)
    volume: str | None = None
    bounds: list[dict[str, Any]] = field(default_factory=list)
    check: dict[str, Any] = field(default_factory=dict)
    warnings: list[dict[str, Any]] = field(default_factory=list)
    failed: int = 0
    lines: dict[str, str] = field(default_factory=dict)

    def no_effect(self) -> list[dict[str, Any]]:
        return [w for w in self.warnings if w.get("code") == "feature_no_effect"]

    def _where(self, w: dict[str, Any]) -> str:
        f = w.get("feature")
        if not isinstance(f, str):
            return ""
        line = self.lines.get(f)
        return f" ({f}, {line})" if line else f" ({f})"

    def __str__(self) -> str:
        rev = (self.revision or "")[:12]
        out = [f"{self.part}: {self.status or 'built'}" + (f" at {rev}" if rev else "")]
        if self.volume is not None:
            out.append(f"  volume {self.volume}")
        for b in self.bounds:
            out.append(f"  bounds {b.get('min')} .. {b.get('max')}")
        if self.check:
            verdict = "passed" if self.check.get("passed") else "failed"
            out.append(f"  check {verdict} ({self.check.get('errors', 0)} errors, "
                       f"{self.check.get('warnings', 0)} warnings)")
        for w in self.warnings:
            out.append(f"  warning {w.get('code')}: {w.get('message', '')}{self._where(w)}")
        if self.failed:
            out.append(f"  {self.failed} feature(s) failed")
        return "\n".join(out)


def _rebuilt(answer: Any, part: str) -> dict[str, Any] | None:
    """``part``'s rebuild report in ``answer`` (a batch's ``rebuild`` or a
    ``rebuild``'s answer), or ``None``."""
    for r in (answer or {}).get("parts") or []:
        if isinstance(r, dict) and r.get("part") == part:
            return r
    return None


def _part_warnings(answers: list[Any], rebuilt: dict[str, Any] | None,
                   part: str) -> list[dict[str, Any]]:
    """The answers' warnings about ``part``, then its features' own."""
    out: list[dict[str, Any]] = []
    for a in answers:
        for w in (a or {}).get("warnings") or []:
            if isinstance(w, dict) and w.get("part", part) == part and w not in out:
                out.append(w)
    for f in (rebuilt or {}).get("features") or []:
        for w in f.get("warnings") or []:
            if isinstance(w, dict):
                w = {**w, "feature": w.get("feature", f.get("id"))}
                if w not in out:
                    out.append(w)
    return out


def _failed(rebuilt: dict[str, Any] | None, warnings: list[dict[str, Any]]) -> int:
    if rebuilt is not None:
        return sum(1 for f in rebuilt.get("features") or [] if f.get("ok") is False)
    # What fails because of another feature is counted in that one's warning.
    return sum(1 + (w.get("dependents") or {}).get("count", 0) for w in warnings
               if w.get("code") in ("feature_failed", "part_failed"))


def report(answer: Any, index: int, part: str, session: Any,
           lines: dict[str, str]) -> Report:
    """``part``'s report from the batch ``answer`` (its op ``index``) and
    a ``mass``, an ``inspect`` and a ``check`` of it."""
    ops = answer.get("ops") or []
    result = (ops[index].get("result") or {}) if index < len(ops) else {}
    status = (answer.get("parts") or {}).get(part) or {}
    answers = [answer]
    rebuilt = _rebuilt(answer.get("rebuild"), part)
    if rebuilt is None:
        # The batch rebuilt only what it changed: ask for this part's report
        # (from the cache), so its warnings are said every time.
        try:
            again = session.call("rebuild", part=part)
            answers.append(again)
            rebuilt = _rebuilt(again, part)
        except RyucadError:
            rebuilt = None
    warnings = _part_warnings(answers, rebuilt, part)
    r = Report(part, status=status.get("status"), revision=status.get("revision"),
               features=dict(result.get("features") or {}), warnings=warnings,
               failed=_failed(rebuilt, warnings), lines=dict(lines))
    try:
        volume = session.call("mass", of=part).get("volume")
        r.volume = volume.get("value") if isinstance(volume, dict) else None
    except RyucadError:
        r.volume = None
    try:
        bodies = session.call("inspect", part=part).get("bodies") or []
        r.bounds = [b["bounds"] for b in bodies if isinstance(b, dict) and "bounds" in b]
    except RyucadError:
        r.bounds = []
    try:
        c = session.call("check", part=part)
        r.check = {"passed": bool(c.get("passed", True)), "errors": c.get("errors", 0),
                   "warnings": c.get("warnings", 0)}
    except RyucadError as e:
        r.check = {"passed": False, "errors": e.details.get("errors", 1),
                   "warnings": e.details.get("warnings", 0), "code": str(e.code)}
    return r
