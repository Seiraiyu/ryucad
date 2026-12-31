#!/bin/bash
# byhand.sh <ryucad> <outdir>: last-release/byhand.sh's checks (check.sh apart) with the same outputs, four lanes at a time
B=$(realpath "$1"); H=$(realpath "$(dirname "$0")/../scratch-13p7/last-release"); mkdir -p "$2"; O=$(realpath "$2")
k() { python3 "$H/known.py" "$B" "$1" >"$O/$2" 2>&1; echo "$2 exit $?"; }
p() { python3 "$H/$1.py" "$B" >"$O/$1" 2>&1; echo "$1 exit $?"; }
(p offaxis) & (p steep; p seed1819; k 2351 k2351; k 2352 k2352) & (k refused refused; k needle needle; k near near) & (k moved moved) & wait
k 2353 k2353; grep -v ^slowest "$O/offaxis" >"$O/offaxis.n"
for f in k2351 k2352 k2353 moved near needle refused offaxis.n seed1819 steep; do cmp -s "$O/$f" "$H/../results/byhand-0136/$f" && echo "same   $f" || echo "DIFFERS $f"; done
