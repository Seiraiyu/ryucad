. ~/.cargo/env; cd /tmp/gate-2344
CARGO_BUILD_JOBS=5 cargo test -p ryukei --release --test booleans --test lost_cuts --test sections --no-run > /tmp/s2344/look-b.log 2>&1 || { echo "LOOK FAILED build"; exit 1; }
for t in booleans lost_cuts sections; do cp $(ls -t target/release/deps/$t-* | grep -v '\.d$'|head -1) /tmp/s2344/look_$t; done
cd crates/ryukei
for t in booleans lost_cuts sections; do RAYON_NUM_THREADS=1 RUST_TEST_THREADS=5 /tmp/s2344/look_$t --nocapture > /tmp/s2344/look-$t.log 2>&1; echo "$t exit $?"; done
echo LOOK-DONE
