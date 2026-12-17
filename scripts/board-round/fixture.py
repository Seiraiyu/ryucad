#!/usr/bin/env -S python3 -I
"""Turns a board round's call log into the committed fixture:

    python3 -I scripts/board-round/fixture.py <calls.jsonl> <round> \
        [breakout|buck|rp2040|rp2040-searched|enclosure|gate-kicad|gate-altium] \
        [<project folder>] \
        > crates/ryueda/tests/support/<circuit>_board.rs   (gate_kicad.rs, gate_altium.rs)
    python3 -I scripts/board-round/fixture.py --ryucad <calls-ryucad.jsonl> \
        <round> > crates/ryucad/tests/common/enclosure_round.rs

The enclosure round (ryueda 9.D) writes `board envelope apply` too, its
file named `{envelope}`; `--ryucad` takes ryucad's writes from the same
round's ryucad log (imports, parts, features, sketches, moves), the PCBA
document named `{pcba}/<file>`, and its last `envelope` call.

An import round (ryueda 11.F) keeps `import design` (its path as
`{source}/<path in the round's source folder>`, so give the round's
project folder as the fourth argument), `import update`, `libcomp create`,
`libcomp edit` and `component edit`; its fixture (`gate-kicad`, `gate-altium`) names no
board.

The searched round (ryueda 17.D) keeps stage 17's `board fanout`
(pinned `--id f<N>`, its pads' vias and stubs renamed to the IDs that
makes), `board unroute` and `board swap`; `board route --candidates`,
`find-site`, `near`, `overlaps` and `describe` write nothing.

Keeps every call that succeeded and wrote the board (`board create`,
`edit`, `delete`, `place`, `unplace`, `track|via|hole add|edit|delete`,
and stage 7's `pour|keepout|drawing add|edit|delete`, `text add`,
`rules set|unset`, `group move|flip` and `waive`, and stage 8's `route`,
`pair`, `tune`, `track drag`, `via move` and `via edit`), in order. Dry
runs are left out whole. A route or pair without `--id` is pinned as
`r<N>` or `p<N>`, and the tracks and vias it was answered (and every later
reference to them) renamed to what that `--id` makes. It replays `undo` and `redo` itself, so an undone write is left
out. It drops `--expect`, `-C`, `--as`, `--pretty` and `--no-daemon`, and
pins every ID a create or an add was answered with (`--id`, or `"id"` in
each `--ops` object), so the replay makes the same files under any
`RYUEDA_ID_SEED`. Every other call that succeeded is listed on stderr,
for the reader to confirm it wrote nothing.
"""

import json
import os
import sys

# Flags that take one value.
VALUED = {
    "-C", "--as", "--expect", "--design", "--rect", "--outline", "--name",
    "--cutouts", "--at", "--rotation", "--ops", "--net", "--layer", "--width",
    "--id", "--drill", "--diameter", "--out", "--side", "--window", "--size",
    "--format", "--code",
    # Stage 7 (design 924).
    "--layers", "--preset", "--stackup", "--near", "--edge", "--within",
    "--group", "--ref-at", "--ref-rotation", "--contour", "--keep",
    "--priority", "--clearance", "--min-width", "--connect", "--thermal-gap",
    "--thermal-spoke", "--islands", "--text", "--thickness", "--class",
    "--by", "--rotate", "--about", "--reason", "--from", "--to",
    # Stage 8 (design 1036).
    "--connection", "--through", "--via", "--to-layer", "--corners",
    "--radius", "--posture", "--mode", "--track", "--segment", "--target",
    "--amplitude", "--spacing", "--exit",
    # Stage 9 (design 1037).
    "--keepout", "--face", "--x-axis", "--check", "--again",
    # Design import (design 1145): `import design`, `import update`, and
    # the gate's footprint change (`libcomp edit`, `component edit`).
    "--board", "--layout", "--init", "--take", "--into", "--pcb", "--token",
    "--footprint", "--footprints", "--of", "--refdes", "--value", "--param",
    "--unset-param", "--category", "--description",
    # Stage 17 (design 1358).
    "--search", "--candidates", "--count", "--for", "--span", "--stub-max",
    "--designator", "--part", "--kind", "--via-in-pad", "--ref", "--query",
    # `libcomp create` (ryueda 11.F, round gate-kicad-1).
    "--symbol", "--prefix", "--alternate", "--alternate-offer", "--datasheet",
    "--manufacturer", "--mpn", "--offer", "--remove-alternate",
}
# Flags left out of the fixture: how many values each takes.
DROPPED = {"-C": 1, "--as": 1, "--expect": 1, "--pretty": 0, "--no-daemon": 0,
           "--brief": 0}
