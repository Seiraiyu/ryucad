export PATH=$HOME/.cargo/bin:$PATH CARGO_BUILD_JOBS=3 CARGO_TARGET_DIR=/tmp/rv-2241-target; cd /tmp/rv-2241
cp /tmp/rv2504/rv2504b.rs /tmp/rv2504/rv2504c.rs crates/ryukei/tests/; cargo test --release -p ryukei --test rv2504b --test rv2504c --no-run > /tmp/rv2504/bx.log 2>&1; r=$?
for t in b c; do e=$(grep -oE "deps/rv2504$t-[0-9a-f]+" /tmp/rv2504/bx.log | tail -1); [ $r = 0 ] && cp /tmp/rv-2241-target/release/$e /tmp/rv2504/rv$t-fix; done; rm crates/ryukei/tests/rv2504[bc].rs; git checkout -q -- crates/ryukei/src/boolean/classify.rs
for k in many-cyl many-fru many-tor; do VOL=1 ONLY=/tmp/rv2504/diff-$k.txt FAM=many KIND=${k#*-} RAYON_NUM_THREADS=1 timeout 100 /tmp/rv2504/rvb-fix --nocapture > /tmp/rv2504/fix-$k.log 2>&1 & done; wait; echo "X04 ENDED $r"
