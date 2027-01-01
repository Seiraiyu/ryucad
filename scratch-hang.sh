#!/bin/bash
# one <side> <name>: first_frame over the kept project; stacks if it hangs.
side=$1; parts=$2; D=/tmp/w; mkdir -p $D/keep-$side /tmp/o
export RYUCAD_TEST_PREBUILT=1 RYUCAD_SCALE_PARTS=$parts RYUCAD_SCALE_KEEP=$D/keep-$side RYUCAD_TEST_TIMING=1
one() {
  echo "=== $side $parts $1 $(date -u +%T); daemons before: $(pgrep -fc 'release/ryucad' )"; pgrep -fa 'release/ryucad'
  $D/$side/release/deps/first_frame --ignored --nocapture --test-threads=1 > /tmp/o/$1 2>&1 &
  p=$!; for i in $(seq $2); do sleep 1; kill -0 $p 2>/dev/null || break; done
  if kill -0 $p 2>/dev/null; then
    echo "HANG $side $parts $1"; cat /tmp/o/$1 | cut -c1-300; pgrep -fa 'release/ryucad'; sudo ss -xp | grep ryucad | head -40
    for q in $p $(pgrep -f 'release/ryucad'); do echo "--- stacks of $q $(tr '\0' ' ' </proc/$q/cmdline)"; sudo gdb -p $q -batch -ex "thread apply all bt 25" 2>/dev/null | grep -E "^Thread|^#" | cut -c1-200 | head -400; done
    find $D/keep-$side /home/runner/work -name '*.log' -newer /tmp/o/$1 2>/dev/null | head; kill $p
  else echo "ok $side $parts $1 after $i s"; grep -E "in [0-9.]+ s|kept" /tmp/o/$1 | cut -c1-200; fi
}
one cold 400
one straight-after 150
one straight-after-2 150
sleep 130
one alone 150
one straight-after-3 150