WRITES = [
    ("board", "track", "add"), ("board", "track", "edit"), ("board", "track", "delete"),
    ("board", "via", "add"), ("board", "via", "delete"),
    ("board", "hole", "add"), ("board", "hole", "delete"),
    # Stage 7 (design 924).
    ("board", "pour", "add"), ("board", "pour", "edit"), ("board", "pour", "delete"),
    ("board", "keepout", "add"), ("board", "keepout", "edit"), ("board", "keepout", "delete"),
    ("board", "text", "add"),
    ("board", "drawing", "add"), ("board", "drawing", "edit"), ("board", "drawing", "delete"),
    ("board", "rules", "set"), ("board", "rules", "unset"),
    ("board", "group", "move"), ("board", "group", "flip"),
    ("board", "waive"),
    ("board", "create"), ("board", "edit"), ("board", "delete"),
    ("board", "place"), ("board", "unplace"),
    # Stage 8 (design 1036).
    ("board", "route"), ("board", "pair"), ("board", "tune"),
    ("board", "track", "drag"), ("board", "via", "move"), ("board", "via", "edit"),
    # Stage 9 (design 1037).
    ("board", "envelope", "apply"), ("board", "envelope", "detach"),
    # The gate (design 1145, plan 11.F): the import, its update, and the
    # one circuit change the briefs ask for, a part's footprint.
    ("import", "design"), ("import", "update"),
    ("libcomp", "create"), ("libcomp", "edit"), ("component", "edit"),
    # Stage 17 (design 1358): fanout, and the swap and unroute of 17.A,
    # which ryueda 22.C's gate round (gate-altium-3) also used: the
    # footprint swapped on the board, and a part's connections taken off.
    ("board", "fanout"), ("board", "unroute"), ("board", "swap"),
]
# What stands for the round's source folder in an `import design` (ryueda
# 11.F): the replay names the fetched corpus's copy.
SOURCE = "{source}"
# What stands for the envelope's path in an `envelope apply` (ryueda 9.D):
# the replay names the committed copy,
# `tests/data/envelope/enclosure.envelope.json`.
ENVELOPE = "{envelope}"
# What an add's answer lists its made objects under, where it isn't the
# noun's plural.
MADE = {"text": "drawings"}
GATE_HEADER = """//! The gate's {project} migration (design 1145, plan 11.F): the writes
//! agent round `{{round}}` gave through the CLI, in order, as
//! `scripts/board-round/fixture.py` took them from its call log (undone
//! writes and dry runs left out, every ID the round was answered pinned
//! with `--id`, routed tracks and vias renamed to the IDs their pinned
//! `--id` gives, the import's source as `{{{{source}}}}`). Replayed into an
//! empty project with `{{{{source}}}}` the fetched {source}
//! (`tests/import/pinned.txt`), the import checks clean, {part} is 0805,
//! `board drc` finds no error (waivers only the import's own, `board waive
//! --from-import`, ryueda 22.C) and the fabrication package exports
//! (`import_corpus.rs`, `the_gate_rounds_replay`). Change it by running a
//! round again, not by hand.

#![allow(dead_code)]

"""
HEADERS = {
    "gate-kicad": GATE_HEADER.format(project="KiCad", source="GB-CART256K-A", part="C4"),
    "gate-altium": GATE_HEADER.format(project="Altium", source="gbpp", part="C8"),
    "rp2040": """//! The RP2040's board (design 1036, plan 8.D): the board writes agent
//! round `{round}` gave through the CLI, in order, as
//! `scripts/board-round/fixture.py` took them from its call log (undone
//! writes and dry runs left out, every ID the round was answered pinned
//! with `--id`, routed tracks and vias renamed to the IDs their pinned
//! `--id` gives). Replayed after `rp2040::script()` and
//! `rp2040_parts::script()`, the board is four layers on `jlc-4l`, routed
//! by `board route`, `pair` and `tune`, DRC clean with no waiver, and
//! exports. Change it by running a round again, not by hand.

#![allow(dead_code)]

""",
    "rp2040-searched": """//! The RP2040 with its Tag-Connect, routed (design 1358, plan 17.D): the
//! board writes agent round `{round}` gave through the CLI, in order, as
//! `scripts/board-round/fixture.py` took them from its call log (undone
//! writes and dry runs left out, every ID the round was answered pinned
//! with `--id`, routed and fanned tracks and vias renamed to the IDs
//! their pinned `--id` gives). Replayed after `rp2040::script()`,
//! `rp2040_parts::script()`, `rp2040_parts::tag_connect()`,
//! `rp2040_board::placed()` and `rp2040_parts::tag_connect_placed()`, the
//! board is routed by `board fanout`, `route` (searching), `pair` and
//! `tune`, DRC clean with no waiver, and exports. Change it by running a
//! round again, not by hand.

#![allow(dead_code)]

/// The RP2040's board, which the round routed.
pub use super::rp2040_board::BOARD;

""",
    "enclosure": """//! The buck fitted to its enclosure (design 1037, plan 9.D): the board
//! writes agent round `{round}` gave through the CLI, in order, as
//! `scripts/board-round/fixture.py` took them from its call log (undone
//! writes left out, every ID the round was answered pinned with `--id`).
//! Replayed after `buck::script()`, `buck_parts::script()`,
//! `buck_bodies::footprints()` and `buck_board::script()`, with `{{envelope}}`
//! naming `tests/data/envelope/enclosure.envelope.json`, the board has
//! the enclosure's outline, holes and lid keepout, DRC clean with no
//! waiver. Change it by running a round again, not by hand.

#![allow(dead_code)]

/// The buck's board, which the round fitted.
pub use super::buck_board::BOARD;

""",
    "breakout": """//! The sensor breakout's board (design 732, plan 5.D): the board writes
//! agent round `{round}` gave through the CLI, in order, as
//! `scripts/board-round/fixture.py` took them from its call log (undone
//! writes left out, every ID the round was answered pinned with `--id`).
//! Replayed after `breakout::script()`, the board is DRC clean and
//! exports. Change it by running a round again, not by hand.

#![allow(dead_code)]

""",
    "buck": """//! The buck supply's board (design 924, plan 7.G): the board writes
//! agent round `{round}` gave through the CLI, in order, as
//! `scripts/board-round/fixture.py` took them from its call log (undone
//! writes left out, every ID the round was answered pinned with `--id`).
//! Replayed after `buck::script()` and `buck_parts::script()`, the board
//! is four layers on `jlc-4l` with a ground plane and pours, DRC clean
//! with no waiver, and exports. Change it by running a round again, not
//! by hand.

#![allow(dead_code)]

""",
}


