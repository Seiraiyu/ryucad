#!/bin/sh
# A product's pitfall entries against their issues (ryueda 15.F, ryucad
# 49): entries whose issue is closed, entries whose issue lacks the
# agent-pitfall label, and open agent-pitfall issues of the product with no
# entry. Run at each release cut; exits 1 when there is work.
#
#   scripts/skills-pitfalls.sh crates/ryueda/skills [owner/repo]
#
# An entry is one line: - **<title>** (#NNNN): what happens; what to do.
# Two GitHub calls in all, never one per entry: the fleet shares one REST
# limit.
set -eu
dir=${1:?usage: skills-pitfalls.sh <skills dir> [owner/repo]}
repo=${2:-Seiraiyu/ryucad}
product=$(basename "$(dirname "$dir")")
work=0
entries=$(grep -rhoE '^- \*\*.*\*\* \(#[0-9]+\)' "$dir" | sed -E 's/.*\(#([0-9]+)\)$/\1/' | sort -u)
open=$(gh issue list -R "$repo" --label agent-pitfall --state open --limit 500 --json number,title \
    -q ".[] | select(.title | startswith(\"$product\")) | .number")
closed=$(gh issue list -R "$repo" --label agent-pitfall --state closed --limit 500 --json number -q '.[].number')
for n in $entries; do
    if printf '%s\n' "$closed" | grep -qx "$n"; then
        echo "closed: #$n still has a pitfall entry; remove it"
        work=1
    elif ! printf '%s\n' "$open" | grep -qx "$n"; then
        echo "unlabelled: #$n has an entry but no open agent-pitfall label; label it, or remove the entry"
        work=1
    fi
done
for n in $open; do
    if ! printf '%s\n' "$entries" | grep -qx "$n"; then
        echo "missing: open agent-pitfall #$n has no entry"
        work=1
    fi
done
[ "$work" -eq 0 ] && echo "pitfalls match the issues"
exit "$work"
