#!/bin/bash
# known-issues.sh <ryucad> <outdir>: round, cone, 522, 285 and b2583 side by side
export X=$(realpath "$1"); mkdir -p "$2"; O=$(realpath "$2"); S=$(realpath "$(dirname "$0")/../scratch-13p7/scripts"); T=$(realpath "$(dirname "$0")/../tmp")
go() { n=$1; shift; s=$(date +%s); d=$(mktemp -d -p "$T"); (cd "$d" && RYUCAD_CACHE_DIR=$d/c RYUCAD_NO_DAEMON=1 timeout 250 "$@") >"$O/$n" 2>&1; echo "$n exit $? in $(($(date +%s)-s)) s"; }
go round python3 "$S/round.py" "$X" & go cone python3 "$S/cone.py" "$X" & go 285 sh "$S/run285.sh" & go b2583 bash "$S/b2583.sh" "$X" &
go 522 sh -c "\"$X\" init --no-agents-md; . \"$S/run522.sh\"" & wait
