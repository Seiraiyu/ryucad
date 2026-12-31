#!/bin/sh
# Times X-ray on main and on #2528's branch. Builds nothing and opens no
# window. sh run.sh: about 25 minutes, the 10,000-part model taking up to
# 8 GB of memory. sh run.sh short: 1,001 parts alone, a few minutes.
set -e
src=$(cd "$(dirname "$0")" && pwd)
# The programs keep their models where they were built.
[ ! -e /tmp/r61line ] || { echo "/tmp/r61line exists already: stop, and tell ryucad-61"; exit 1; }
trap 'rm -rf /tmp/r61line' EXIT
mkdir -p /tmp/r61line/tmp
chmod +x "$src"/*/release/ryucad "$src"/*/release/deps/*
export RYUCAD_TEST_PREBUILT=1 RYUCAD_REQUIRE_GPU=1
date -u; uptime; df -h /tmp | tail -1
one() { R61_NAME=$1 "$src/$1/release/deps/zz_busy" --nocapture --test-threads=1 2>&1 | grep -aE 'BUSY|panicked|test result|loaded|occurrences'; rm -rf /tmp/r61line/tmp/*; }
bar() { echo "== the window's X-ray limits, $1"; RYUCAD_BARS=1 "$src/$1/release/deps/frame_bar" --ignored --nocapture --test-threads=1 s9_x_ray 2>&1 | grep -aE '9\.|frame|adapter|panicked|test result'; rm -rf /tmp/r61line/tmp/*; }
for r in 1 2 3; do for v in main branch; do R61_SHORT=1 one $v; done; done
R61_SHORT=1 one modes
if [ "$1" != short ]; then
  for r in 1 2; do for v in main branch; do bar $v; done; done
  uptime
  for v in main branch modes; do one $v; done
fi
uptime; date -u