def split(arg):
    """`--flag=value` as (`--flag`, value); anything else as (arg, None)."""
    if arg.startswith("--") and "=" in arg:
        flag, value = arg.split("=", 1)
        return flag, value
    return arg, None


def positionals(args):
    """The words of `args` that are neither flags nor a flag's values."""
    out, i = [], 0
    while i < len(args):
        flag, inline = split(args[i])
        if flag == "--path" and inline is None:
            i += 1
            while i < len(args) and not args[i].startswith("-"):
                i += 1
            continue
        if flag in VALUED and inline is None:
            i += 2
            continue
        if not flag.startswith("-"):
            out.append(flag)
        i += 1
    return out


def command(args):
    """The board write `args` makes, `("undo",)`, `("redo",)`, or None.
    A call for help (`--help`, `-h`, `help`) writes nothing, nor does a
    `--check`."""
    words = positionals(args)
    if "--help" in args or "-h" in args or "help" in words[:4]:
        return None
    if any(split(a)[0] == "--check" for a in args):
        return None
    # `board route --candidates K` answers routes and writes none (17.B).
    if words[:2] == ["board", "route"]:
        ops = value(args, "--ops")
        asked = json.loads(ops) if ops is not None and not ops.startswith("@") else {}
        if value(args, "--candidates") is not None or (
                isinstance(asked, dict) and asked.get("candidates") is not None):
            return None
    for w in WRITES:
        if tuple(words[: len(w)]) == w:
            return w
    if words[:1] in (["undo"], ["redo"]):
        return (words[0],)
    return None


