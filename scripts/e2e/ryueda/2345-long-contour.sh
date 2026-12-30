#!/bin/sh
# #2345: a board with a pour of a long outline loads in time that grows
# with its length, not its square. Run as
#   sh 2345-long-contour.sh <ryueda> [<app>]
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
mkdir p
cd p
git init -q
run --no-daemon init
run --no-daemon block create Main --id main
run --no-daemon design create Main --root main --id main
run --no-daemon net add main SIG --id sig
run --no-daemon board create B --design main --rect 100,50 --id b
# A comb of 40,000 sides, 1 um a tooth.
awk 'BEGIN {
    printf "{\"start\":[10000000,10000000],\"edges\":["
    for (i = 0; i < 20000; i++) printf "{\"type\":\"line\",\"to\":[%d,20000000]},{\"type\":\"line\",\"to\":[%d,19000000]},", 10000000 + i * 2000, 10001000 + i * 2000
    printf "{\"type\":\"line\",\"to\":[50000000,10000000]},{\"type\":\"line\",\"to\":[10000000,10000000]}]}"
}' > contour.json
run --no-daemon board pour add b --net sig --layer top --contour @contour.json --id p --allow-errors
rm contour.json
start=$(date +%s)
run --no-daemon board list
took=$(($(date +%s) - start))
if [ "$took" -le 5 ]; then
    echo "ok   40,000 sides load in $took s"
else
    echo "FAIL 40,000 sides take $took s to load, more than 5"
    exit 1
fi
