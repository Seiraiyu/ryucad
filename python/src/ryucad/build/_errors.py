"""What ``ryucad.build`` raises. Every error names its fix, and each is a
:class:`ryucad.Error`, as the client's own failures are."""

from __future__ import annotations

from collections.abc import Mapping
from typing import Any

from .._errors import Error


class BuildError(Error):
    """The base of everything the layer raises."""


class NotSupported(BuildError):
    """A build123d name or argument the layer doesn't have: the message
    names the ryucad way (a raw feature through ``p.add``, or the CLI)."""


class NotExpressible(BuildError):
    """A selector a ryucad query can't say: the message names ``where``,
    a raw ``query:`` string or a stable name."""


class ParamInPython(BuildError):
    """A parameter used as a Python value, which would freeze the part at
    that value: the message names ``Param.value``."""


class HandEdited(BuildError):
    """The part changed outside the script since its last build.
    ``features`` maps each feature id the build would change to what it
    would do (``deleted``, ``updated`` or ``created``), the script's own
    changes too; ``edits`` only those the script doesn't declare, which
    were made by hand. ``take_over=True`` builds anyway."""

    def __init__(self, message: str, features: Mapping[str, str],
                 edits: Mapping[str, str] | None = None) -> None:
        super().__init__(message, dict(features), dict(edits or {}))
        self.message = message
        self.features: dict[str, str] = dict(features)
        self.edits: dict[str, str] = dict(edits or {})

    def __str__(self) -> str:
        return self.message


class BuildFailed(BuildError):
    """A feature failed to build (or, with ``strict``, changed nothing).
    ``report`` is the build's report."""

    def __init__(self, message: str, report: Any) -> None:
        super().__init__(message, report)
        self.message = message
        self.report = report

    def __str__(self) -> str:
        return self.message
