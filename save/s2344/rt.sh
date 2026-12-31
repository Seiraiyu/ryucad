. ~/.cargo/env; S=/tmp/s2344; export CARGO_TERM_COLOR=never CARGO_BUILD_JOBS=3 RAYON_NUM_THREADS=1
for w in "base-2344 B" "fix-2504 L"; do set -- $w; ( cp $S/zz_rt.rs /tmp/$1/crates/ryukei/tests/; cd /tmp/$1; cargo test -p ryukei --release --test zz_rt --no-run 2>&1 | grep -A9 "^error"; cp $(ls -t target/release/deps/zz_rt-* | grep -v '\.d$' | head -1) $S/$2_rt; rm crates/ryukei/tests/zz_rt.rs ) & done; wait; echo RT-BUILT
cd $S; for p in 0 1 2 3 4 5; do for v in B L; do echo $v $p; done; done | xargs -P6 -L1 sh -c 'PART=$1 N=${N:-12000} timeout 1500 ./$0_rt --nocapture 2>&1 | grep -o "T[0-9].*\|panicked.*" > rt-$0-$1'
echo RT-DONE
