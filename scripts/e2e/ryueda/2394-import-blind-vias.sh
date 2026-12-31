#!/bin/sh
# #2394: a board imported from IPC-2581 with blind vias gets a preset that
# offers them and a note to check the fabricator does. Run as
#   sh 2394-import-blind-vias.sh <ryueda> [<app>]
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
data=$(cd "$(dirname "$0")/../../../crates/ryueda/tests/data/ipc2581" && pwd)
# allegro-small with two inner layers, and at (0.3, 0.3) in, which is
# 7.62 mm, SIG's via from top to in1 (8 mil) over GND's from in2 to bottom
# (12 mil).
layer() { printf '<Layer name="%s" layerFunction="%s" side="INTERNAL" polarity="POSITIVE"/>' "$1" "$2"; }
drills() { printf '<Layer name="D_%s" layerFunction="DRILL" side="ALL" polarity="POSITIVE"><Span fromLayer="%s" toLayer="%s"/></Layer>' "$1" "$1" "$2"; }
stack() { printf '<StackupLayer layerOrGroupRef="%s" thickness="%s" tolPlus="0.0" tolMinus="0.0" sequence="%s"><SpecRef id="SPEC_%s"/></StackupLayer>' "$1" "$2" "$3" "$4"; }
pad() { printf '<LayerFeature layerRef="%s"><Set net="%s" padUsage="VIA"><Pad padstackDefRef="VIA"><Location x="0.3" y="0.3"/><StandardPrimitiveRef id="CIRCLE_V"/></Pad></Set></LayerFeature>' "$1" "$2"; }
hole() { printf '<LayerFeature layerRef="D_%s"><Set net="%s"><Hole name="S" diameter="%s" platingStatus="VIA" plusTol="0" minusTol="0" x="0.3" y="0.3"/></Set></LayerFeature>' "$1" "$2" "$3"; }
layers="$(layer IS1 SIGNAL)$(layer D4 DIELCORE)$(layer IS2 SIGNAL)$(layer D6 DIELCORE)"
stacks="$(stack IS1 0.0014 3 CU)$(stack D4 0.02 4 FR4)$(stack IS2 0.0014 5 CU)$(stack D6 0.02 6 FR4)"
vias="$(pad TOP SIG)$(pad IS1 SIG)$(pad IS2 GND)$(pad BOTTOM GND)$(hole TOP SIG 0.008)$(hole IS2 GND 0.012)"
sed -e "s|<Layer name=\"BOTTOM\"|$layers&|" \
    -e "s|<Layer name=\"SS_TOP\"|$(drills TOP IS1)$(drills IS2 BOTTOM)&|" \
    -e "/<StackupLayer layerOrGroupRef=\"BOTTOM\"/s|sequence=\"3\"|sequence=\"7\"|" \
    -e "s|<StackupLayer layerOrGroupRef=\"BOTTOM\"|$stacks&|" \
    -e "s|<LayerFeature layerRef=\"DRILL_1-2\">|$vias&|" \
    "$data/allegro-small.xml" > stacked.xml
mkdir p
cd p
run init
run import design ../stacked.xml
failed=0
case "$out" in
    *import_blind_vias*) echo "ok   the import says the board has blind vias" ;;
    *) echo "FAIL no import_blind_vias note"; failed=1 ;;
esac
"$exe" --no-daemon board drc 2>&1 | tr -d '\r' > ../drc.json || true
n=$(jq '[(.result // .error.details.report).findings[] | select(.code == "drc_via_span")] | length' ../drc.json | tr -d '\r')
if [ "$n" = 0 ]; then echo "ok   no drc_via_span on the file's own blind vias"; else echo "FAIL $n drc_via_span on the file's own blind vias"; failed=1; fi
exit "$failed"
