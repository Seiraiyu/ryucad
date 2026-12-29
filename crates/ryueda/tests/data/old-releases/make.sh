#!/bin/sh
# Makes the releases `tests/old_releases.rs` judges: `<version>.bundle`, a
# Git repository in which the published ryueda <version> released a small
# library and a design with boards (#2266). Run it for each new version:
#
#   sh make.sh <version> <that version's ryueda binary>
#
# The binary comes from the version's GitHub release, never from a build
# of this tree: the point is what the published one wrote.
set -eu
version=$1
ryueda=$2
here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export HOME="$work/home" RYUEDA_NO_DAEMON=1 GIT_CONFIG_NOSYSTEM=1
export RYUEDA_CONFIG_DIR="$work/config" RYUEDA_CACHE_DIR="$work/cache" RYUEDA_DEPS_DIR="$work/deps"
export GIT_AUTHOR_NAME=Test GIT_AUTHOR_EMAIL=t@example.com GIT_AUTHOR_DATE=2026-01-01T00:00:00Z
export GIT_COMMITTER_NAME=Test GIT_COMMITTER_EMAIL=t@example.com GIT_COMMITTER_DATE=2026-01-01T00:00:00Z
mkdir -p "$HOME" "$work/repo/lib" "$work/repo/brd"
eda() { "$ryueda" --no-daemon "$@" >"$work/out" 2>&1 || { echo "ryueda $*:" >&2; cat "$work/out" >&2; exit 1; }; }
save() { git -C "$work/repo" add -A; git -C "$work/repo" commit -q --no-verify -m "$1"; }
kicad() {
  cp -R "$here/../kicad" kicad
  eda import kicad kicad/symbols/Ryu_Test.kicad_sym kicad/footprints/Ryu_Test.pretty
  rm -rf kicad
}
case $version in 0.1.* | 0.2.*) boards= ;; *) boards=1 ;; esac
git -C "$work/repo" init -q -b main

cd "$work/repo/lib"
eda init --library
kicad
eda pdm init
eda props set ryu_test_r number=L-1
save "a library"
eda release propose ryu_test_r
save "ryu_test_r A"

cd "$work/repo/brd"
eda init
kicad
eda rail add VIN --id vin --voltage "5 V"
eda rail add GND --id gnd
eda block create Divider --id top
for c in r1 r2 r3; do eda component add top --of ryu_test_r --id $c; done
eda net add top OUT --id out
eda connect top/r1/1 rail:VIN
eda connect top/r1/2 OUT
eda connect top/r2/1 OUT
eda connect top/r2/2 rail:GND
eda connect top/r3/1 rail:VIN
eda connect top/r3/2 rail:GND
eda design create Divider --root top --id brd
# `two` and `four` on the built-in presets, `own` on the project's.
eda preset create mine --from jlc-2l
case $version in 0.3.2* | 0.4.*) eda preset edit mine via_in_pad=true ;; esac
for b in two four own; do
  eda board create "$b" --design brd --rect 20,12 --id $b
  eda board place $b --ops '[{"ref":"R1","at":["4mm","6mm"],"rotation":"0"},{"ref":"R2","at":["10mm","6mm"],"rotation":"0"},{"ref":"R3","at":["16mm","6mm"],"rotation":"0"}]'
  eda board track add $b --ops '[{"net":"rail:vin","layer":"top","width":"0.25mm","path":["R1/1",["3mm","9mm"],["15mm","9mm"],"R3/1"],"id":"tvin"},{"net":"out","layer":"top","width":"0.25mm","path":["R1/2","R2/1"],"id":"tout"},{"net":"rail:gnd","layer":"top","width":"0.25mm","path":["R2/2",["11mm","3mm"],["17mm","3mm"],"R3/2"],"id":"tgnd"}]'
done
sed -i 's/"preset": "jlc-2l"/"preset": "jlc-4l"/' boards/four/board.json
sed -i 's/"preset": "jlc-2l"/"preset": "mine"/' boards/own/board.json
# `plain` has no board and places the library's component by its label.
eda lib add parts ../lib
eda lib pin parts/ryu_test_r --label A
eda block create Plain --id one
eda component add one --of lib/parts/libcomp/ryu_test_r --id r1
eda connect one/r1/1 rail:VIN
eda connect one/r1/2 rail:GND
eda design create Plain --root one --id plain
eda pdm init
eda props set brd number=D-1
eda props set plain number=D-2
if [ -n "$boards" ]; then
  for b in two four own; do eda props set $b number=B-$b; done
fi
save "designs"
if [ -n "$boards" ]; then
  for b in two four own; do eda release propose $b; done
  save "the boards' A"
fi
eda release propose brd
eda release propose plain
save "the designs' A"
eda release check
git -C "$work/repo" gc -q --prune=now
git -C "$work/repo" bundle create -q "$here/$version.bundle" main