def stripped(args):
    """`args` without the flags DROPPED names."""
    out, i = [], 0
    while i < len(args):
        flag, inline = split(args[i])
        if flag in DROPPED:
            i += 1 + (DROPPED[flag] if inline is None else 0)
            continue
        out.append(args[i])
        i += 1
    return out


def value(args, flag):
    """The value `args` gives `flag`, or None."""
    for i, a in enumerate(args):
        f, inline = split(a)
        if f == flag:
            if inline is not None:
                return inline
            return args[i + 1] if i + 1 < len(args) else None
    return None


def set_value(args, flag, new):
    """`args` with `flag`'s value replaced by `new`."""
    out = list(args)
    for i, a in enumerate(out):
        f, inline = split(a)
        if f == flag:
            if inline is not None:
                out[i] = f"{flag}={new}"
            else:
                out[i + 1] = new
            return out
    raise KeyError(flag)


def pinned(cmd, args, answer):
    """`args` with every ID its answer gave pinned."""
    result = (answer or {}).get("result") or {}
    if cmd == ("board", "create"):
        if value(args, "--id") is None:
            args = args + ["--id", result["reference"].split("/", 1)[1]]
        return args
    if len(cmd) == 3 and cmd[2] == "add":
        made = result[MADE.get(cmd[1], cmd[1] + "s")]
        ops = value(args, "--ops")
        if ops is not None:
            asks = json.loads(ops)
            for ask, m in zip(asks, made):
                if not ask.get("id"):
                    ask["id"] = m["id"]
            return set_value(args, "--ops", json.dumps(asks, separators=(",", ":")))
        if value(args, "--id") is None:
            args = args + ["--id", made[0]["id"]]
    return args


def rename(text, ids, bare=False):
    """An anchor (`track/<id>`, `track/<id>:end`, `track/<id>@X,Y`,
    `via/<id>`) with its routed ID renamed; with `bare`, an argument that
    is an ID itself."""
    if bare and text in ids:
        return ids[text]
    for kind in ("track/", "via/"):
        if text.startswith(kind):
            rest = text[len(kind):]
            for sep in (":", "@"):
                head, s, tail = rest.partition(sep)
                if s and head in ids:
                    return kind + ids[head] + s + tail
            if rest in ids:
                return kind + ids[rest]
    return text


def renamed_json(v, ids):
    """A JSON value with every string `rename`d."""
    if isinstance(v, str):
        return rename(v, ids)
    if isinstance(v, list):
        return [renamed_json(x, ids) for x in v]
    if isinstance(v, dict):
        return {k: renamed_json(x, ids) for k, x in v.items()}
    return v


def renamed_args(args, ids):
    """`args` with every anchor, and every `--ops` string, renamed; the
    items a `board track …` or `board via …` command names, and `--track`'s
    value, renamed as bare IDs."""
    out = []
    words = positionals(args)
    # Every item a `board track …` or `board via …` names after its board
    # (`track delete` takes several).
    items = set(words[4:]) if len(words) > 4 and words[1] in ("track", "via") else set()
    for i, a in enumerate(args):
        flag, inline = split(a)
        prev = split(args[i - 1]) if i > 0 else ("", None)
        if prev == ("--track", None) or a in items:
            out.append(rename(a, ids, bare=True))
        elif flag == "--track" and inline is not None:
            out.append("--track=" + rename(inline, ids, bare=True))
        elif prev[0] == "--ops" and prev[1] is None:
            ops = json.loads(a)
            out.append(json.dumps(renamed_json(ops, ids), separators=(",", ":")))
        elif flag == "--ops" and inline is not None:
            out.append("--ops=" + json.dumps(renamed_json(json.loads(inline), ids),
                                             separators=(",", ":")))
        else:
            out.append(rename(a, ids))
    return out


