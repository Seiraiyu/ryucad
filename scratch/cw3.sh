#!/bin/sh
# What a slow draw each way of timing sees, and the Library's frame times
# before and after #2778, on this machine's card. No build: $1 is the run
# that built them. Needs gh signed in; writes only under /tmp/wf-*.
set -eu
d=$(mktemp -d /tmp/wf-dl.XXXXXX)
gh run download "$1" -R Seiraiyu/ryucad -p 'frames-*' -D "$d"
for b in scratch-wf-slowed scratch-wf-libtime-before scratch-wf-libtime-after; do
  tar xzf "$d/frames-$b/frames.tar.gz" -C /tmp
done
export RYUEDA_TEST_PREBUILT=1 RYUEDA_REQUIRE_GPU=1
bin() { ls /tmp/wf-"$1"/target/release/deps/frames-* | head -1; }
echo "== the card, a faint draw"
"$(bin scratch-wf-slowed)" --ignored --nocapture card_seen 2>&1 | grep -E "turns|driver|panicked" || true
echo "== the card, a draw that shows"
SLOW_CARD_SHOWN=1 "$(bin scratch-wf-slowed)" --ignored --nocapture card_seen 2>&1 | grep -E "turns|driver|panicked" || true
for n in 0 10000 40000; do
  echo "== the lists, a draw that shows, $n turns"
  SLOW_CARD_SHOWN=1 SLOW_CARD_TURNS=$n "$(bin scratch-wf-slowed)" --ignored --nocapture a_thousand 2>&1 | grep -E "median" || true
done
for i in 1 2 3; do for b in before after; do
  echo "== the Library, $b, run $i"
  "$(bin scratch-wf-libtime-$b)" --ignored --nocapture a_large_library 2>&1 | grep -E "median|panicked" || true
done; done
echo CW3 ended
