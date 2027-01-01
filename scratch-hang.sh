#!/bin/bash
# Both sides in turn on one machine, one daemon at a time: each test opens twice.
D=/tmp/w; export RYUCAD_TEST_PREBUILT=1 RYUCAD_SCALE_PARTS=10000 RAYON_NUM_THREADS=4
grep -m1 "model name" /proc/cpuinfo
quiet() { pkill -f 'release/ryucad' ; for i in $(seq 30); do pgrep -f 'release/ryucad' >/dev/null || return; sleep 1; done; echo "a daemon stayed"; }
run() { quiet; RYUCAD_SCALE_KEEP=$D/keep-$1 timeout 900 $D/$1/release/deps/first_frame the_first --ignored --nocapture 2>/dev/null | grep "report in" | sed "s/^/$1 $2: /"; }
for s in main branch; do run $s cold; done
for k in 1 2 3 4 5 6; do if [ $((k%2)) = 1 ]; then run main $k; run branch $k; else run branch $k; run main $k; fi; done
