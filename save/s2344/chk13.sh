. /tmp/s2344/env.sh; export CARGO_TARGET_DIR=/tmp/base-2344/target RAYON_NUM_THREADS=2; cd /tmp/pick-2504; touch crates/ryukei/src/lib.rs
cargo test -p ryukei --release --test lost_cuts --test tolerant_booleans --test determinism --test work -j3 -- --test-threads 2 2>&1 | grep -E 'test result|FAILED|failed|panicked|^error'
cargo clippy -p ryukei --all-targets -j3 -- -D warnings 2>&1 | tail -2
cargo test -p ryu-doc --test release_only -j3 2>&1 | grep -E 'test result|FAILED|^error'
cargo fmt --all --check && echo fmt ok; git status --short; echo CHK13-DONE; sleep 2