ROUTED = {("board", "route"): "r", ("board", "pair"): "p"}


def routed(cmd, args, answer, n, ids):
    """A route or pair pinned with `--id` (`r<n>`, `p<n>`) unless it gave
    one, and its answered tracks and vias added to `ids` under the names
    that `--id` makes: `<id>-<i>`, `<id>-v<i>` for a route; for a pair,
    each half's `<id>-p<i>`, `<id>-n<i>`, `<id>-pv<i>`, `<id>-nv<i>`, the
    first net the answer lists the `p` half."""
    result = (answer or {}).get("result") or {}
    if "tracks" not in result:
        raise SystemExit(" ".join(args) + ": its answer names no tracks; run without --brief")
    ops = value(args, "--ops")
    asked = json.loads(ops) if ops is not None else None
    given = (asked or {}).get("id") if asked is not None else value(args, "--id")
    prefix = given or f"{ROUTED[cmd]}{n}"
    if not given:
        if asked is not None:
            asked["id"] = prefix
            args = set_value(args, "--ops", json.dumps(asked, separators=(",", ":")))
        else:
            args = args + ["--id", prefix]
    tracks, vias = result.get("tracks") or [], result.get("vias") or []
    if cmd == ("board", "route"):
        for i, t in enumerate(tracks):
            ids[t["id"]] = f"{prefix}-{i}"
        for i, v in enumerate(vias):
            ids[v["id"]] = f"{prefix}-v{i}"
        return args
    tags, count = {}, {}
    for t in tracks:
        net = (t.get("track") or {}).get("net")
        tag = tags.setdefault(net, "p" if not tags else "n")
        i = count.get(tag, 0)
        count[tag] = i + 1
        ids[t["id"]] = f"{prefix}-{tag}{i}"
    for v in vias:
        net = (v.get("via") or {}).get("net")
        tag = tags.get(net, "p" if not tags else "n") + "v"
        i = count.get(tag, 0)
        count[tag] = i + 1
        ids[v["id"]] = f"{prefix}-{tag}{i}"
    return args


FANOUT = ("board", "fanout")


def slug(pad):
    """A pad's name as `board fanout --id` writes it into an ID (17.D):
    `U3/57` as `u3-57`."""
    out = []
    for c in pad:
        if c in "abcdefghijklmnopqrstuvwxyz0123456789_-":
            out.append(c)
        elif "A" <= c <= "Z":
            out.append(c.lower())
        else:
            out.append("-")
    return "".join(out)


def fanned(args, answer, n, ids):
    """A fanout pinned with `--id f<n>` unless it gave one, and each pad's
    answered via and stub tracks added to `ids` under the names that
    `--id` makes: `<id>-<pad>-v0` and `<id>-<pad>-<i>`."""
    result = (answer or {}).get("result") or {}
    pads = result.get("fanned")
    if not isinstance(pads, list):
        raise SystemExit(" ".join(args) + ": its answer lists no pads; run without --brief")
    prefix = value(args, "--id")
    if prefix is None:
        prefix = f"f{n}"
        args = args + ["--id", prefix]
    for f in pads:
        name = f"{prefix}-{slug(f['pad'])}"
        via = (f.get("via") or {}).get("id")
        if via:
            ids[via] = f"{name}-v0"
        for i, t in enumerate((f.get("stub") or {}).get("tracks") or []):
            ids[t] = f"{name}-{i}"
    return args


