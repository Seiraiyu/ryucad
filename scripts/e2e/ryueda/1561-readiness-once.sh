#!/bin/sh
# #1561: release readiness lists a board that doesn't check once, not
# again through PI's and each SI channel's check. Run as
#   sh 1561-readiness-once.sh <ryueda> [<app>]
# in an empty directory (scripts/e2e/ryueda/version.sh says how).
set -eu
exe=$1
work=$(pwd)
export GIT_CEILING_DIRECTORIES="$work" RYUEDA_RUNTIME_DIR="$work/run"
export RYUEDA_CONFIG_DIR="$work/config" RYUEDA_CACHE_DIR="$work/cache" RYUEDA_IDLE_TIMEOUT=30
trap '"$exe" daemon stop --all >/dev/null 2>&1 || true' EXIT
mkdir p
cd p
git init -q
run() {
    out=$("$exe" "$@" | tr -d '\r') || {
        echo "FAIL ryueda $*: $out"
        exit 1
    }
}
run init
run block create Main --id main
run design create Main --root main --id main
run board create B --design main --rect 9,9 --id b
run pdm init
printf '{' > boards/b/board.json
out=$("$exe" release propose b --dry-run | tr -d '\r') || true
n=$(printf '%s' "$out" | grep -o '"code":"invalid_json"' | wc -l | tr -d ' ')
if [ "$n" = 1 ]; then
    echo "ok   a board that doesn't check is one readiness error"
else
    echo "FAIL the board's error is listed $n times: $out"
    exit 1
fi
