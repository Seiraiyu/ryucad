#!/usr/bin/env python3
"""Every test a CI run ran, one line each: platform, binary, test.

usage: python3 -I scripts/ci-test-list.py <run id | folder>

With a run id it downloads the run's junit-* artifacts with gh (logged
in); with a folder it reads the junit-<platform>-<job> folders in it.
A test that ran twice on one platform (two partitions overlapping) is
named on stderr and the exit status is 1. Two runs' lists are compared
with diff: ryucad 51.A's proof that the same tests run after the build
moved out of the test jobs.
"""

import os
import subprocess
import sys
import tempfile
import xml.etree.ElementTree as ET


def tests(root):
    """(lines, duplicates): every platform/binary/test, sorted."""
    seen = {}
    for name in sorted(os.listdir(root)):
        if not name.startswith("junit-"):
            continue
        platform = name[len("junit-") :].rsplit("-", 1)[0]
        for folder, _, files in os.walk(os.path.join(root, name)):
            for f in sorted(files):
                if not f.endswith(".xml"):
                    continue
                for case in ET.parse(os.path.join(folder, f)).iter("testcase"):
                    line = f"{platform}\t{case.get('classname')}\t{case.get('name')}"
                    seen[line] = seen.get(line, 0) + 1
    lines = sorted(seen)
    return lines, [line for line in lines if seen[line] > 1]


def main(argv):
    if len(argv) != 2:
        sys.exit(__doc__)
    root = argv[1]
    if not os.path.isdir(root):
        root = tempfile.mkdtemp(prefix="ci-tests-")
        subprocess.run(
            ["gh", "run", "download", argv[1], "-R", "Seiraiyu/ryucad", "-p", "junit-*", "-D", root],
            check=True,
        )
    lines, twice = tests(root)
    for line in lines:
        print(line)
    for line in twice:
        print(f"ran twice: {line}", file=sys.stderr)
    return 1 if twice else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
