export PATH=$HOME/.cargo/bin:$PATH CARGO_BUILD_JOBS=2 RAYON_NUM_THREADS=1 SECS=55
b(){ cp /tmp/rv2504/rv2504c.rs $2/crates/ryukei/tests/rv2504c.rs; (cd $2; CARGO_TARGET_DIR=$3 cargo test --release -p ryukei --test rv2504c --no-run > /tmp/rv2504/bc-$1.log 2>&1); r=$?; rm $2/crates/ryukei/tests/rv2504c.rs; e=$(grep -oE 'deps/rv2504c-[0-9a-f]+' /tmp/rv2504/bc-$1.log | tail -1); [ $r = 0 ] && cp $3/release/$e /tmp/rv2504/rvc-$1; echo "B4c $1 $r"; }
while pgrep -f 'rv2504/rv-new --exact|rv2504/rvb-|test rv2504b' >/dev/null; do sleep 2; done
b new /tmp/rv-merge /tmp/rv-2267p-target & b main /tmp/rv-heal13 /tmp/rv2344-target & wait
for w in main new; do nice -n 5 timeout 600 /tmp/rv2504/rvc-$w --nocapture > /tmp/rv2504/c-$w.log 2>&1 & done; wait; echo "B4c ENDED"
