#!/usr/bin/env python3
"""The release gate's debug tests (full.yml), part by part: that a split
loses no test and runs none twice (ryucad 58.A, design 1795).

usage: python3 -I scripts/gate-test-list.py list <cargo selection ...>
       python3 -I scripts/gate-test-list.py compare <whole> <part> ...
       python3 -I scripts/gate-test-list.py features [full.yml]
       python3 -I scripts/gate-test-list.py halves [ci.yml]
       python3 -I scripts/gate-test-list.py self-test

`list` builds what `cargo test <selection>` would and prints every test,
one a line: package, target, name. It runs none. `compare` reads such
lists and names every test the parts lose, run twice or add; the exit
status is 1 if there is any.

`features` builds nothing. It reads each part's selection from full.yml
and asks cargo which features each crate the part tests is built with.
A crate must have every feature it has in the whole workspace: a test
gated on a feature that only another crate's dependencies turn on
(ryucad's `bench`, on through ryucad-app's tests) otherwise drops out of
the part without a word. ci.yml runs it.

`halves` asks the same of ci.yml's two builds, each in two halves, of the
crates a half only links too, and that on each system every crate is in
exactly one half. The two systems may split differently.
"""

import json
import os
import re
import subprocess
import sys


def cargo(args):
    """`cargo <args>`'s standard output; its errors go to the terminal."""
    return subprocess.run(["cargo", *args], check=True, stdout=subprocess.PIPE, text=True).stdout


def tests(selection):
    """Every (package, target, test) of `cargo test <selection>`."""
    found = []
    built = cargo(["test", *selection, "--no-run", "--message-format=json"])
    for line in built.splitlines():
        if not line.startswith("{"):
            continue
        m = json.loads(line)
        if m.get("reason") != "compiler-artifact" or not m.get("executable") or not m["profile"]["test"]:
            continue
        folder = os.path.dirname(m["manifest_path"])
        target = f"{m['target']['kind'][0]}:{m['target']['name']}"
        out = subprocess.run(
            [m["executable"], "--list", "--format", "terse"],
            check=True, stdout=subprocess.PIPE, text=True, cwd=folder,
        ).stdout
        names = [t[: -len(": test")] for t in out.splitlines() if t.endswith(": test")]
        found += [(os.path.basename(folder), target, n) for n in names]
    # A doctest's name starts with its file, so its crate is in it.
    out = cargo(["test", *selection, "--doc", "--", "--list", "--format", "terse"])
    for t in out.splitlines():
        if t.endswith(": test"):
            name = t[: -len(": test")].replace("\\", "/")
            found.append((name.split("/")[1] if name.startswith("crates/") else "?", "doc", name))
    return found


def compare(whole, parts):
    """What `parts` (name -> lines) get wrong against `whole`, a line each."""
    seen = {}
    for t in whole:
        seen[t] = seen.get(t, 0) + 1
    wrong = [f"twice in the whole: {t}" for t in sorted(seen) if seen[t] > 1]
    where = {}
    for name, lines in parts.items():
        for t in lines:
            where.setdefault(t, []).append(name)
    have = set(whole)
    wrong += [f"in no part: {t}" for t in sorted(have - set(where))]
    wrong += [f"only in {', '.join(where[t])}, not in the whole: {t}" for t in sorted(set(where) - have)]
    wrong += [f"twice, in {' and '.join(p)}: {t}" for t, p in sorted(where.items()) if len(p) > 1]
    return wrong


LEG = re.compile(r"- \{ os: ([\w.-]+), part: (\d+), of: (\d+), tests: \"([^\"]*)\" \}")


def entries(workflow, job):
    """The entries of `job`'s `include:` list, one a line."""
    out, name, inside = [], None, False
    for line in workflow.splitlines():
        text = line.strip()
        if not text or text.startswith("#"):
            continue
        indent = len(line) - len(line.lstrip())
        if indent == 2:
            name, inside = text.rstrip(":"), False
        elif name == job and text == "include:":
            inside, deep = True, indent
        elif inside and indent <= deep:
            inside = False
        elif inside and text.startswith("- "):
            out.append(text)
    return out


def legs(workflow):
    """Each distinct selection of full.yml's debug-test parts, and where;
    and the entries this can't read, each a part that nothing would check."""
    out, unread = {}, []
    for job in ("native", "devcontainer"):
        for text in entries(workflow, job):
            m = LEG.fullmatch(text)
            if m:
                out.setdefault(m.group(4), []).append(f"{m.group(1)} ({m.group(2)}/{m.group(3)})")
            else:
                unread.append(f"{job}: can't read the part {text}")
    return out, unread


