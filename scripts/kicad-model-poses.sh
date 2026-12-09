#!/bin/sh
# KiCad's own placement of the test models (ryueda 9.B, design 1037,
# question 1644): has the pinned kicad-cli export
# crates/ryu-mcad/tests/data/kicad/poses.kicad_pcb (written for the
# test: eight footprints placing box_1x2x3.step with offsets, rotations
# and a bottom side) as STEP, then records each placed model's bounds in
# crates/ryu-mcad/tests/data/kicad/poses.txt, which ryu-mcad's `kicad`
# test compares Model::pose with. Run once; its output is committed, so
# the test needs no KiCad.
#
#   devcontainer exec --workspace-folder . sh scripts/kicad-model-poses.sh
#   KICAD_IMAGE=ryucad-dev:latest sh scripts/kicad-model-poses.sh
#
# The second runs only kicad-cli, in a throwaway container of the
# devcontainer's image with the repository mounted, and the reader (a
# ryucad test) on the host: what was done on cox-worker-4, 2026-12-03.
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
want="9.0.8"
out=$root/target/kicad-poses
mkdir -p "$out/home"
if [ -n "${KICAD_IMAGE:-}" ]; then
    kicad() {
        docker run --rm --user "$(id -u):$(id -g)" -e HOME=/w/target/kicad-poses/home \
            -v "$root:/w" -w /w "$KICAD_IMAGE" kicad-cli "$@"
    }
    at=/w
else
    kicad() { HOME=$out/home kicad-cli "$@"; }
    at=$root
fi
have=$(kicad version)
case "$have" in
    "$want"*) ;;
    *) echo "kicad-cli $have, not $want: the devcontainer has $want" >&2; exit 1 ;;
esac
kicad pcb export step --force --user-origin 0x0mm \
    --define-var RYU_MODELS="$at/crates/ryueda/tests/data/models" \
    -o "$at/target/kicad-poses/poses.step" "$at/crates/ryu-mcad/tests/data/kicad/poses.kicad_pcb" \
    >"$out/kicad.log" 2>&1 || { cat "$out/kicad.log" >&2; exit 1; }
RYU_KICAD_POSES_STEP="$out/poses.step" CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-4} \
    cargo test -p ryucad --lib pcba::kicad_poses -- --nocapture
echo "recorded crates/ryu-mcad/tests/data/kicad/poses.txt"
