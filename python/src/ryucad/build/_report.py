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


def _part_warnings(answer: Any, part: str) -> list[dict[str, Any]]:
    """The batch's warnings about ``part``, then its rebuild's features'."""
    out = [w for w in answer.get("warnings") or [] if isinstance(w, dict)
           and w.get("part", part) == part]
    for report in (answer.get("rebuild") or {}).get("parts") or []:
        if report.get("part") != part:
            continue
        for f in report.get("features") or []:
            for w in f.get("warnings") or []:
                if isinstance(w, dict) and w not in out:
                    out.append({**w, "feature": w.get("feature", f.get("id"))})
    return out


def _failed(answer: Any, part: str) -> int:
    for report in (answer.get("rebuild") or {}).get("parts") or []:
        if report.get("part") == part:
            return sum(1 for f in report.get("features") or [] if f.get("ok") is False)
    return sum(1 for w in _part_warnings(answer, part)
               if w.get("code") in ("feature_failed", "part_failed"))


def report(answer: Any, index: int, part: str, session: Any,
           lines: dict[str, str]) -> Report:
    """``part``'s report from the batch ``answer`` (its op ``index``) and
    a ``mass``, an ``inspect`` and a ``check`` of it."""
    ops = answer.get("ops") or []
    result = (ops[index].get("result") or {}) if index < len(ops) else {}
    status = (answer.get("parts") or {}).get(part) or {}
    r = Report(part, status=status.get("status"), revision=status.get("revision"),
               features=dict(result.get("features") or {}),
               warnings=_part_warnings(answer, part), failed=_failed(answer, part),
               lines=dict(lines))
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
