#!/bin/sh
# CI's times on main over a week (ryucad 51.F): Windows' build and test
# jobs, macOS's jobs (its one job before ryucad 53.B, its build and
# slices after), the run's start to macOS's last job, how long macOS's
# jobs waited for a runner, and the run's wall time.
#
# usage: sh scripts/ci-times.sh [since YYYY-MM-DD] [until YYYY-MM-DD]
#
# Reads ci.yml's completed runs on pushes to main (one paged call), then
# each run's jobs (one call a run, 100 jobs a page), and prints the median,
# p90 and maximum minutes of each measure, with the count of Windows jobs
# cancelled. A week of main is about 80 runs, so about 81 calls of the
# account's 5,000 an hour, which every session shares: run it at most once
# a day, and judge a CI change by the week before against the week after,
# never by one run.
set -eu
since=${1:-$(date -u -d '7 days ago' +%Y-%m-%d 2>/dev/null || date -u -v-7d +%Y-%m-%d)}
until=${2:-$(date -u +%Y-%m-%d)}
repo=${GITHUB_REPOSITORY:-Seiraiyu/ryucad}
gh api --paginate "repos/$repo/actions/workflows/ci.yml/runs?branch=main&event=push&status=completed&per_page=100&created=$since..$until" \
  --jq '.workflow_runs[].id' |
while read -r r; do
  gh api --paginate "repos/$repo/actions/runs/$r/jobs?filter=latest&per_page=100" \
    --jq ".jobs[] | select(.started_at != null and .completed_at != null) | \"$r\t\(.name)\t\(.conclusion)\t\(.created_at)\t\(.started_at)\t\(.completed_at)\""
done | python3 -I -c '
import sys, datetime as dt
def t(s): return dt.datetime.fromisoformat(s.replace("Z", "+00:00"))
def mins(a, b): return (b - a).total_seconds() / 60
runs = {}
for line in sys.stdin:
    r, name, concl, c, a, b = line.rstrip("\n").split("\t")
    runs.setdefault(r, []).append((name, concl, t(a), t(b), t(c)))
rows = {k: [] for k in ("Windows build", "Windows slowest test job",
        "Windows, its build start to its last job", "macOS job", "macOS build",
        "macOS slowest test slice", "run start to the last macOS job",
        "macOS waiting for a runner", "run, wall")}
cancelled = 0
for jobs in runs.values():
    win = [j for j in jobs if "windows" in j[0].lower() and not j[0].startswith("clippy")]
    cancelled += sum(1 for j in win if j[1] == "cancelled")
    builds = [j for j in win if j[0].startswith("build")]
    tests = [j for j in win if not j[0].startswith("build")]
    rows["Windows build"] += [mins(j[2], j[3]) for j in builds]
    if tests: rows["Windows slowest test job"].append(max(mins(j[2], j[3]) for j in tests))
    if builds: rows["Windows, its build start to its last job"].append(mins(min(j[2] for j in builds), max(j[3] for j in win)))
    rows["macOS job"] += [mins(j[2], j[3]) for j in jobs if j[0] == "macos-latest" and j[1] == "success"]
    mac = [j for j in jobs if "macos" in j[0]]
    mbuild = [j for j in mac if j[0] == "build (macos-latest)"]
    slices = [j for j in mac if j[0].startswith("macos-latest (")]
    rows["macOS build"] += [mins(j[2], j[3]) for j in mbuild]
    if slices: rows["macOS slowest test slice"].append(max(mins(j[2], j[3]) for j in slices))
    if mac: rows["run start to the last macOS job"].append(mins(min(j[2] for j in jobs), max(j[3] for j in mac)))
    # A slice is ready when its build ends, whenever GitHub created it.
    for j in mac:
        ready = max([j[4]] + ([b[3] for b in mbuild] if j in slices else []))
        rows["macOS waiting for a runner"].append(max(0.0, mins(ready, j[2])))
    rows["run, wall"].append(mins(min(j[2] for j in jobs), max(j[3] for j in jobs)))
def q(xs, p):
    xs = sorted(xs); return xs[min(len(xs) - 1, int(p * len(xs)))]
print(f"{len(runs)} runs of ci.yml on main")
print("| | n | median | p90 | max |\n|---|---|---|---|---|")
for k, xs in rows.items():
    if xs: print(f"| {k} | {len(xs)} | {q(xs, .5):.1f} min | {q(xs, .9):.1f} min | {max(xs):.1f} min |")
print(f"Windows jobs cancelled: {cancelled}")
'