def via_ops(answer):
    """A `via add`'s --ops rebuilt from the vias its answer made."""
    out = []
    for m in ((answer or {}).get("result") or {}).get("vias") or []:
        v = m.get("via") or {}
        ask = {"net": v.get("net"), "at": v.get("at"), "drill": v.get("drill_nm"),
               "diameter": v.get("diameter_nm")}
        for k in ("from", "to"):
            if v.get(k) is not None:
                ask[k] = v[k]
        ask["id"] = m["id"]
        out.append(ask)
    return out


def inlined(cmd, args, entry, base):
    """`args` with an `--ops @FILE` replaced by the file's JSON: as the log
    recorded it (`ops_file`), else a `via add`'s rebuilt from its answer,
    else read from `base` (the round's project folder). Refused by name
    when none can give it (ryueda 8.D, round rp2040-2)."""
    for i, a in enumerate(args):
        flag, inline = split(a)
        if flag != "--ops":
            continue
        text = inline if inline is not None else (args[i + 1] if i + 1 < len(args) else "")
        if not text.startswith("@"):
            return args
        path = text[1:]
        if entry.get("ops_file") is not None:
            ops = entry["ops_file"]
        elif cmd == ("board", "via", "add") and via_ops(entry.get("answer")):
            ops = json.dumps(via_ops(entry.get("answer")))
        else:
            try:
                with open(os.path.join(base or ".", path), encoding="utf-8") as f:
                    ops = f.read()
            except OSError:
                raise SystemExit(" ".join(args) + f": --ops @{path} is neither in the log nor readable")
        ops = json.dumps(json.loads(ops), separators=(",", ":"))
        if inline is not None:
            return args[:i] + ["--ops=" + ops] + args[i + 1:]
        return args[: i + 1] + [ops] + args[i + 2:]
    return args


def sourced(args, base):
    """An `import design`'s path as `{source}` and its path within the
    round's source folder (ryueda 11.F). The round's source is `source`
    beside its project folder, `base`; a path outside it is refused, since
    the replay couldn't find it."""
    pos = positionals(args)
    if len(pos) < 3:
        return args
    path = pos[2]
    project = base or "."
    full = os.path.normpath(path if os.path.isabs(path) else os.path.join(project, path))
    source = os.path.normpath(os.path.join(project, os.pardir, "source"))
    rel = os.path.relpath(full, source)
    if rel == os.pardir or rel.startswith(os.pardir + os.sep):
        raise SystemExit(" ".join(args) + f": {path} is not in the round's source folder")
    new = SOURCE if rel == os.curdir else SOURCE + "/" + rel.replace(os.sep, "/")
    i = args.index(path)
    return args[:i] + [new] + args[i + 1:]


def fixture(lines, base=None):
    """The writes a log's lines leave applied, as (command, args), and the
    other calls that succeeded. A dry run is neither: it wrote nothing.
    `base` is the round's project folder, for `--ops @FILE` (see
    `inlined`)."""
    kept, undone, other = [], [], []
    for line in lines:
        if not line.strip():
            continue
        e = json.loads(line)
        if e.get("exit") != 0:
            continue
        if "--dry-run" in e["args"]:
            continue
        cmd = command(e["args"])
        if cmd is None:
            other.append(e["args"])
        elif cmd == ("undo",):
            if kept:
                undone.append(kept.pop())
        elif cmd == ("redo",):
            if undone:
                kept.append(undone.pop())
        else:
            args = inlined(cmd, stripped(e["args"]), e, base)
            if cmd == ("import", "design"):
                args = sourced(args, base)
            if cmd == ("board", "envelope", "apply"):
                pos = positionals(args)
                args = [ENVELOPE if a == pos[-1] else a for a in args]
            kept.append((cmd, args, e.get("answer")))
            undone.clear()
    # Pinned and renamed in the order that stays applied, so an undone
    # route's IDs never enter the map.
    applied, ids, n = [], {}, {}
    for cmd, args, answer in kept:
        args = renamed_args(args, ids)
        if cmd in ROUTED:
            n[cmd] = n.get(cmd, 0) + 1
            args = routed(cmd, args, answer, n[cmd], ids)
        elif cmd == FANOUT:
            n[cmd] = n.get(cmd, 0) + 1
            args = fanned(args, answer, n[cmd], ids)
        else:
            args = pinned(cmd, args, answer)
        applied.append((cmd, args))
    return applied, other


