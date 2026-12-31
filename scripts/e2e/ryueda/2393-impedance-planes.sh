#!/bin/sh
# #2393: a line's impedance is worked out against its planes, past any
# signal layer beside it, on inner and outer layers. Run as
#   sh 2393-impedance-planes.sh <ryueda> [<app>]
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
run board create B --design main --rect 30,30 --preset jlc-4l --id b
# Four copper layers' roles over three dielectrics' heights in nm.
stackup() {
    printf '%s %s\n' "$1" "$2" | awk '{
        n = split($1, r, ","); split($2, h, ",")
        printf "{\"layers\":["
        for (i = 1; i <= n; i++) {
            printf "{\"kind\":\"copper\",\"thickness_nm\":15240,\"role\":\"%s\"}", r[i]
            if (i < n) printf ",{\"kind\":\"dielectric\",\"er_ppm\":3970000,\"material\":\"FR-4\",\"thickness_nm\":%d},", h[i]
        }
        printf "]}"
    }' > stackup.json
    run board edit b --stackup @stackup.json --allow-errors
    rm stackup.json
}
ohms() {
    run board impedance b --calc --layer "$1" --width "$2"
    printf '%s' "$out" | jq .result.single.impedance_mohm | tr -d '\r'
}
failed=0
judge() {
    if [ "$2" -ge "$(($3 - 50))" ] && [ "$2" -le "$(($3 + 50))" ]; then
        echo "ok   $1: $2 mOhm"
    else
        echo "FAIL $1: $2 mOhm, wanted $3"
        failed=1
    fi
}
# With a plane where the line's reference is, every version agrees.
stackup plane,signal,plane,signal 76200,218440,76200
judge "an inner line between planes" "$(ohms in1 0.076962mm)" 54956
stackup signal,plane,plane,signal 218440,76200,76200
judge "an outer line over a plane" "$(ohms top 0.2mm)" 72252
# The same planes, with a signal layer between.
stackup plane,signal,signal,plane 76200,127000,76200
judge "an inner line beside a signal layer" "$(ohms in1 0.076962mm)" 54956
stackup signal,signal,plane,signal 127000,76200,76200
judge "an outer line over a signal layer" "$(ohms top 0.2mm)" 72252
exit "$failed"
