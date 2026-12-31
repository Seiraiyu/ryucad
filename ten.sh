#!/bin/sh
# Ten writes a run, 3 rounds, the versions' order rotated each round.
S=$HOME/.coxswain/sessions/01MAYBACKH1DJB4CNP524R5MSB
sleep 20; date -u; uptime; nvidia-smi --query-gpu=name,driver_version,pstate,temperature.gpu --format=csv,noheader
export RYUEDA_BARS=1 RYUEDA_REQUIRE_GPU=1 RYUEDA_NO_DIALOG=1 RYUEDA_TEST_PREBUILT=1 RYUCAD_TEST_PREBUILT=1
i=0; for o in ${ORDER:-tenmain,tenpr,tenship tenpr,tenship,tenmain tenship,tenmain,tenpr}; do i=$((i+1)); for v in $(echo $o|tr , ' '); do
 echo "== round $i $v load $(cut -d' ' -f1 /proc/loadavg)"
 (cd /tmp/r27f/$v && timeout 400 ./target/release/deps/frames --ignored --nocapture --test-threads=1 ten_agents_writes_drawn 2>&1 | grep -aE 'TEN|panicked|test result|adapter' | cut -c1-200)
 pkill -f "^/tmp/r27f/$v/target/release/ryueda "; sleep 2; rm -rf $S/frtmp/$v/*
done; done; date -u; uptime; echo ${TAG:-TENTIME}-DONE