def rust_str(s):
    """`s` as a Rust string literal."""
    out = []
    for ch in s:
        if ch in '"\\':
            out.append("\\" + ch)
        elif ch == "\n":
            out.append("\\n")
        elif ord(ch) < 0x20 or ord(ch) == 0x7F:
            out.append("\\u{%x}" % ord(ch))
        else:
            out.append(ch)
    return '"' + "".join(out) + '"'


def render(applied, round_name, circuit="breakout"):
    """The fixture's Rust source."""
    boards = [value(a, "--id") for c, a in applied if c == ("board", "create")]
    out = [HEADERS[circuit].format(round=round_name)]
    if circuit not in ("enclosure", "rp2040-searched") and not circuit.startswith("gate-"):
        if not boards:
            raise SystemExit("the round created no board")
        out.append("/// The board's ID.\n")
        out.append(f"pub const BOARD: &str = {rust_str(boards[-1])};\n\n")
    if circuit.startswith("gate-"):
        out.append("/// The round's writes, in the order it gave them.\n")
    else:
        out.append("/// The board's commands, in the order the round gave them.\n")
    out.append("pub fn script() -> Vec<Vec<String>> {\n")
    out.append("    let commands: &[&[&str]] = &[\n")
    for _, args in applied:
        out.append("        &[" + ", ".join(rust_str(a) for a in args) + "],\n")
    out.append("    ];\n")
    out.append("    commands\n        .iter()\n")
    out.append("        .map(|c| c.iter().map(|s| (*s).to_owned()).collect())\n")
    out.append("        .collect()\n}\n")
    return "".join(out)


# ryucad's writes (the enclosure round, ryueda 9.D): the first words of each.
RYUCAD_WRITES = [
    ("import",), ("part", "create"), ("part", "delete"), ("part", "rename"),
    ("feature", "add"), ("feature", "edit"), ("feature", "delete"),
    ("sketch", "edit"), ("assembly", "move"), ("param", "set"), ("param", "delete"),
    ("undo",), ("redo",),
]
RYUCAD_VALUED = {
    "-C", "--of", "--origin", "--z", "--x", "--param", "--id", "--face", "--x-axis",
    "--keepout", "--out", "--expect", "--rev", "--instance", "--update", "--into",
    "--product", "--search", "--sketch", "--point", "--diameter", "--depth",
    "--radius", "--edge", "--operation", "--again", "--check", "--a", "--b",
    "--distance", "--angle", "--unit", "--schema", "--size", "--view",
}
RYUCAD_DROPPED = {"-C": 1, "--expect": 1, "--pretty": 0, "--progress": 0}


def ryucad_positionals(args):
    """The words of ryucad's `args` that are neither flags nor values."""
    out, skip = [], False
    for a in args:
        if skip:
            skip = False
            continue
        flag, inline = split(a)
        if flag.startswith("-"):
            skip = flag in RYUCAD_VALUED and inline is None
            continue
        out.append(a)
    return out


def ryucad_command(args):
    """The ryucad write `args` is (its first words), or None for a read, a
    dry run, a check or a help."""
    if any(split(a)[0] in ("--help", "-h", "--dry-run", "--check") for a in args):
        return None
    pos = ryucad_positionals(args)
    for w in RYUCAD_WRITES:
        if tuple(pos[: len(w)]) == w:
            return w
    return None


def ryucad_stripped(args):
    """ryucad's `args` without the flags RYUCAD_DROPPED names."""
    out, skip = [], 0
    for a in args:
        if skip:
            skip -= 1
            continue
        flag, inline = split(a)
        if flag in RYUCAD_DROPPED:
            skip = 0 if inline is not None else RYUCAD_DROPPED[flag]
            continue
        out.append(a)
    return out


