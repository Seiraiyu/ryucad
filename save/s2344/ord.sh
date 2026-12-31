. ~/.cargo/env; S=/tmp/s2344; export RAYON_NUM_THREADS=1 CARGO_TERM_COLOR=never CARGO_BUILD_JOBS=3
while pgrep -f "bash $S/c4.sh" >/dev/null; do sleep 5; done
for w in "base-2344 M" "fix-2504 P"; do set -- $w; ( cp $S/zz_ord.rs /tmp/$1/crates/ryustep/tests/; cd /tmp/$1; cargo test -p ryustep --release --test zz_ord --no-run 2>&1 | grep -A9 "^error\|Exec"; cp $(ls -t target/release/deps/zz_ord-* | grep -v '\.d$' | head -1) $S/$2_ord; rm crates/ryustep/tests/zz_ord.rs ) & done; wait; echo ORD-BUILT
cd $S; mkdir -p ord; rm -f ord/*; cd /tmp/base-2344/crates/ryustep/tests
ls -S $PWD/corpus/*.stp $PWD/data/occt/*.stp | while read f; do echo "M $f"; echo "P $f"; done | N=12 xargs -P4 -d '\n' -I{} sh -c 'a="{}"; FILE="${a#* }" timeout 1800 '$S'/${a%% *}_ord --nocapture > '$S'/ord/${a%% *}-$(basename "$a").log 2>&1'
echo ORD-DONE
