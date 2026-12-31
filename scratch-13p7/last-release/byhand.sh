#!/bin/sh
# byhand.sh <ryucad> <outdir>: every by-hand check of v0.13.6, two at a time, then compared
# with the build of db0e06b3c the notes were written from (base/). Prints what differs.
B=$(realpath "$1"); O=$2; H=$(dirname "$(realpath "$0")"); mkdir -p "$O"; O=$(realpath "$O")
"$B" --version | cut -c1-160
(cd "$H" && ./check.sh "$B" >"$O/check" 2>&1; echo "check.sh exit $?") &
(python3 "$H/offaxis.py" "$B" >"$O/offaxis" 2>&1; echo "offaxis exit $?"; python3 "$H/steep.py" "$B" >"$O/steep" 2>&1; echo "steep exit $?"; python3 "$H/seed1819.py" "$B" >"$O/seed1819" 2>&1; echo "seed1819 exit $?") &
wait
(python3 "$H/known.py" "$B" 2351 >"$O/k2351" 2>&1; python3 "$H/known.py" "$B" 2352 >"$O/k2352" 2>&1; python3 "$H/known.py" "$B" refused >"$O/refused" 2>&1; python3 "$H/known.py" "$B" needle >"$O/needle" 2>&1; echo "known small done") &
(python3 "$H/known.py" "$B" moved >"$O/moved" 2>&1; python3 "$H/known.py" "$B" near >"$O/near" 2>&1; echo "known moved, near done") &
wait
python3 "$H/known.py" "$B" 2353 >"$O/k2353" 2>&1; echo "known 2353 done"
grep -h BAD "$O/check"; grep -v '^{' "$O/check" | sed 's/: [0-9]* s$//' >"$O/check.n"; grep -v ^slowest "$O/offaxis" >"$O/offaxis.n"
