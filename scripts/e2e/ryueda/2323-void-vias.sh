#!/bin/sh
# #2323: after an edit, a daemon names the vias that made a void under a
# controlled track as a check from scratch does. Run as
#   sh 2323-void-vias.sh <ryueda> [<app>]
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
run init
run block create Main --id main
run design create Main --root main --id main
run rail add GND --impedance "50 Ohm" --id gnd
run net add main SIG --id sig
run net add main OTH --id oth
run board create B --design main --rect 50,50 --preset jlc-4l --id b
run board track add b --net rail:gnd --layer top --path 5,30 15,30 --width 0.3mm --id t --allow-errors
run board via add b --net sig --at 10,33 --drill 0.3mm --diameter 0.6mm --id v --allow-errors
# in1 holds only a pour far from the track.
run board pour add b --net oth --layer in1 --rect 43,43,46,46 --id far --islands keep --allow-errors
by() { jq -c '[(.result // .error.details.report).findings[] | select(.code == "drc_reference_void") | .details.by]' | tr -d '\r'; }
failed=0
judge() {
    warm=$("$exe" board drc b 2>&1 | by)
    fresh=$("$exe" --no-daemon board drc b 2>&1 | by)
    if [ "$warm" = "$fresh" ] && [ "$fresh" = "$2" ]; then
        echo "ok   $1: $fresh"
    else
        echo "FAIL $1: the daemon says $warm, a fresh check $fresh, wanted $2"
        failed=1
    fi
}
judge "a via too far for the pour's clearance" '[[]]'
run board pour edit b far --clearance 5mm --allow-errors
judge "a wider clearance" '[["b:via/v"]]'
run board pour edit b far --net sig --allow-errors
judge "the via's own net" '[[]]'
run board pour edit b far --net oth --allow-errors
judge "another net again" '[["b:via/v"]]'
run board via delete b v --allow-errors
judge "the via gone" '[[]]'
run board via add b --net sig --at 10,33 --drill 0.3mm --diameter 0.6mm --id v --allow-errors
judge "the via back" '[["b:via/v"]]'
exit "$failed"
