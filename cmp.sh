#!/bin/sh
# Old against new, alternated: the scale board panned, an agent's write drawn, layers stepped (19.B on).
S=$HOME/.coxswain/sessions/01MAYBACKH1DJB4CNP524R5MSB
while pgrep -x cargo >/dev/null || pgrep -x rustc >/dev/null; do sleep 3; done
sleep 30; date -u; uptime; nvidia-smi --query-gpu=driver_version,pstate,temperature.gpu --format=csv,noheader
export RYUEDA_BARS=1 RYUEDA_REQUIRE_GPU=1 RYUEDA_NO_DIALOG=1 RYUEDA_TEST_PREBUILT=1 RYUCAD_TEST_PREBUILT=1
one() { v=$1; shift; mkdir -p $S/frtmp/$v; ln -sfn $S/frtmp/$v /tmp/r27f/$v/target/tmp; echo "== $v"
 (cd /tmp/r27f/$v && timeout 300 ./target/release/deps/frames --ignored --nocapture --test-threads=1 "$@" 2>&1 | grep -aE 'median|panicked|test result|drawn' | grep -av '^median' | cut -c1-250)
 pkill -f "^$S/frtmp/$v|^/tmp/r27f/$v/target/release/ryueda "; sleep 1; rm -rf $S/frtmp/$v/*; }
for r in $RS; do for v in $VS; do one $v the_scale_board_pans an_agents_board_track a_layer_step; done; done
uptime; echo $TAG
