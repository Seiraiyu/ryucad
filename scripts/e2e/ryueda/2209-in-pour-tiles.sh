#!/bin/sh
# #2209: a rule scoped by `in_pour` reaches copper that crosses its pour's
# 8 mm tiles, as it does copper inside one. Run as
#   sh 2209-in-pour-tiles.sh <ryueda> [<app>]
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
data=$(cd "$(dirname "$0")/../../../crates/ryueda/tests/data/cli-fixtures/rp2040-round" && pwd)
board=vdosv2vn6l
failed=0
# A ground track in in1's ground plane: inside one tile, and across tiles.
for t in "inside 25 31" "across 20 36"; do
    # shellcheck disable=SC2086
    set -- $t
    cp -r "$data" "$1"
    (
        cd "$1/board"
        git init -q
        run --no-daemon board track add $board --net rail:gnd --layer in1 --path "$2,10.5" "$3,10.5" --width 0.2mm --id tt --allow-errors
        run --no-daemon board rules add $board wide clearance=3mm --scope '{"in_pour":true}' --priority 5 --allow-errors
        "$exe" --no-daemon board drc $board 2>&1 | tr -d '\r' > ../drc.json || true
    )
    n=$(jq '[(.result // .error.details.report).findings[] | select(.code == "drc_clearance") | select(.refs | tostring | contains("track/tt"))] | length' "$1/drc.json" | tr -d '\r')
    if [ "$n" -gt 0 ]; then
        echo "ok   the track $1 a tile: $n findings"
    else
        echo "FAIL the track $1 a tile: no finding under a 3 mm in_pour clearance"
        failed=1
    fi
done
exit "$failed"
