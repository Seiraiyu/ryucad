#!/bin/sh
# Drives a built ryucad binary through a short agent session: its skills
# printed and installed, every
# primitive, a rebuild, a PCBA from ryueda imported, inspection, the live
# session (participants, camera, status, watch), settings, a mesh, a STEP
# file's mesh and the refusal of one that isn't STEP, a
# render, undo, doctor and history, and the daemon started and stopped. Given the desktop app too, it checks that
# the app loads the project and draws a frame offscreen (`--smoke`); with no
# graphics adapter that is skipped, unless RYUCAD_REQUIRE_GPU=1. With
# RYUCAD_SMOKE_RELEASE=1 (release.yml) the binary must be a release whose
# cache entries every platform's build of it shares.
#
#   scripts/smoke.sh path/to/ryucad [path/to/ryucad-app]
set -eu

exe=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
here=$(cd "$(dirname "$0")" && pwd)
# The PCBA to import (below), made absolute before the session's cd.
pcba=$(cd "${RYUCAD_SMOKE_PCBA:-$here/../crates/ryucad/tests/data/pcba/enclosure}" && pwd)
# The STEP file `mesh --step` reads, likewise.
step=$(cd "$here/../crates/ryustep/tests/data/occt" && pwd)/box_ap214.stp
app=""
[ $# -ge 2 ] && app=$(cd "$(dirname "$2")" && pwd)/$(basename "$2")
work=$(mktemp -d)
# no repository above the smoke project (#1004)
export GIT_CEILING_DIRECTORIES="$work"
trap 'rm -rf "$work"' EXIT
mkdir "$work/project"
cd "$work/project"
export RYUCAD_RUNTIME_DIR="$work/run" RYUCAD_IDLE_TIMEOUT=60 RYUCAD_CONFIG_DIR="$work/config" \
    RYUCAD_CACHE_DIR="$work/cache"

# run ARGS...: the command must print {"ok":true,...}.
run() {
    out=$("$exe" "$@") || {
        echo "FAIL ryucad $*: $out"
        exit 1
    }
    case "$out" in
        '{"ok":true'*) echo "ok   ryucad $*" ;;
        *)
            echo "FAIL ryucad $*: $out"
            exit 1
            ;;
    esac
}

# Agent skills (ryucad 49): docs prints them with no project, and skills
# install writes them marked and stamped.
guide=$("$exe" docs) || {
    echo "FAIL ryucad docs: $guide"
    exit 1
}
case "$guide" in
    *ryucad-start*) echo "ok   ryucad docs" ;;
    *)
        echo "FAIL ryucad docs lists no ryucad-start: $guide"
        exit 1
        ;;
esac
holes=$("$exe" docs holes) || {
    echo "FAIL ryucad docs holes: $holes"
    exit 1
}
case "$holes" in
    "# Holes"*) echo "ok   ryucad docs holes" ;;
    *)
        echo "FAIL ryucad docs holes isn't the holes recipes: $holes"
        exit 1
        ;;
esac
run skills install --dir "$work/skills"
[ -f "$work/skills/ryucad-start/.ryucad-skill" ] || {
    echo "FAIL skills install wrote no ryucad-start marker"
    exit 1
}
grep -q '^  ryucad-version: "' "$work/skills/ryucad-start/SKILL.md" || {
    echo "FAIL the installed ryucad-start/SKILL.md isn't stamped"
    exit 1
}
run init --unit mm
run part create smoke
run feature add smoke box --param x=10 --param y=20 --param z=30
run feature add smoke cylinder --param radius=5 --param "height=1 in" --origin 0,0,30
run feature add smoke cone --param radius=5 --param height=10 --param top_radius=2 --z 1,0,0
run feature add smoke sphere --param radius=8 --origin 50,0,0
run feature add smoke torus --param major_radius=20 --param minor_radius=3 --x 0,1,0
run rebuild
# A PCBA from ryueda (design 1037's gate): the folder ryueda's smoke test
# wrote ($RYUCAD_SMOKE_PCBA, full.yml), else the committed enclosure
# round's (crates/ryucad/tests/data/pcba/enclosure), imported as solids:
# a board part, its assembly and a part per model.
cp -R "$pcba" "$work/pcba"
doc=$(find "$work/pcba" -maxdepth 1 -name '*.pcba.json' | head -n 1)
[ -n "$doc" ] || { echo "FAIL no PCBA document in $pcba" && exit 1; }
run import "$doc" --solid
case "$out" in *'"pcba":'*) ;; *) echo "FAIL the import made no PCBA: $out" && exit 1 ;; esac
run rebuild
run part create rig --assembly
run feature add rig instance --id body --of smoke
run assembly sweep rig --steps 5 --interference --drives '[{"instances": ["body"], "rotate": {"axis": {"origin": [0, 0, 0], "direction": "z"}, "from": "0 deg", "to": "90 deg"}}]'
run inspect smoke torus-1
run check-format
run participants
run camera --view iso
run status "smoke testing"
run config set display.quality coarse
run config get display.quality
case "$out" in *'"value":"coarse"'*) ;; *) echo "FAIL the preference didn't stick" && exit 1 ;; esac
run mesh smoke --out "$work/mesh.bin"
[ -s "$work/mesh.bin" ] || { echo "FAIL no mesh written" && exit 1; }
# A STEP file meshed with no project of its own (#2229), and one that
# isn't STEP refused.
run mesh --step "$step" --out "$work/step.bin"
[ -s "$work/step.bin" ] || { echo "FAIL no mesh of the STEP file written" && exit 1; }
case "$out" in *'"bodies":1,'*) ;; *) echo "FAIL the STEP file's mesh isn't one body: $out" && exit 1 ;; esac
echo "not a STEP file" >"$work/not.step"
if out=$("$exe" mesh --step "$work/not.step" --out "$work/not.bin"); then
    echo "FAIL ryucad mesh --step of a file that isn't STEP: $out"
    exit 1
