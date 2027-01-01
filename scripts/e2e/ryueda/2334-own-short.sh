#!/bin/sh
# #2334: a short the user draws on an imported board stays theirs: an
# update never records it as the source's, and `import check` names it.
# Run as
#   sh 2334-own-short.sh <ryueda> [<app>]
# in an empty directory (scripts/e2e/ryueda/version.sh says how).
set -eu
exe=$1
work=$(pwd)
export GIT_CEILING_DIRECTORIES="$work" RYUEDA_RUNTIME_DIR="$work/run"
export RYUEDA_CONFIG_DIR="$work/config" RYUEDA_CACHE_DIR="$work/cache" RYUEDA_IDLE_TIMEOUT=60
trap '"$exe" daemon stop --all >/dev/null 2>&1 || true' EXIT
run() {
    out=$("$exe" "$@" 2>&1 | tr -d '\r') || true
    case "$out" in
        '{"ok":true'*) ;;
        *) echo "FAIL ryueda $*: $(printf '%s' "$out" | head -c 900)"; exit 1 ;;
    esac
}
data=$(cd "$(dirname "$0")/../../../crates/ryueda/tests/data/kicad/project" && pwd)
mkdir src p
cp "$data"/ryu_demo.kicad_* "$data"/chan.kicad_sch "$data"/power.kicad_sch src/
cd p
run --no-daemon init
run --no-daemon import design ../src/ryu_demo.kicad_pro
# R12's two pads, on two nets, joined by a track of the user's.
run --no-daemon board show --pads
pad() { printf '%s' "$out" | jq -c ".result.pads[] | select(.reference | endswith(\":R12/$1\")) | $2" | tr -d '\r'; }
ops="[{\"id\":\"mine1\",\"net\":$(pad 1 .net),\"layer\":\"top\",\"width\":\"0.2mm\",\"path\":[$(pad 1 .at),$(pad 2 .at)]}]"
run --no-daemon board track add --allow-errors --ops "$ops"
case "$out" in
    *net_short*) ;;
    *) echo "FAIL the track shorts nothing: $out"; exit 1 ;;
esac
# Something unrelated in the source: one track's width.
pcb=../src/ryu_demo.kicad_pcb
sed 's/(segment (start 130.51 110) (end 132.49 110) (width 0.25)/(segment (start 130.51 110) (end 132.49 110) (width 0.3)/' "$pcb" > edited
if cmp -s edited "$pcb"; then echo "FAIL the source didn't change"; exit 1; fi
mv edited "$pcb"
run --no-daemon import update ryu_demo
failed=0
if grep -q -e net_short -e mine1 imports/ryu_demo.json; then
    echo "FAIL the update recorded the user's findings as the source's"
    failed=1
else
    echo "ok   the update doesn't record the user's short as the source's"
fi
out=$("$exe" --no-daemon import check ryu_demo 2>&1 | tr -d '\r') || true
case "$out" in
    *'"code":"check_failed"'*net_short* | *net_short*'"code":"check_failed"'*) echo "ok   import check names the short" ;;
    *) echo "FAIL import check: $(printf '%s' "$out" | head -c 900)"; failed=1 ;;
esac
exit "$failed"
