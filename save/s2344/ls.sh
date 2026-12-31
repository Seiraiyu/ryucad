. ~/.cargo/env; S=/tmp/s2344; export CARGO_TERM_COLOR=never CARGO_BUILD_JOBS=3 RAYON_NUM_THREADS=1; d=/tmp/base-2344
cp $S/zz_ls.rs $d/crates/ryukei/tests/; cd $d; cargo test -p ryukei --release --test zz_ls --no-run 2>&1 | grep -A9 "^error"; cp $(ls -t target/release/deps/zz_ls-* | grep -v '\.d$' | head -1) $S/B_ls; rm crates/ryukei/tests/zz_ls.rs
