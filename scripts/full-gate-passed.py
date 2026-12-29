#!/usr/bin/env python3
"""Did the full tests (full.yml) already pass at this commit? A release
workflow's "full tests needed?" job asks, so no commit is gated twice
(ryucad 58.C, design 1795).

  full-gate-passed.py ask                 in a release workflow's job
  full-gate-passed.py replay SINCE        what it would have said of every
                                          recorded run since a date
                                          (GH_REPO names the repository)
  full-gate-passed.py self-test

`ask` writes full=false when the newest gate at this commit passed, and
full=true otherwise. A gate is a run
- of a workflow in WORKFLOWS, in this repository, started by a tag, by hand
  or by the schedule nightly.yml once had;
- whose commit is this one;
- that has finished, and ran its "full tests / ..." jobs: one that skipped
  them, or that somebody cancelled before any of them failed or timed out,
  says nothing and is looked past.
The newest is the one whose full tests ended last. It passed if every one
of them succeeded in its latest attempt, and GitHub recorded the full.yml
it called at this commit too. So a red gate after a green one runs the
tests again. The rest of that run may be red: a failed publish says
nothing about the tests. A gate started by hand always runs (Q2581). When
unsure (an error, a page missing, an answer of another shape) the tests
run.
Needs gh, and a token that may read actions and checks.
"""
import ast
import json
import os
import subprocess
import sys
from collections import Counter
from concurrent.futures import ThreadPoolExecutor

# Every workflow that calls full.yml as its job `full`, named "full
# tests" (crates/ryu-doc/tests/release_only.rs holds the two to each other).
WORKFLOWS = [
    "nightly.yml",
    "release.yml",
    "ryudfm-release.yml",
    "ryueda-release.yml",
    "ryuplm-release.yml",
]
EVENTS = ["push", "workflow_dispatch", "schedule"]


def gh(path):
    out = subprocess.run(["gh", "api", path], stdout=subprocess.PIPE, check=True, timeout=60)
    return json.loads(out.stdout)


def pages(fetch, path, key):
    """Every item of a listing: fewer than it counts is an error."""
    out, page = [], 1
    while True:
        answer = fetch(f"{path}{'&' if '?' in path else '?'}per_page=100&page={page}")
        out += answer[key]
        if len(out) >= answer["total_count"]:
            return out
        if not answer[key]:
            raise ValueError(f"{path}: {len(out)} of {answer['total_count']} {key}")
        page += 1


def candidate(run, sha, repo):
    """Whether a run may be a gate of this commit, its jobs aside."""
    return (
        run["path"] in [f".github/workflows/{w}" for w in WORKFLOWS]
        and run["head_repository"]["full_name"] == repo
        and run["event"] in EVENTS
        and run["head_sha"] == sha
        and run["status"] == "completed"
    )


def same_full_yml(run, repo):
    called = [w["sha"] for w in run["referenced_workflows"] or []
              if w["path"].startswith(f"{repo}/.github/workflows/full.yml@")]
    return called == [run["head_sha"]]


def full_tests(jobs):
    """The full tests' jobs. A gate that was skipped has one, named just
    "full tests"."""
    return [j for j in jobs if j["name"] == "full tests" or j["name"].startswith("full tests / ")]


def ran(jobs):
    return [j["conclusion"] for j in full_tests(jobs)] not in ([], ["skipped"])


def passed(jobs):
    return ran(jobs) and all(j["conclusion"] == "success" for j in full_tests(jobs))


def verdict(run, jobs, repo):
    """True if this gate passed, False if it did not, None if it says
    nothing: it skipped the full tests, or was cancelled with none red."""
    ends = {j["conclusion"] for j in full_tests(jobs)}
    stopped = run["conclusion"] == "cancelled" and "cancelled" in ends
    if not ran(jobs) or stopped and ends <= {"success", "cancelled", "skipped"}:
        return None
    return passed(jobs) and same_full_yml(run, repo)


