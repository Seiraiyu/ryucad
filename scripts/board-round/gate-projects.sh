#!/bin/sh
# Prepares the gate's two import rounds (ryueda 11.F, design 1145):
# `sh gate-projects.sh <corpus> <out> <ryueda>` writes
#   <out>/projects/gate-kicad, <out>/projects/gate-altium: empty ryueda
#       projects (`ryueda init`), each a round's project;
#   <out>/sources/gate-kicad: GB-CART256K-A's KiCad project as pinned,
#       with the Gerbers its designer committed (`gerber/`);
#   <out>/sources/gate-altium: gbpp's Altium project as pinned, with its
#       committed Gerber zip unzipped into `gerber/`.
# <corpus> is scripts/fetch-import-corpus.sh's (target/import-corpus);
# `--no-kicad` is enough. A round then runs as
#   ROUND_SOURCE=<out>/sources/gate-kicad sh session.sh <round dir> \
#       <out>/projects/gate-kicad gate-kicad-1 <ryueda> brief-gate-kicad.md
set -eu
corpus=$1 out=$2 ryueda=$3
project=$(cat "$corpus/gb-cart256k-a/PROJECT")
kicad=$(dirname "$project")
gbpp=$corpus/altium-projects/gbpp
[ -f "$project" ] || { echo "no $project: run scripts/fetch-import-corpus.sh" >&2; exit 1; }
[ -f "$gbpp/001/gbpp.PrjPcb" ] || { echo "no $gbpp/001/gbpp.PrjPcb: run scripts/fetch-import-corpus.sh" >&2; exit 1; }
for p in gate-kicad gate-altium; do
    [ ! -e "$out/projects/$p" ] || { echo "$out/projects/$p exists" >&2; exit 1; }
    mkdir -p "$out/projects/$p" "$out/sources/$p"
    (cd "$out/projects/$p" && RYUEDA_NO_DAEMON=1 "$ryueda" init >/dev/null)
done
cp -R "$kicad/." "$out/sources/gate-kicad/"
cp -R "$gbpp/001/." "$out/sources/gate-altium/"
mkdir "$out/sources/gate-altium/gerber"
cp -R "$gbpp/gbpp-001_rev0_20210808_gerber.zip.d/." "$out/sources/gate-altium/gerber/"
echo "$out"
