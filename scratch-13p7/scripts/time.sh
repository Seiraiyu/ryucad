#!/bin/sh
# time.sh <ryucad> <project>: a cold rebuild, no daemon, a new empty cache
C=$(mktemp -d); cd "$2" && RYUCAD_CACHE_DIR=$C bash -c "TIMEFORMAT='%R s, %U+%S CPU'; time '$1' --no-daemon rebuild >/dev/null"; rm -rf "$C"
