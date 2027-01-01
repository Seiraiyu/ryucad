#!/bin/sh
# #2605: a KiCad project's own minimums (Board Setup, Constraints), where
# stricter than ryueda's preset, are held on the imported board: the 0.4
# line dropped five of them and said nothing. Run as
#   sh 2605-project-minimums.sh <ryueda> [<app>]
# in an empty directory (scripts/e2e/ryueda/version.sh says how).
set -eu
exe=$1
work=$(pwd)
export GIT_CEILING_DIRECTORIES="$work"
export RYUEDA_CONFIG_DIR="$work/config" RYUEDA_CACHE_DIR="$work/cache"
data=$(cd "$(dirname "$0")/../../../crates/ryueda/tests/data/kicad/project" && pwd)
# The board's errors once imported with minimum $2 at $3 mm, into $1.
errors() {
    mkdir -p "$1/src" "$1/p"
    cp "$data"/ryu_demo.kicad_pcb "$data"/*.kicad_sch "$1/src/"
    sed "s/\"$2\": [0-9.]*/\"$2\": $3/" "$data/ryu_demo.kicad_pro" > "$1/src/ryu_demo.kicad_pro"
    (
        cd "$1/p"
        for step in "init" "import design ../src/ryu_demo.kicad_pro"; do
            # Two or three plain words: split on purpose.
            # shellcheck disable=SC2086
            out=$("$exe" --no-daemon $step 2>&1 | tr -d '\r') || true
            case "$out" in
                '{"ok":true'*) ;;
                *) echo "ryueda $step: $(printf '%s' "$out" | head -c 900)" >&2; exit 1 ;;
            esac
        done
        "$exe" --no-daemon board drc > ../drc.json 2>&1 || true
    )
    jq '(.result // .error.details.report).errors' "$1/drc.json" | tr -d '\r'
}
base=$(errors base min_track_width 0.15)
failed=0
while read -r minimum mm; do
    n=$(errors "$minimum" "$minimum" "$mm")
    if [ "$n" -gt "$base" ]; then
        echo "ok   $minimum at $mm mm: $n errors, $base without it"
    else
        echo "FAIL $minimum at $mm mm is lost: $n errors, $base without it"
        failed=1
    fi
done <<'M'
min_track_width 0.5
min_via_diameter 0.9
min_through_hole_diameter 0.5
min_via_annular_width 0.25
min_hole_to_hole 3
M
exit "$failed"
