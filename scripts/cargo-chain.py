#!/usr/bin/env python3
"""Where a cargo build's time goes, from its --timings report (ryucad 51.F).

usage: python3 -I scripts/cargo-chain.py <cargo-timing.html> [--jobs N] [--top K]

Reads the report's UNIT_DATA and prints the K longest units. For each it
gives:
- when it was ready (the last unit it waits on ended);
- when it started, and how long it waited for a job slot;
- how long it took, with its front end and codegen where cargo recorded them;
- when it ended.
Then it prints three floors:
- the longest chain with no waiting (the build's floor on unlimited cores);
- the sum of every unit's time divided by N slots (its floor on N cores);
- the wall time.
When the second floor is near the wall, the build is bound by work, not by
a chain.
"""
import argparse
import json
import re
import sys


def load(path):
    text = open(path, encoding="utf-8").read()
    m = re.search(r"const UNIT_DATA = (\[.*?\]);\n", text, re.S)
    if not m:
        sys.exit(f"{path}: no UNIT_DATA (not a cargo --timings report?)")
    return json.loads(m.group(1))


def label(u):
    target = u["target"].strip().replace('"', "") or "lib"
    if target.startswith(u["name"] + " "):
        target = target[len(u["name"]) + 1:]
    return f'{u["name"]} {target}'


def main(argv):
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument("report")
    p.add_argument("--jobs", type=int, default=4, help="the build's job slots (default 4)")
    p.add_argument("--top", type=int, default=10, help="how many units to list (default 10)")
    a = p.parse_args(argv)
    units = load(a.report)
    by_index = {u["i"]: u for u in units}
    ready = {u["i"]: 0.0 for u in units}
    preds = {u["i"]: [] for u in units}
    for u in units:
        end = u["start"] + u["duration"]
        for v in u.get("unblocked_units", []) + u.get("unblocked_rmeta_units", []):
            if v in ready:
                ready[v] = max(ready[v], end)
                preds[v].append(u["i"])
    # The longest chain with no waiting, in order of start (a unit's
    # predecessors always start before it).
    floor = {}
    for u in sorted(units, key=lambda u: u["start"]):
        floor[u["i"]] = u["duration"] + max((floor[q] for q in preds[u["i"]] if q in floor), default=0.0)
    wall = max(u["start"] + u["duration"] for u in units)
    work = sum(u["duration"] for u in units)
    print("| unit | ready | start | waited | takes | front end / codegen | ends |")
    print("|---|---|---|---|---|---|---|")
    for u in sorted(units, key=lambda u: -u["duration"])[: a.top]:
        sec = dict(u.get("sections") or [])
        split = ""
        if "frontend" in sec and "codegen" in sec:
            fe = sec["frontend"]["end"] - sec["frontend"]["start"]
            cg = sec["codegen"]["end"] - sec["codegen"]["start"]
            split = f"{fe:.0f} / {cg:.0f}"
        i = u["i"]
        print(f'| {label(u)} | {ready[i]:.0f} | {u["start"]:.0f} | {u["start"] - ready[i]:.0f} '
              f'| {u["duration"]:.0f} | {split} | {u["start"] + u["duration"]:.0f} |')
    end = max(floor, key=floor.get)
    chain = [end]
    while preds[chain[-1]]:
        chain.append(max(preds[chain[-1]], key=lambda q: floor[q]))
    names = " -> ".join(label(by_index[i]) for i in reversed(chain) if by_index[i]["duration"] >= 30)
    print()
    print(f"longest chain with no waiting: {floor[end]:.0f} s ({names})")
    print(f"every unit's time over {a.jobs} slots: {work:.0f} s / {a.jobs} = {work / a.jobs:.0f} s")
    print(f"wall: {wall:.0f} s")


if __name__ == "__main__":
    main(sys.argv[1:])
