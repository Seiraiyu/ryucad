. ~/.cargo/env; cd $1; [ -n "$2" ] && { git checkout -q -f --detach $2 || exit 1; }; git rev-parse --short=9 HEAD; cp /tmp/s2344/zz_rev.rs crates/ryukei/tests/
CARGO_BUILD_JOBS=3 cargo test -p ryukei --release --test zz_rev -- --nocapture 2>&1 | grep -E '^R|^error|panicked' | cut -c1-330; rm crates/ryukei/tests/zz_rev.rs; echo REV-DONE
