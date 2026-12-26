#!/bin/sh
# #1563: `review brief --design D --board B` refuses a board of another
# design, and `--board` alone briefs the board's design. Run as
#   sh 1563-brief-board-design.sh <ryueda> [<app>]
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
run design create One --root main --id one
run design create Two --root main --id two
run board create B --design one --rect 9,9 --id b
fail=0
out=$("$exe" review brief --design two --board b | tr -d '\r') || true
case "$out" in
    *'"code":"invalid_param"'*'"wanted":"one"'*) echo "ok   a board of another design is refused" ;;
    *)
        echo "FAIL review brief --design two --board b: $out"
        fail=1
        ;;
esac
out=$("$exe" review brief --board b | tr -d '\r') || true
case "$out" in
    '{"ok":true'*'"design":"one"'*) echo "ok   --board alone briefs the board's design" ;;
    *)
        echo "FAIL review brief --board b: $(printf '%s' "$out" | head -c 600)"
        fail=1
        ;;
esac
exit $fail
