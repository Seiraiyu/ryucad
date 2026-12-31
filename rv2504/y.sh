export PATH=$HOME/.cargo/bin:$PATH CARGO_BUILD_JOBS=3 CARGO_TARGET_DIR=/tmp/rv-2241-target; cd /tmp/rv-2241
cp /tmp/rv2504/rv2504b.rs crates/ryukei/tests/; cargo test --release -p ryukei --test rv2504b --no-run > /tmp/rv2504/by.log 2>&1; r=$?; e=$(grep -oE "deps/rv2504b-[0-9a-f]+" /tmp/rv2504/by.log | tail -1); [ $r = 0 ] && cp /tmp/rv-2241-target/release/$e /tmp/rv2504/rvb-dbg; rm crates/ryukei/tests/rv2504b.rs; git checkout -q -- crates/ryukei/src/boolean/classify.rs
RVD=1 ONLY=/tmp/rv2504/t75.txt FAM=many KIND=tor RAYON_NUM_THREADS=1 timeout 60 /tmp/rv2504/rvb-dbg --nocapture > /tmp/rv2504/dbg75.log 2>&1
echo "Y04 ENDED $r"
