#!/bin/bash
# The branch and main in turn, the file cache emptied before each, in little memory.
side=$1; export RYUCAD_TEST_PREBUILT=1 RAYON_NUM_THREADS=4 RYUCAD_SCALE_KEEP=/tmp/k2 SAY=1
T=/tmp/out/release/deps/first_frame
AGAIN=0 $T again --ignored --nocapture | tail -3
for i in $(seq 12); do
  sync; echo 3 | sudo tee /proc/sys/vm/drop_caches >/dev/null
  AGAIN=1 MOST=300 sudo -E systemd-run --scope -q -p MemoryMax=7500M -p MemoryHigh=6500M --uid=$(id -u) -- $T again --ignored --nocapture > /tmp/o.$i 2>&1
  echo "$side $i: $(grep -E '^0: ' /tmp/o.$i) $(grep -c ERR /tmp/o.$i) errors"; grep -E "ERR|LOST" /tmp/o.$i | cut -c1-300 | sort | uniq -c | head -5
  if grep -q "^-- at" /tmp/o.$i; then cut -c1-1500 /tmp/o.$i | tail -60; fi
  pkill -f release/ryucad; sleep 2
done
[ -s /tmp/o.1 ] && { echo "a whole one:"; cut -c1-260 /tmp/o.1 | head -80; }
