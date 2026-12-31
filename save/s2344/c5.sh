. ~/.cargo/env; S=/tmp/s2344; while pgrep -f "bash $S/ord.sh" >/dev/null; do sleep 5; done; export RAYON_NUM_THREADS=1 CARGO_TERM_COLOR=never CARGO_BUILD_JOBS=3
for w in "base-2344 M" "fix-2504 P"; do set -- $w; ( cp $S/zz_sph4.rs /tmp/$1/crates/ryukei/tests/zz_sph.rs; cd /tmp/$1; cargo test -p ryukei --release --test zz_sph --no-run 2>&1 | grep -A9 "^error\|Exec"; cp $(ls -t target/release/deps/zz_sph-* | grep -v '\.d$' | head -1) $S/$2_sv; rm crates/ryukei/tests/zz_sph.rs ) & done; wait; echo C5-BUILT
cd $S; mkdir -p c5; rm -f c5/*
for r in 0.05 0.005; do for k in "sphere$r lat" "sphere$r mer" "sphere$r mix" "cyl$r ac" "cyl$r 70" "cyl$r 20" "cyl$r al" "torus$r out-r" "torus$r out-t" "torus$r top-r" "torus$r top-t" "torus$r in-r" "torus$r in-t" "cone$r"; do echo "M $k"; echo "P $k"; done; done | xargs -P6 -d '\n' -I{} sh -c 'a="{}"; V=1 KIND="${a#* }" timeout 900 ./${a%% *}_sv --nocapture > "c5/$a" 2>&1'
echo C5-DONE