def ryucad_fixture(lines):
    """The ryucad writes a log's lines leave applied (undo and redo
    replayed), a `feature add`'s answered ID pinned with `--id`, an
    import's document named `{pcba}/<its file name>`; and the last
    `envelope` call that succeeded, less its `--out`."""
    kept, undone, envelope = [], [], None
    for line in lines:
        if not line.strip():
            continue
        e = json.loads(line)
        if e.get("exit") != 0:
            continue
        args = ryucad_stripped(e["args"])
        pos = ryucad_positionals(args)
        if pos[:1] == ["envelope"]:
            if not any(split(a)[0] in ("--check", "--again", "--help", "-h") for a in args):
                envelope, skip = [], False
                for a in args:
                    if skip:
                        skip = False
                    elif a == "--out":
                        skip = True
                    elif not a.startswith("--out="):
                        envelope.append(a)
            continue
        cmd = ryucad_command(args)
        if cmd is None:
            continue
        if cmd == ("undo",):
            if kept:
                undone.append(kept.pop())
            continue
        if cmd == ("redo",):
            if undone:
                kept.append(undone.pop())
            continue
        if cmd == ("import",):
            docs = [a for a in ryucad_positionals(args)[1:] if a.endswith(".pcba.json")]
            args = [("{pcba}/" + os.path.basename(a)) if a in docs else a for a in args]
        if cmd == ("feature", "add") and value(args, "--id") is None:
            fid = (((e.get("answer") or {}).get("result") or {}).get("feature") or {}).get("id")
            if fid:
                args = args + ["--id", fid]
        kept.append(args)
        undone.clear()
    return kept, envelope


def render_ryucad(applied, envelope, round_name):
    """ryucad's fixture's Rust source."""
    out = [f"""//! The enclosure round's ryucad writes (design 1037, plan 9.D): what
//! agent round `{round_name}` gave ryucad's CLI, in order, as
//! `scripts/board-round/fixture.py --ryucad` took them from its call log
//! (undone writes left out, every feature's ID pinned). `{{pcba}}` names
//! the PCBA folder (`tests/data/pcba/enclosure`, which ryueda's golden
//! writes). Replayed on the corpus's `enclosure` by `common/enclosure.rs`.
//! Change it by running a round again, not by hand.

#![allow(dead_code)]

"""]
    out.append("/// The round's `ryucad envelope` call, less its `--out`.\n")
    out.append("pub const ENVELOPE: &[&str] = &["
               + ", ".join(rust_str(a) for a in envelope or []) + "];\n\n")
    out.append("/// The round's ryucad writes, in order.\n")
    out.append("pub fn script() -> Vec<Vec<String>> {\n")
    out.append("    let commands: &[&[&str]] = &[\n")
    for args in applied:
        out.append("        &[" + ", ".join(rust_str(a) for a in args) + "],\n")
    out.append("    ];\n")
    out.append("    commands\n        .iter()\n")
    out.append("        .map(|c| c.iter().map(|s| (*s).to_owned()).collect())\n")
    out.append("        .collect()\n}\n")
    return "".join(out)


def main():
    if len(sys.argv) == 4 and sys.argv[1] == "--ryucad":
        with open(sys.argv[2], encoding="utf-8") as f:
            applied, envelope = ryucad_fixture(f)
        if envelope is None:
            sys.exit("the round wrote no envelope")
        sys.stdout.write(render_ryucad(applied, envelope, sys.argv[3]))
        return
    if len(sys.argv) not in (3, 4, 5):
        sys.exit("usage: fixture.py <calls.jsonl> <round name> [breakout|buck|rp2040|rp2040-searched|enclosure|gate-kicad|gate-altium] [<project folder>]\n"
                 "       fixture.py --ryucad <calls-ryucad.jsonl> <round name>")
    circuit = sys.argv[3] if len(sys.argv) >= 4 else "breakout"
    base = sys.argv[4] if len(sys.argv) == 5 else None
    with open(sys.argv[1], encoding="utf-8") as f:
        applied, other = fixture(f, base)
    for args in other:
        print("not in the fixture: ryueda " + " ".join(args), file=sys.stderr)
    sys.stdout.write(render(applied, sys.argv[2], circuit))


if __name__ == "__main__":
    main()
