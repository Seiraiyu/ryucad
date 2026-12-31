. /tmp/s2344/env.sh; export CARGO_TARGET_DIR=/tmp/fix-2546/target RAYON_NUM_THREADS=2; cd /tmp/fix-2546; L=/tmp/s2344/dbg46.log; : > $L
cargo fmt --all --check || echo FMT-BAD
cargo clippy -p ryukei -p ryukei-testkit --all-targets -j3 -- -D warnings 2>&1 | grep -a "^error\|^warning" -A8 | head -40; echo clippy done
cargo test -p ryu-doc --test release_only -j3 2>&1 | grep "^test result\|^error"
for r in "" "--release"; do cargo test $r -p ryukei --no-fail-fast -j3 --test lost_cuts --test tolerant_booleans --test seams --test booleans --test boolean_props --test thin --test snug_fits --test mirror --test fuzz_regressions -- --test-threads 3 >> $L 2>&1; done
grep -a "Running\|^test result\|FAILED\|panicked" $L | cut -c1-200; echo DBG46-DONE; sleep 2
