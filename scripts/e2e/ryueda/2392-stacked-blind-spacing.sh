#!/bin/sh
# #2392: two blind vias at one place whose drills share no copper layer have
# no spacing error, and two that share one still do. Run as
#   sh 2392-stacked-blind-spacing.sh <ryueda> [<app>]
# in an empty directory (scripts/e2e/ryueda/version.sh says how).
set -eu
exe=$1
work=$(pwd)
export GIT_CEILING_DIRECTORIES="$work"
export RYUEDA_CONFIG_DIR="$work/config" RYUEDA_CACHE_DIR="$work/cache"
run() {
    out=$("$exe" --no-daemon "$@" 2>&1 | tr -d '\r') || true
    case "$out" in
        '{"ok":true'*) ;;
        *) echo "FAIL ryueda $*: $(printf '%s' "$out" | head -c 900)"; exit 1 ;;
    esac
}
mkdir p
cd p
run init
run block create Main --id main
run design create Main --root main --id main
run net add main SIG --id sig
run net add main OTH --id oth
run preset create mine --from jlc-4l
run preset edit mine blind_vias=true
failed=0
# The second via's first and last layers, and whether that is an error.
for v in "in2 bottom 0" "in1 in2 1"; do
    # shellcheck disable=SC2086
    set -- $v
    b=b$3
    run board create "$b" --design main --rect 30,30 --preset mine --id "$b"
    run board via add "$b" --net sig --at 10,10 --drill 0.3mm --diameter 0.6mm --from top --to in1 --id v1 --allow-errors
    run board via add "$b" --net oth --at 10,10 --drill 0.3mm --diameter 0.6mm --from "$1" --to "$2" --id v2 --allow-errors
    n=$("$exe" --no-daemon board drc "$b" 2>&1 | jq '[(.result // .error.details.report).findings[] | select(.code == "drc_hole_spacing")] | length' | tr -d '\r')
    if [ "$n" = "$3" ]; then
        echo "ok   top to in1 over $1 to $2: $n drc_hole_spacing"
    else
        echo "FAIL top to in1 over $1 to $2: $n drc_hole_spacing, wanted $3"
        failed=1
    fi
done
exit "$failed"