def ended(jobs):
    return max(j["completed_at"] for j in full_tests(jobs))


def newest(gates, repo):
    """Of (run, jobs) pairs, the gate whose full tests ended last, and
    whether it passed; or None."""
    said = [(ended(jobs), run, verdict(run, jobs, repo)) for run, jobs in gates if verdict(run, jobs, repo) is not None]
    return max(said, key=lambda s: s[0], default=None)


def stopped_by_hand(job, repo, fetch):
    says = [a["message"] for a in fetch(f"repos/{repo}/check-runs/{job['id']}/annotations?per_page=100")]
    return (any(m.startswith("The run was canceled by ") for m in says)
            and not any("exceeded the maximum execution time" in m for m in says))


def jobs_of(run, repo, fetch):
    """A run's jobs. GitHub calls a job past its time limit cancelled, like
    one somebody stopped; in a cancelled run, only a job whose annotations
    say it was stopped stays "cancelled", and any other is "timed_out"."""
    jobs = pages(fetch, f"repos/{repo}/actions/runs/{run['id']}/jobs?filter=latest", "jobs")
    if run["conclusion"] != "cancelled":
        return jobs
    late = [j["id"] for j in full_tests(jobs) if j["conclusion"] == "cancelled" and not stopped_by_hand(j, repo, fetch)]
    return [{**j, "conclusion": "timed_out"} if j["id"] in late else j for j in jobs]


def last_gate(sha, repo, fetch):
    runs = pages(fetch, f"repos/{repo}/actions/runs?head_sha={sha}", "workflow_runs")
    runs = [r for r in runs if candidate(r, sha, repo)]
    return newest([(r, jobs_of(r, repo, fetch)) for r in runs], repo)


def answer(event, sha, repo, fetch):
    """Whether the full tests must run, and why."""
    if event != "push":
        return True, "Full tests run: this run was started by hand."
    try:
        found = last_gate(sha, repo, fetch)
    except Exception as e:
        return True, f"Full tests run: GitHub could not be asked whether they passed at {sha} ({e!r})."
    if not found:
        return True, f"Full tests run: no earlier run passed them at commit {sha}."
    end, run, green = found
    if not green:
        return True, f"Full tests run: they did not pass when last run at commit {sha}, in run {run['html_url']}, on {end[:10]}."
    return False, f"Full tests NOT run here. They passed at commit {sha} in run {run['html_url']}, on {end[:10]}."