fi
case "$out" in
    *'"code":"step_unreadable"'*) echo "ok   ryucad mesh --step (refused: not a STEP file)" ;;
    *)
        echo "FAIL ryucad mesh --step of a file that isn't STEP: $out"
        exit 1
        ;;
esac
run render --size 320x240 --out "$work/render.png"
[ "$(head -c 4 "$work/render.png" | tail -c 3)" = "PNG" ] || { echo "FAIL not a PNG" && exit 1; }
run activity
run undo
run redo
run doctor
case "$out" in *'"healthy":true'*) ;; *) echo "FAIL the project isn't healthy" && exit 1 ;; esac
run history
# The disk cache: a release's entries are shared with its builds on every
# platform, a development build's are its own; and with no shared cache
# set, a push says so.
run cache stats
shared='"shared":false'
[ "${RYUCAD_SMOKE_RELEASE:-0}" = 1 ] && shared='"shared":true'
case "$out" in *"$shared"*) ;; *) echo "FAIL the cache isn't $shared" && exit 1 ;; esac
if out=$("$exe" cache push); then
    echo "FAIL ryucad cache push with no shared cache: $out"
    exit 1
fi
case "$out" in
    *'"code":"invalid_param"'*) echo "ok   ryucad cache push (refused: no shared cache)" ;;
    *)
        echo "FAIL ryucad cache push: $out"
        exit 1
        ;;
esac
run watch --topic model --timeout 1
if [ -n "$app" ]; then
    out=$("$app" --smoke "$work/project") || true
    case "$out" in
        '{"ok":true'*) echo "ok   ryucad-app --smoke: $out" ;;
        *"No graphics adapter"*)
            if [ "${RYUCAD_REQUIRE_GPU:-}" = 1 ]; then
                echo "FAIL ryucad-app --smoke: $out"
                exit 1
            fi
            echo "skip ryucad-app --smoke: no graphics adapter"
            ;;
        *)
            echo "FAIL ryucad-app --smoke: $out"
            exit 1
            ;;
    esac
fi
# A build script's session (design 603): a batch of ensures, the same
# again (nothing written), then undo.
ensure='{"jsonrpc":"2.0","id":ID,"method":"batch","params":{"ops":[{"method":"part.ensure","params":{"part":"scripted","params":{"w":"20 mm"},"features":[{"id":"base","type":"box","params":{"x":"w","y":10,"z":4}},{"id":"hole","type":"cylinder","params":{"radius":2,"height":10},"placement":{"origin":[5,5,-2]}},{"id":"cut","type":"boolean","op":"subtract","target":"base","tools":["hole"]}]}}]}}'
out=$(printf '%s\n%s\n%s\n' "$(echo "$ensure" | sed 's/ID/1/')" "$(echo "$ensure" | sed 's/ID/2/')" \
    '{"jsonrpc":"2.0","id":3,"method":"undo","params":{}}' | "$exe" session --stdio) || {
    echo "FAIL ryucad session --stdio: $out"
    exit 1
}
first=$(printf '%s\n' "$out" | sed -n 1p)
second=$(printf '%s\n' "$out" | sed -n 2p)
third=$(printf '%s\n' "$out" | sed -n 3p)
case "$first" in *'"status":"created"'*) ;; *) echo "FAIL stdio ensure: $first" && exit 1 ;; esac
case "$second" in *'"written":0'*) ;; *) echo "FAIL stdio ensure again: $second" && exit 1 ;; esac
case "$third" in *'"result"'*) ;; *) echo "FAIL stdio undo: $third" && exit 1 ;; esac
echo "ok   ryucad session --stdio: a batch of ensures, again unchanged, undo"

run daemon status
case "$out" in *'"running":true'*) ;; *) echo "FAIL no daemon is running" && exit 1 ;; esac
run daemon stop
run --no-daemon rebuild smoke
echo "smoke test passed"
