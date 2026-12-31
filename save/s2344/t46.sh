. /tmp/s2344/env.sh; export CARGO_TARGET_DIR=/tmp/fix-2546/target RAYON_NUM_THREADS=2; cd /tmp/fix-2546
cargo test --release -p ryukei --no-fail-fast -j2 --test tolerant_booleans --test seams --test booleans --test boolean_props --test thin --test snug_fits --test mirror --test fuzz_regressions -- --test-threads 2 > /tmp/s2344/t46.log 2>&1
grep -E '^error|^test result|^test .*FAILED|panicked' -A2 /tmp/s2344/t46.log | cut -c1-300 | head -80; echo T46-DONE; sleep 2
