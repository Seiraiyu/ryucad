#!/bin/bash
# check-speed.sh <old ryucad> <new ryucad> [rounds]: the notes' two `check` times (#2451, #2452).
# Builds the project with grid.py beside this script: a sheet-metal panel of 200 hexagonal holes,
# coloured, and an empty part. Then times `ryucad check small` and `check panel`, both versions in
# turn, each from an empty cache, no daemon, 4 threads. About a minute for 3 rounds.
set -e
H=$(dirname "$(realpath "$0")"); O=$(realpath "$1"); N=$(realpath "$2"); W=$(mktemp -d); mkdir "$W/bin"; ln -s "$O" "$W/bin/ryucad"
cd "$W"; export RYUCAD_NO_DAEMON=1 RAYON_NUM_THREADS=4
PATH=$W/bin:$PATH RYUCAD_CACHE_DIR=$W/c0 python3 "$H/grid.py" 10 20 >/dev/null; cd grid-case
"$O" part create small >/dev/null
echo '{"format": 1, "kind": "ryucad.appearance", "solids": {"body": {"colour": "#ff0000"}}}' > parts/panel/appearance.json
TIMEFORMAT='%R s, %U s of CPU'
for i in $(seq "${3:-3}"); do for p in small panel; do for v in old new; do
  [ $v = old ] && X=$O || X=$N; export RYUCAD_CACHE_DIR=$(mktemp -d -p "$W")
  t=$( { time "$X" check $p >"$W/out" || true; } 2>&1 ); echo "check $p, $v: $t, passed $(grep -c '"ok":true' "$W/out")"
done; done; done
rm -rf "$W"
