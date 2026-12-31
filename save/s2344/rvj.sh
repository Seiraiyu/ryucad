. /tmp/s2344/env.sh; export CARGO_TARGET_DIR=/tmp/base-2344/target
for x in "base-2344 B" "fix-2504 N"; do set -- $x; F=/tmp/$1/crates/ryukei/tests/zz_rv2504.rs; cp /tmp/s2344/zz_rv2504.rs $F; cd /tmp/$1; touch crates/ryukei/src/lib.rs
cargo test -p ryukei --release --test zz_rv2504 --no-run -j5 2>&1 | grep '^error' -A9; cp $(ls -t $CARGO_TARGET_DIR/release/deps/zz_rv2504-* | grep -v '\.d$' | head -1) /tmp/s2344/$2_rvj; rm $F
for k in tor cyl; do FAM=near KIND=$k ONLY=/tmp/s2344/rv$k OF=1 N=100000 SECS=600 VOL=1 /tmp/s2344/$2_rvj --nocapture | grep -a "^PT\|^RV" | sed "s/^/$2 /"; done; done > /tmp/s2344/rvj.out 2>&1
echo RVJ-DONE; sleep 3
