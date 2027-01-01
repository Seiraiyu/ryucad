#!/bin/sh
# #2837: a board rule whose scope matches nothing is named, as one scoped
# to a net by the name it shows: it never applied and nothing said so.
# Run as
#   sh 2837-empty-rule-scope.sh <ryueda> [<app>]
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
net=$("$exe" --no-daemon board show --pads | jq -r '[.result.pads[].net | strings | select(startswith("rail:") | not)][0]' | tr -d '\r')
# The dead rules the check names with a track width rule of scope $1.
empty() {
    run board rules add r --priority 1 --scope "$1" --allow-errors track_width=0.1mm
    say board drc
    printf '%s' "$out" | grep -o rule_scope_empty | wc -l | tr -d ' '
}
n=$(empty '{"net": "GND"}')
if [ "$n" -gt 0 ]; then echo "ok   a rule scoped to the name GND is named"; else echo "FAIL a rule that matches nothing isn't named"; failed=1; fi
run board rules remove r
n=$(empty "{\"net\": \"$net\"}")
if [ "$n" = 0 ]; then echo "ok   a rule scoped to a net's ID isn't"; else echo "FAIL a rule that applies is called dead"; failed=1; fi
exit "$failed"
