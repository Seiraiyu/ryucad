. /tmp/s2344/env.sh; export CARGO_TARGET_DIR=/tmp/base-2344/target; until ! pgrep -f s2344/tolb3.sh >/dev/null; do sleep 2; done
cd /tmp/base-2344; cp /tmp/s2344/zz_export.rs /tmp/s2344/zz_census.rs crates/ryustep/tests/; touch crates/ryukei/src/lib.rs
cargo test -j6 -p ryustep --release --test zz_export --test zz_census --no-run 2>&1 | grep "^error\|Executable" -A7
for t in export census; do cp $(ls -t target/release/deps/zz_$t-* | grep -v '\.d$' | head -1) /tmp/s2344/B_$t; done; rm crates/ryustep/tests/zz_*.rs
cd /tmp/s2344; ./B_export --nocapture | grep EXP; export RAYON_NUM_THREADS=1
ls /tmp/fix-2504/crates/ryustep/tests/corpus/*.stp /tmp/fix-2504/crates/ryustep/tests/data/occt/*.stp | xargs -P4 -I{} sh -c 'FILE={} timeout 500 ./B_census --nocapture 2>&1 | grep "^CEN\|panicked" > cen-B-$(basename {})'
cat cen-B-*; echo CEN-DONE
