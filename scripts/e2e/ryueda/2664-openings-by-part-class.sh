#!/bin/sh
# #2664: a mask rule scoped by a part class opens what one naming the part
# does. It changed no opening and nothing said so.
# Run as
#   sh 2664-openings-by-part-class.sh <ryueda> [<app>]
# in an empty directory (scripts/e2e/ryueda/version.sh says how).
set -eu
exe=$1
work=$(pwd)
export GIT_CEILING_DIRECTORIES="$work"
export RYUEDA_CONFIG_DIR="$work/config" RYUEDA_CACHE_DIR="$work/cache"
data=$(cd "$(dirname "$0")/../../../crates/ryueda/tests/data/kicad/project" && pwd)
failed=0
say() { out=$("$exe" --no-daemon "$@" 2>&1 | tr -d '\r') || true; }
run() {
    say "$@"
    case "$out" in
        '{"ok":true'*) ;;
        *) echo "FAIL ryueda $*: $(printf '%s' "$out" | head -c 900)"; exit 1 ;;
    esac
}
mkdir src p
cp "$data"/ryu_demo.kicad_* "$data"/chan.kicad_sch "$data"/power.kicad_sch src/
cd p
run init
run import design ../src/ryu_demo.kicad_pro
rules=$(ls boards/*/rules.json)
cp "$rules" ../rules.json
# The fabrication package with a mask rule of scope $2, its mask Gerbers into ../$1.
masks() {
    jq --argjson scope "$2" '.format = 3 | .part_classes = {"c": {"part": "R12"}}
        | .scoped.grow = {"priority": 2, "scope": $scope, "set": {"mask": {"expansion_nm": 150000}}}' \
        ../rules.json > "$rules"
    run board export --out "../$1" --allow-errors
    find "../$1" -type f -name '*ask*' | sort | while read -r f; do grep -v '^%TF' "$f" | grep -v '^G04'; done > "../$1.txt"
}
masks none '{"part": "NOBODY"}'
masks part '{"part": "R12"}'
masks class '{"part_class": "c"}'
if [ ! -s ../none.txt ] || cmp -s ../none.txt ../part.txt; then
    echo "FAIL the rule naming R12 changes no opening, so this proves nothing"
    exit 1
fi
if cmp -s ../part.txt ../class.txt; then
    echo "ok   a mask rule by part class opens what one naming the part does"
else
    echo "FAIL a mask rule by part class opens other than one naming the part"
    failed=1
fi
exit "$failed"
