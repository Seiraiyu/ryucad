. /tmp/s2344/env.sh; while pgrep -f '[r]owrun.sh' >/dev/null; do sleep 4; done
cp /tmp/s2344/zz_rtp.rs /tmp/base-2344/crates/ryukei/tests/; cd /tmp/base-2344; touch crates/ryukei/src/lib.rs; CARGO_TARGET_DIR=/tmp/base-2344/target cargo test -p ryukei --release --test zz_rtp --no-run -j6 2>&1 | grep -E '^error' -A6; rm crates/ryukei/tests/zz_rtp.rs
PART=0 N=40000 LIST=/tmp/s2344/l68 $(ls -t target/release/deps/zz_rtp-* | grep -v '\.d$' | head -1) --nocapture | grep -aE '^P|^J' > /tmp/s2344/p68.txt; echo P68-DONE; sleep 3
