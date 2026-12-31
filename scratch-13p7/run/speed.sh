#!/bin/bash
# speed.sh <old ryucad> <new ryucad>: cold rebuilds of both projects, three runs each, alternating, one at a time
S=$(realpath "$(dirname "$0")/../scratch-13p7"); O=$(realpath "$1"); N=$(realpath "$2"); uptime
for i in 1 2 3; do for p in grid-case panel-case; do for v in old new; do
 [ $v = old ] && X=$O || X=$N; echo "$p $v: $(sh "$S/scripts/time.sh" "$X" "$S/projects/$p" 2>&1 | tail -1)"; done; done; done; uptime
