#!/bin/sh
# #2340: an import still updates once the user has added a part and a net
# to a block it wrote, and both stay. Run as
#   sh 2340-own-things-in-block.sh <ryueda> [<app>]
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
block=7bnnhb757y
run --no-daemon component add $block --refdes R99 --of ryu_test_r_22 --id minepart
run --no-daemon net add $block MINE --id minenet
failed=0
# The source as it was, then with a value changed.
for value in 10k 47k; do
    sed "s/(property \"Value\" \"10k\" (at 66.04 53.34 0)/(property \"Value\" \"$value\" (at 66.04 53.34 0)/" \
        ../src/ryu_demo.kicad_sch > sch
    mv sch ../src/ryu_demo.kicad_sch
    run --no-daemon import update ryu_demo
    n=$(printf '%s' "$out" | jq '.result.changed | length' | tr -d '\r')
    case "$value/$n" in
        10k/0) echo "ok   an update with the source as it was changes nothing" ;;
        47k/0) echo "FAIL the source's new value isn't taken"; failed=1 ;;
        47k/*) echo "ok   an update takes the source's new value" ;;
        *) echo "FAIL the source as it was changed $n files"; failed=1 ;;
    esac
    for f in components/minepart.json nets/minenet.json; do
        if [ ! -f "blocks/$block/$f" ]; then echo "FAIL $f is gone"; failed=1; fi
    done
done
exit "$failed"
