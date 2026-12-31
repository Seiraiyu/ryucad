. /tmp/s2344/env.sh; export CARGO_TARGET_DIR=/tmp/base-2344/target; cd /tmp/pick-2504; F=crates/ryukei/tests/zz_holes.rs; cp /tmp/s2344/zz_holes.rs $F
b() { touch crates/ryukei/src/lib.rs $F; cargo test -j6 -p ryukei --release --test zz_holes --no-run 2>&1 | grep "^error" -A7; cp $(ls -t $CARGO_TARGET_DIR/release/deps/zz_holes-* | grep -v '\.d$' | head -1) /tmp/s2344/$1_holes; }
b P
sed -i 's/^    if let Some(f) = beside_loose_ends(ops, table, pieces, classes, keeps, m) {/    if std::hint::black_box(false) \&\& let Some(f) = beside_loose_ends(ops, table, pieces, classes, keeps, m) {/' crates/ryukei/src/boolean/classify.rs; git diff --stat; b P1
git checkout -q 98f7895cc -- crates/ryukei/src; b Q
git checkout -q HEAD -- crates/ryukei/src; rm $F; git status --short; touch /tmp/base-2344/crates/ryukei/src/lib.rs
for k in 1 2 3 4 5; do for v in Q P P1; do echo "$v $(/tmp/s2344/${v}_holes --nocapture | grep HOLES)"; done; done; echo VAR-DONE