def selected(selection, crates):
    """The crates a selection tests."""
    words = selection.split()
    after = lambda flag: [words[i + 1] for i, w in enumerate(words) if w == flag]
    named = after("-p")
    return set(named) if named else crates - set(after("--exclude"))


def lost(whole, part, chosen):
    """The features `chosen` crates have in `whole` and not in `part`."""
    return [
        f"{c} is built without {', '.join(sorted(whole.get(c, set()) - part.get(c, set())))}"
        for c in sorted(chosen)
        if whole.get(c, set()) - part.get(c, set())
    ]


def resolved(selection, crates):
    """Each workspace crate's features when `selection` is tested."""
    out = {}
    # CI colours cargo's output (CARGO_TERM_COLOR), its "(*)" too, which then
    # read as a feature of its own.
    text = cargo(["tree", "--color", "never", "--locked", "-e", "normal,dev,build", "--prefix", "none", "-f", "{p}|{f}", *selection])
    for line in text.splitlines():
        if "|" in line:
            package, features = line.replace(" (*)", "").split("|", 1)
            name = package.split(" ")[0]
            if name in crates:
                out.setdefault(name, set()).update(f for f in features.split(",") if f)
    return out


def features(path):
    crates = {p["name"] for p in json.loads(cargo(["metadata", "--no-deps", "--format-version", "1"]))["packages"]}
    text = open(path, encoding="utf-8").read()
    parts, unread = legs(text)
    if unread:
        return unread
    if not (entries(text, "native") and entries(text, "devcontainer")):
        return [f"{path} lists no parts for native or for devcontainer"]
    whole = resolved(["--workspace"], crates)
    if set(whole) != crates:
        return [f"cargo tree leaves out {sorted(crates - set(whole))}"]
    wrong = []
    for selection, where in parts.items():
        for line in lost(whole, resolved(selection.split(), crates), selected(selection, crates)):
            wrong.append(f"{', '.join(where)}: {line}, which the whole workspace's tests have; add --features")
    return wrong


HALF = re.compile(r"- \{ half: (\w+), tests: \"([^\"]*)\" \}")


def halves_of(workflow, crates):
    """Each build's halves and their selections in ci.yml, and what is
    wrong with either split."""
    found, wrong = {}, []
    for job in ("build-linux-x64", "build-windows"):
        got = {}
        for text in entries(workflow, job):
            m = HALF.fullmatch(text)
            if m:
                got[m.group(1)] = m.group(2)
            else:
                wrong.append(f"{job}: can't read the half {text}")
        if len(got) != 2:
            wrong.append(f"{job} has {len(got)} halves, not 2")
        for crate in sorted(crates):
            where = [h for h, s in got.items() if crate in selected(s, crates)]
            if len(where) != 1:
                wrong.append(
                    f"{job}: {crate} is in {' and '.join(where) or 'no half'}; name it with -p in the one half "
                    "and with --exclude in the other, or in neither"
                )
        found[job] = got
    return found, wrong


def halves(path):
    crates = {p["name"] for p in json.loads(cargo(["metadata", "--no-deps", "--format-version", "1"]))["packages"]}
    split, wrong = halves_of(open(path, encoding="utf-8").read(), crates)
    if wrong:
        return wrong
    whole = resolved(["--workspace"], crates)
    wrong, parts = [], {}
    for job, got in split.items():
        for half, selection in got.items():
            if selection not in parts:
                parts[selection] = resolved(selection.split(), crates)
            wrong += missing(path, job, half, whole, parts[selection])
    return wrong


def missing(path, job, half, whole, part):
    """What to change for each feature `half` of `job` loses, a line each."""
    return [
        f"{path}: {job}'s {half} half builds {crate} without its feature {feature}, which another crate turns on in the "
        f"whole workspace. In {job}'s line that begins `- {{ half: {half},`, "
        f"add inside the quotes: --features {crate}/{feature}"
        for crate in sorted(part)
        for feature in sorted(whole.get(crate, set()) - part[crate])
    ]


