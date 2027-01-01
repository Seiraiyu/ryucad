#!/bin/sh
# #2746: a board with a file ryueda cannot read is never exported, also
# with --allow-errors, and its check names the file: one item was left out
# of the Gerbers without a word.
# Run as
#   sh 2746-unreadable-board-file.sh <ryueda> [<app>]
# in an empty directory (scripts/e2e/ryueda/version.sh says how).
set -eu
exe=$1
work=$(pwd)
export GIT_CEILING_DIRECTORIES="$work"
export RYUEDA_CONFIG_DIR="$work/config" RYUEDA_CACHE_DIR="$work/cache"
data=$(cd "$(dirname "$0")/../../../crates/ryueda/tests/data/kicad/project" && pwd)
failed=0
say() { out=$("$exe" --no-daemon "$@" 2>&1 | tr -d '\r') || true; }
run() {
    say "$@"
    case "$out" in
        '{"ok":true'*) ;;
        *) echo "FAIL ryueda $*: $(printf '%s' "$out" | head -c 900)"; exit 1 ;;
    esac
}
mkdir src p
cp "$data"/ryu_demo.kicad_* "$data"/chan.kicad_sch "$data"/power.kicad_sch src/
cd p
run init
run import design ../src/ryu_demo.kicad_pro
run board export --out ../whole --allow-errors
track=$(find boards -path '*/tracks/*.json' | sort | head -n 1)
cp "$track" ../track.json
# A Git conflict left in the file.
{ echo '<<<<<<< HEAD'; cat ../track.json; echo '======='; cat ../track.json; echo '>>>>>>> other'; } > "$track"
for more in "" --allow-errors; do
    # Nothing or one word: split on purpose.
    # shellcheck disable=SC2086
    say board export --out ../broken $more
    case "$out" in
        '{"ok":true'*) echo "FAIL board export $more made a package without $track"; failed=1 ;;
        *"$(basename "$track")"*) echo "ok   board export $more is refused and names the file" ;;
        *) echo "FAIL board export $more: $(printf '%s' "$out" | head -c 900)"; failed=1 ;;
    esac
done
if [ -e ../broken ]; then echo "FAIL a refused export left files"; failed=1; fi
say board drc
n=$(printf '%s' "$out" | jq --arg f "$(basename "$track")" '[(.result // .error.details.report // .error.details) | .. | objects | select(.severity? == "error") | select(tostring | contains($f))] | length' | tr -d '\r')
if [ "${n:-0}" -gt 0 ]; then
    echo "ok   board drc reports the file as an error"
else
    echo "FAIL board drc doesn't report the file: $(printf '%s' "$out" | head -c 900)"
    failed=1
fi
cp ../track.json "$track"
run board export --out ../again --allow-errors
echo "ok   the file put right, the board exports again"
exit "$failed"