def ask():
    env = os.environ
    full, why = answer(env["GITHUB_EVENT_NAME"], env["GITHUB_SHA"], env["GITHUB_REPOSITORY"], gh)
    print(why if full else f"::notice title=Full tests not run here::{why}")
    with open(env["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as f:
        f.write(why + "\n")
    with open(env["GITHUB_OUTPUT"], "a", encoding="utf-8") as f:
        f.write(f"full={'true' if full else 'false'}\n")


def replay(since, repo, fetch):
    """Every recorded run since a date: what happened to its full tests,
    and what `ask` would have said when it started."""
    runs = []
    for w in WORKFLOWS:
        runs += pages(fetch, f"repos/{repo}/actions/workflows/{w}/runs?created=%3E%3D{since}", "workflow_runs")
    runs.sort(key=lambda r: r["created_at"])
    count = Counter(r["head_sha"] for r in runs)
    read = [r for r in runs if r["status"] == "completed" and (count[r["head_sha"]] > 1 or r["conclusion"] != "success")]
    with ThreadPoolExecutor(8) as pool:
        jobs = dict(zip([r["id"] for r in read], pool.map(lambda r: jobs_of(r, repo, fetch), read)))
    total, saved, red = Counter(), [], [r for r in read if r["conclusion"] != "success"]
    for run in runs:
        if run["id"] not in jobs:
            total["alone at its commit: runs"] += 1
            continue
        before = newest([(r, jobs[r["id"]]) for r in runs if r["id"] in jobs and r["updated_at"] < run["created_at"]
                         and candidate(r, run["head_sha"], repo)], repo)
        did = ran(jobs[run["id"]])
        said = "skip" if run["event"] == "push" and before and before[2] else "run"
        total[f"{'ran' if did else 'did not run'} then, now: {said}"] += 1
        if did and said == "skip":
            saved.append((run, before[1]))
    for k, n in sorted(total.items()):
        print(f"{n:4} {k}")
    print(f"{len(red):4} red or cancelled, {sum(passed(jobs[r['id']]) for r in red)} of them with full tests that passed")
    print("\n| Tag | Commit | Ran again then | Would stand for it |\n|---|---|---|---|")
    for run, by in saved:
        print(f"| {run['head_branch']} | {run['head_sha'][:9]} | {run['id']} | {by['id']} ({by['path'].split('/')[-1]}, {by['event']}) |")


def self_test():
    sha, repo = "a" * 40, "o/r"

    def run(id=1, **over):
        r = {
            "id": id, "path": ".github/workflows/release.yml", "event": "push", "head_sha": sha,
            "head_repository": {"full_name": repo}, "status": "completed", "conclusion": "success",
            "created_at": f"2026-12-0{id}T00:00:00Z", "html_url": f"https://x/{id}",
            "referenced_workflows": [{"path": f"{repo}/.github/workflows/full.yml@{sha}", "sha": sha}],
        }
        return {**r, **over}

    by_hand, too_long = "The run was canceled by @someone.", "The job has exceeded the maximum execution time of 5h45m0s"

    def job(name, conclusion="success", *says):
        return {"id": (*says, "The operation was canceled."), "name": name, "conclusion": conclusion,
                "completed_at": "2026-12-05T10:00:00Z"}

    good = [job("full tests needed?"), job("full tests / a (1/2)"), job("full tests / b")]

    def github(runs, jobs, short=0):
        def fetch(path):
            if path.startswith(f"repos/{repo}/check-runs/("):
                return [{"message": m} for m in ast.literal_eval(path.split("/")[4])]
            assert path.startswith(f"repos/{repo}/actions/runs"), path
            if "/jobs?" in path:
                items, key = jobs[int(path.split("/runs/")[1].split("/")[0])], "jobs"
            else:
                assert f"head_sha={sha}" in path, path
                items, key = runs, "workflow_runs"
            page = int(path.rsplit("page=", 1)[1])
            return {"total_count": len(items) + short, key: items[(page - 1) * 100:page * 100]}
        return fetch

    def full(runs, jobs, event="push", **kw):
        return answer(event, sha, repo, github(runs, jobs, **kw))

    # It passed: by a tag, by hand, by nightly.yml, and with a red publish.
    for over in (
        {}, {"event": "workflow_dispatch"},
        {"path": ".github/workflows/nightly.yml", "event": "schedule"},
        {"path": ".github/workflows/ryuplm-release.yml"},
    ):
        needed, why = full([run(**over)], {1: good})
        assert not needed and "https://x/1" in why and sha in why and "2026-12-05" in why, (over, why)
    assert not full([run(conclusion="failure")], {1: good + [job("publish", "failure")]})[0]
    # The link is to the run that ran them, never to one that skipped them.
    runs = [run(2), run(1)]
    skipped = [job("full tests needed?"), job("full tests", "skipped")]
    needed, why = full(runs, {1: good, 2: skipped})
    assert not needed and "https://x/1" in why, why
    # The newest pass is named, and more jobs than a page holds are read.
    assert "https://x/2" in full(runs, {1: good, 2: good})[1]
    many = [job(f"full tests / {i}") for i in range(120)]
    assert not full([run()], {1: many})[0]
    assert full([run()], {1: many + [job("full tests / last", "failure")]})[0]

    # The newest gate that ran the full tests decides, by when they ended.
    red = [job("full tests / a (1/2)"), job("full tests / b", "failure")]
    stopped = [job("full tests / a (1/2)"), job("full tests / b", "cancelled", by_hand)]
    cancelled = {"conclusion": "cancelled"}

    def ended(jobs, day):
        return [{**j, "completed_at": f"2026-12-{day:02}T10:00:00Z"} for j in jobs]

    def two(first, then, **over):
        return full([run(1), run(2, **over)], {1: ended(first, 5), 2: ended(then, 6)})

    assert two(good, red)[0] and "https://x/2" in two(good, red)[1], "a later red gate"
    assert not two(red, good)[0], "a red gate, then one that passed"
    for then, over in (
        (stopped, cancelled),
        ([], cancelled),
        (skipped, {}),
        (red, {"status": "in_progress", "conclusion": None}),
    ):
        needed, why = two(good, then, **over)
        assert not needed and "https://x/1" in why, (then, over, why)
    # A job that failed or timed out before the run was cancelled was red.
    # GitHub calls a job past its time limit cancelled, and its run too
    # (run 48005531778): only the job's annotations tell it from one that
    # somebody stopped. One that says neither is unclear.
    assert two(good, red + stopped, **cancelled)[0]
    assert two(good, good + [job("full tests / c", "timed_out")], **cancelled)[0]
    for says in ([too_long], [too_long, by_hand], []):
        late = good + [job("full tests / c", "cancelled", *says)]
        needed, why = two(good, late, **cancelled)
        assert needed and "https://x/2" in why, (says, why)
        assert two(good, stopped + late, **cancelled)[0], says
    assert two(good, stopped, conclusion="failure")[0]
    assert two(good, good, referenced_workflows=[])[0]
    # Every full test passed before the run was cancelled, at its publish.
    assert not two(red, good, **cancelled)[0]
    # Two runs at once: the one whose last job ended last is the newest.
    assert full([run(1), run(2)], {1: ended(red[:1], 4) + ended(red[1:], 7), 2: ended(good, 6)})[0]
    # An older run, rerun and red after the newer one passed.
    assert full([run(1), run(2)], {1: ended(red, 7), 2: ended(good, 6)})[0]

    # They run: started by hand, no earlier run, and each way to be unsure.
    assert full([run()], {1: good}, event="workflow_dispatch")[0]
    assert full([], {})[0]
    for bad in ("failure", "cancelled", "skipped", "timed_out", None):
        assert full([run()], {1: good + [job("full tests / c", bad)]})[0], bad
    assert full_tests(skipped) == [job("full tests", "skipped")]
    for none in (skipped, [job("full tests needed?"), job("publish")], []):
        needed, why = full([run()], {1: none})
        assert needed and "no earlier run passed them" in why, (none, why)
    for over in (
        {"status": "in_progress", "conclusion": None},
        {"head_sha": "b" * 40},
        {"referenced_workflows": []},
        {"referenced_workflows": None},
        {"referenced_workflows": [{"path": f"{repo}/.github/workflows/full.yml@x", "sha": "b" * 40}]},
        {"referenced_workflows": [{"path": f"{repo}/.github/workflows/other.yml@x", "sha": sha}]},
        {"head_repository": {"full_name": "fork/r"}},
        {"path": ".github/workflows/ci.yml"},
        {"event": "pull_request"},
    ):
        assert full([run(**over)], {1: good})[0], over
    assert "could not be asked" in full([run()], {1: good}, short=1)[1]
    for broken in ({}, [], {"total_count": 1, "workflow_runs": [{}]}):
        needed, why = answer("push", sha, repo, lambda path: broken)
        assert needed and "could not be asked" in why, broken

    def fails(path):
        raise subprocess.CalledProcessError(1, "gh")

    assert answer("push", sha, repo, fails)[0]


def main(argv):
    if argv[1:] == ["ask"]:
        ask()
    elif argv[1:] == ["self-test"]:
        self_test()
        print("ok")
    elif len(argv) == 3 and argv[1] == "replay":
        replay(argv[2], os.environ["GH_REPO"], gh)
    else:
        sys.exit(__doc__)


if __name__ == "__main__":
    main(sys.argv)
