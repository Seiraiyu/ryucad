. ~/.cargo/env; cd /tmp/gate-2344; export CARGO_BUILD_JOBS=3
git checkout -q --detach cox/fix-2353-outlines; git rev-parse HEAD
cargo test -p ryukei --release --test lost_cuts --test booleans -- --test-threads=2 > /tmp/s2344/mrg.log 2>&1; echo "MRG tests exit=$?"
cargo clippy -p ryukei --all-targets -- -D warnings > /tmp/s2344/mrg-c.log 2>&1; echo "MRG clippy exit=$?"
echo MRG-DONE
