#!/bin/bash
# try.sh EXE [script-prefix…]: each new repro script in its own empty folder
R=$1; shift; S=~/rv2266-mine/repros/scripts/e2e/ryueda
for p in "${@:-2334 2340 2209 2323 2345 2264}"; do for q in $p; do ( W=$(mktemp -d); cd $W; s=$(date +%s); timeout 280 sh $S/$q-*.sh $R >o 2>&1; r=$?; { echo "== $q exit $r, $(($(date +%s)-s)) s"; cut -c1-500 o; }; cd /; rm -rf $W ) & done; done; wait