def self_test():
    a, b, c = "x\tlib:x\ta", "x\ttest:cli\ta", "y\tlib:y\tc"
    assert compare([a, b, c], {"1": [a, b], "2": [c]}) == []
    assert compare([a, b, c], {"1": [a], "2": [c]}) == [f"in no part: {b}"]
    assert compare([a, b], {"1": [a, b], "2": [b]}) == [f"twice, in 1 and 2: {b}"]
    assert compare([a], {"1": [a, c]}) == [f"only in 1, not in the whole: {c}"]
    assert compare([a, a], {"1": [a]}) == [f"twice in the whole: {a}"]
    many = [f"x\tlib:x\tt{i}" for i in range(50)]
    assert len(compare(many, {"1": []})) == 50, "every loss is named, none cut off"
    text = '          - { os: ubuntu-latest, part: 1, of: 2, tests: "--workspace --exclude y" }\n'
    text = "jobs:\n  native:\n    strategy:\n      matrix:\n        include:\n          # y is part 2's\n" + text
    end = "    runs-on: x\n    steps:\n      - uses: checkout\n  other:\n        include:\n          - os: x\n"
    assert legs(text + end) == ({"--workspace --exclude y": ["ubuntu-latest (1/2)"]}, [])
    # A line this can't read is a part nobody checks: it is named, never
    # skipped.
    for bad in (
        '- { os: windows-latest, part: 2, of: 2, tests: "-p y", extra: 1 }',
        "- { os: windows-latest, part: 2, of: 2 }",
        "- os: windows-latest",
    ):
        assert legs(f"{text}          {bad}\n{end}")[1] == [f"native: can't read the part {bad}"], bad
    assert selected("--workspace --exclude y", {"x", "y"}) == {"x"}
    assert selected("-p y --features y/f", {"x", "y"}) == {"y"}
    assert lost({"x": {"f", "g"}, "y": {"h"}}, {"x": {"g"}}, {"x"}) == ["x is built without f"]
    assert lost({"x": {"f"}}, {"x": {"f", "more"}}, {"x"}) == []
    two = lambda a, b: "".join(
        f"  {job}:\n      matrix:\n        include:\n          {a}\n          {b}\n"
        for job in ("build-linux-x64", "build-windows")
    )
    a, b = '- { half: k, tests: "-p y" }', '- { half: r, tests: "--workspace --exclude y" }'
    split = {"k": "-p y", "r": "--workspace --exclude y"}
    assert halves_of(two(a, b), {"x", "y"}) == ({"build-linux-x64": split, "build-windows": split}, [])
    both = halves_of(two(a, b.replace(" --exclude y", "")), {"x", "y"})[1]
    assert [w.split(";")[0] for w in both] == ["build-linux-x64: y is in k and r", "build-windows: y is in k and r"], both
    none = halves_of(two(a, b.replace("--workspace --exclude y", "-p z")), {"x", "y", "z"})[1]
    assert [w.split(";")[0] for w in none] == ["build-linux-x64: x is in no half", "build-windows: x is in no half"], none
    assert halves_of(two(a, "- { half: r }"), {"x", "y"})[1][0] == "build-linux-x64: can't read the half - { half: r }"
    # Each system's halves are its own, and each is checked.
    other = two(a, b).replace("-p y", "-p x", 1).replace("--exclude y", "--exclude x", 1)
    linux = {"k": "-p x", "r": "--workspace --exclude x"}
    assert halves_of(other, {"x", "y"}) == ({"build-linux-x64": linux, "build-windows": split}, [])
    lone = halves_of(two(a, b).replace("-p y", "-p x", 1), {"x", "y"})[1]
    assert [w.split(";")[0] for w in lone] == ["build-linux-x64: x is in k and r", "build-linux-x64: y is in no half"], lone
    (line,) = missing("ci.yml", "build-windows", "k", {"x": {"f", "g"}, "z": {"h"}}, {"x": {"g"}})
    assert "build-windows's line that begins `- { half: k,`" in line and line.endswith("--features x/f"), line


def main(argv):
    if argv[1:] == ["self-test"]:
        self_test()
        print("ok")
    elif len(argv) > 2 and argv[1] == "list":
        print("\n".join(sorted("\t".join(t) for t in tests(argv[2:]))))
    elif len(argv) > 3 and argv[1] == "compare":
        read = lambda p: open(p, encoding="utf-8").read().splitlines()
        whole, parts = read(argv[2]), {p: read(p) for p in argv[3:]}
        wrong = compare(whole, parts)
        print("\n".join(wrong), file=sys.stderr) if wrong else None
        print(f"{len(whole)} tests whole, {' + '.join(str(len(p)) for p in parts.values())} in parts, {len(wrong)} wrong")
        return 1 if wrong else 0
    elif len(argv) in (2, 3) and argv[1] == "features":
        wrong = features(argv[2] if len(argv) == 3 else ".github/workflows/full.yml")
        print("\n".join(wrong) or "every part builds its crates with the features the whole workspace does")
        return 1 if wrong else 0
    elif len(argv) in (2, 3) and argv[1] == "halves":
        wrong = halves(argv[2] if len(argv) == 3 else ".github/workflows/ci.yml")
        print("\n".join(wrong) or "every crate is in one half, with the features it has in the whole workspace")
        return 1 if wrong else 0
    else:
        sys.exit(__doc__)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
