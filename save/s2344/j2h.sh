. /tmp/s2344/env.sh; export CARGO_TARGET_DIR=/tmp/base-2344/target RAYON_NUM_THREADS=1; S=/tmp/s2344
for x in "base-2344 B" "fix-2504 N"; do set -- $x; cd /tmp/$1; T=crates/ryukei/tests; cp -r $S/j2/j2 $S/j2/zz_j2zt.rs $S/j2/zz_j2l2.rs $T/; touch crates/ryukei/src/lib.rs
cargo test -p ryukei --release --test zz_j2zt --test zz_j2l2 --no-run -j5 2>&1 | grep '^error' -A9
for t in zt l2; do cp $(ls -t $CARGO_TARGET_DIR/release/deps/zz_j2$t-* | grep -v '\.d$' | head -1) $S/$2J_$t; done; rm -r $T/j2 $T/zz_j2*.rs; git status --short
cd $S/j2; J2LIST=hand.keys ONLY=only9214 N=8000 $S/$2J_zt --nocapture 2>&1 | grep -a "^J2\|panick" | sed "s/^/$2 /"; J2LIST=hand.keys ONLY=3094 BODY=1 PART=0 PARTS=12 N=6000 LO=50 HI=10000 DNM=1200 $S/$2J_l2 --nocapture 2>&1 | grep -a "^J2\|panick" | sed "s/^/$2 /"; done
echo HAND-DONE; sleep 2
