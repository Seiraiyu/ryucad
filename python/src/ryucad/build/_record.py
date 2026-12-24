"""The ownership record: what the layer last wrote of a part, committed
beside it in ``.ryucad-build/<part>.json`` (design 1684, Q2416), so a
script run again refuses to undo hand edits on every clone."""

from __future__ import annotations

import json
import os
from dataclasses import dataclass
from typing import Any

from ._errors import NotSupported

FOLDER = ".ryucad-build"


@dataclass(frozen=True)
class Record:
    part: str
    revision: str
    features: list[str]


def root(folder: str) -> str:
    """The project's root: ``folder`` or the nearest folder above it that
    holds ``ryucad.json``, as ryucad finds it from ``-C``; ``folder``
    itself when none does."""
    start = here = os.path.abspath(os.path.expanduser(folder))
    while True:
        if os.path.isfile(os.path.join(here, "ryucad.json")):
            return here
        up = os.path.dirname(here)
        if up == here:
            return start
        here = up


def path(project: str, part: str) -> str:
    return os.path.join(root(project), FOLDER, f"{part}.json")


def read(project: str, part: str) -> Record | None:
    """The record, or ``None`` when there is none."""
    p = path(project, part)
    try:
        with open(p, encoding="utf-8") as f:
            data: Any = json.load(f)
    except FileNotFoundError:
        return None
    except (OSError, ValueError) as e:
        raise NotSupported(
            f"{p} can't be read ({e}): settle it as Git would, or delete it and build "
            "with take_over=True"
        ) from None
    if not (isinstance(data, dict) and isinstance(data.get("revision"), str)
            and isinstance(data.get("features"), list)):
        raise NotSupported(f"{p} isn't a ryucad.build record: delete it and build with "
                           "take_over=True")
    return Record(part, data["revision"], [str(x) for x in data["features"]])


def write(project: str, record: Record) -> None:
    """Writes it atomically: sorted keys, two-space indent, a final newline."""
    p = path(project, record.part)
    os.makedirs(os.path.dirname(p), exist_ok=True)
    text = json.dumps({"features": record.features, "part": record.part,
                       "revision": record.revision},
                      indent=2, sort_keys=True, ensure_ascii=False) + "\n"
    tmp = f"{p}.{os.getpid()}.tmp"
    with open(tmp, "w", encoding="utf-8", newline="\n") as f:
        f.write(text)
    os.replace(tmp, p)
