. ~/.cargo/env; S=/tmp/s2344; export RAYON_NUM_THREADS=1 CARGO_TERM_COLOR=never CARGO_BUILD_JOBS=3
for w in "fix-2504 P"; do set -- $w; ( cp $S/zz_sph5.rs /tmp/$1/crates/ryukei/tests/zz_sph.rs; cd /tmp/$1; cargo test -p ryukei --release --test zz_sph --no-run 2>&1 | grep -A9 "^error\|Exec"; cp $(ls -t target/release/deps/zz_sph-* | grep -v '\.d$' | head -1) $S/$2_s7; rm crates/ryukei/tests/zz_sph.rs ) & done; wait; echo C7-BUILT
cd $S; mkdir -p c7p; rm -f c7p/*
ks() { for r in 0.05 0.005; do for k in "sphere$r lat" "sphere$r mer" "sphere$r mix" "cyl$r ac" "cyl$r 70" "cyl$r 20" "cyl$r al" "torus$r out-r" "torus$r out-t" "torus$r top-r" "torus$r top-t" "torus$r in-r" "torus$r in-t" "cone$r"; do echo "$1 $k"; done; done; }
ks P | xargs -P6 -d '\n' -I{} sh -c 'a="{}"; KIND="${a#* }" timeout 900 ./P_s7 --nocapture > "c7p/$a" 2>&1'
cd /tmp/s2344; sed "s#c4p/P#c7p/P#" h6.py > h7.py; python3 h7.py
echo C7-DONE
