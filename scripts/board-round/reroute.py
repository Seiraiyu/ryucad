#!/usr/bin/env python3
"""Route again the tracks a board's copper and SMT pad rules name (#1883).

    python3 scripts/board-round/reroute.py <project> <board> [--exe ryueda] [--skip ID...]

Each track that enters a pad off its axis, or bends beside it, is deleted and
routed again through a point on each end pad's axis: every choice is tried with
`board route --dry-run`, and the one with the fewest warnings is kept, if it
adds no error, opens no net and leaves fewer warnings than before. A track
nothing betters is put back. Pairs are left alone: name their tracks with
`--skip`, and route them again with `board pair route`.

It edits the project (each step is one `ryueda undo`, so it needs the daemon:
leave `RYUEDA_NO_DAEMON` unset), and prints the commands
it kept, one JSON array a line, as `tests/support/rp2040_board.rs` holds them.
"""

import argparse
import collections
import itertools
import json
import subprocess
import sys

CODES = {
    "copper_acute_angle",
    "smd_entry",
    "smd_neck",
    "smd_to_corner",
    "smd_to_plane",
}
# How far along a pad's axis the point to route through is tried.
REACH_NM = (550_000, 900_000)
TRIES = 5  # the nearest points to the old way, a pad
PASSES = 2  # clearing one track can make room for another

ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
ap.add_argument("project")
ap.add_argument("board")
ap.add_argument("--exe", default="ryueda")
ap.add_argument("--skip", nargs="*", default=[])
args = ap.parse_args()


def run(*command):
    """A command's result (a DRC with errors has one too), or None where refused."""
    p = subprocess.run(
        [args.exe, "-C", args.project, *command], capture_output=True, text=True
    )
    try:
        answer = json.loads(p.stdout)
    except ValueError:
        sys.exit(f"{' '.join(command)}: {p.stdout[:300]}{p.stderr[:300]}")
    if answer.get("ok"):
        return answer["result"]
    return answer["error"].get("details", {}).get("report")


def must(*command):
    result = run(*command)
    if result is None:
        sys.exit(f"refused: {' '.join(command)}")
    return result


def totals():
    s = must("board", "status", args.board)
    return s["warnings"], s["errors"], s["nets"]["open"]


def named():
    """How many of the findings name each track."""
    found = collections.Counter()
    for f in must("board", "drc", args.board)["findings"]:
        if f["code"] in CODES:
            found.update({x.split("track/")[1] for x in f["refs"] if "track/" in x})
    return found


def mm(p):
    return f"{p[0] / 1e6:.6f},{p[1] / 1e6:.6f}"


def beside(end, toward):
    """Points along both axes of the pad at `end`, those nearest `toward` first."""
    steps = [
        [end[0] + dx * k, end[1] + dy * k]
        for k in REACH_NM
        for dx, dy in ((1, 0), (-1, 0), (0, 1), (0, -1))
    ]
    steps.sort(key=lambda p: abs(p[0] - toward[0]) + abs(p[1] - toward[1]))
    return [None, *steps[: TRIES - 1]]


def best_way(track, faults, before):
    """The route with the fewest warnings, as (errors, warnings, length), command."""
    points, width = track["points"], track["width_nm"]
    best = None
    middles = [[], points[1:-1]] if 2 < len(points) <= 8 else [[]]
    for first, last, middle in itertools.product(
        beside(points[0], points[1]), beside(points[-1], points[-2]), middles
    ):
        command = ["board", "route", args.board, "--net", track["net"]]
        command += ["--from", mm(points[0]), "--to", mm(points[-1])]
        command += ["--layer", track["layer"], "--width", f"{width / 1e6}mm"]
        command += ["--mode", "walkaround", "--search", "off"]
        for p in [first, *middle, last]:
            if p:
                command += ["--through", mm(p)]
        d = run(*command, "--dry-run")
        if d is None:
            continue
        length = sum(d.get("length_nm", {}).values())
        cost = (d["drc"]["errors"], d["drc"]["warnings"], length)
        if best is None or cost < best[0]:
            best = cost, command
        if cost[0] <= before[1] and cost[1] <= before[0] - faults:
            break
    return best


def reroute(name, track, faults, turn):
    """Routes one track again; whether it was bettered."""
    before = totals()
    delete = ["board", "track", "delete", args.board, name]
    if run(*delete) is None:
        return False
    best = best_way(track, faults, before)
    if best and best[0][0] <= before[1] and best[0][1] < before[0]:
        command = [*best[1], "--id", f"{name.replace('-', 'x')}x{turn}"]
        if run(*command) is not None:
            now = totals()
            if now[0] < before[0] and now[1] <= before[1] and now[2] <= before[2]:
                print(json.dumps(delete))
                print(json.dumps(command), flush=True)
                return True
            must("undo")
    must("undo")
    if totals() != before:
        sys.exit(f"{name}: undo left {totals()}, not {before}")
    return False


print("before: warnings, errors, open:", totals(), file=sys.stderr)
for turn in range(PASSES):
    tracks = {
        t["id"]: t for t in must("board", "show", args.board, "--tracks")["tracks"]
    }
    done = 0
    for name, faults in sorted(named().items()):
        track = tracks.get(name)
        if track and name not in args.skip and len(track["points"]) >= 2:
            done += reroute(name, track, faults, turn)
    if not done:
        break
print("after: warnings, errors, open:", totals(), file=sys.stderr)
