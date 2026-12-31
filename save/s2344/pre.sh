. /tmp/s2344/env.sh; while pgrep -f '[r]owrun2.sh|[s]v.sh' >/dev/null; do sleep 4; done
cd /tmp/fix-2504; cargo fmt --all -- --check && echo FMT-OK
CARGO_TARGET_DIR=/tmp/base-2344/target cargo clippy -p ryukei --all-targets -j6 -- -D warnings 2>&1 | tail -3
CARGO_TARGET_DIR=/tmp/base-2344/target cargo test -p ryu-doc --test release_only -j6 2>&1 | grep "test result"
CARGO_TARGET_DIR=/tmp/base-2344/target cargo test -p ryukei --test lost_cuts -j6 -- a_cut_past a_strip a_point_of a_grazing a_thin 2>&1 | grep -E "^test |test result"
CARGO_TARGET_DIR=/tmp/base-2344/target cargo test -p ryukei --test work --test determinism -j6 2>&1 | grep -E "FAILED|test result"
echo PRE-DONE; sleep 3
