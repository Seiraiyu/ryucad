#!/bin/sh
# The two list tests of crates/ryueda-app/tests/frames.rs on this machine's
# card, from binaries built by run 53069899696. No build. Strict limits.
# Needs gh signed in; writes only under /tmp/wf-*. About 5 minutes.
set -eu
d=$(mktemp -d /tmp/wf-dl.XXXXXX)
gh run download 53069899696 -R Seiraiyu/ryucad -p 'frames-*' -D "$d"
for b in list-frames scratch-wf-slowed; do tar xzf "$d/frames-$b/frames.tar.gz" -C /tmp; done
sha256sum /tmp/wf-*/target/release/deps/frames-*
run() {
  b=$1; shift
  t=$(ls /tmp/wf-"$b"/target/release/deps/frames-* | head -1)
  echo "== $b $* (load $(cut -d' ' -f1-3 /proc/loadavg))"
  env RYUEDA_BARS=1 RYUEDA_TEST_PREBUILT=1 RYUEDA_REQUIRE_GPU=1 "$@" "$t" --ignored --nocapture a_thousand 2>&1 |
    grep -E "median|panicked|^test " || true
}
for i in 1 2 3; do run list-frames; done
# It must still fail: a frame slowed in the processor, then on the card.
run scratch-wf-slowed
run scratch-wf-slowed SLOW_CPU_MS=5
for n in 2000 10000 40000; do run scratch-wf-slowed SLOW_CARD_TURNS=$n; done
echo LIST-FRAMES ended
