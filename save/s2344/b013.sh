. /tmp/s2344/env.sh; export CARGO_TARGET_DIR=/tmp/base-2344/target; S=/tmp/s2344
for x in "pick-2504 D" "base-013 C"; do set -- $x; touch $S/stamp013; cd /tmp/$1; T=crates/ryukei/tests; cp -r $S/j2/j2 $S/j2/zz_j2l2.rs $S/j2/zz_j2zt.rs $S/rv44.rs $T/; cp $S/zz_ord.rs crates/ryustep/tests/; touch crates/ryukei/src/lib.rs
cargo test -p ryukei --release --test zz_j2l2 --test zz_j2zt --test rv44 --no-run -j6 2>&1 | grep '^error' -A9 | head -40
cargo test -p ryustep --release --test zz_ord --no-run -j6 2>&1 | grep '^error' -A9 | head -40
for t in zz_j2l2 zz_j2zt rv44 zz_ord; do b=$(find $CARGO_TARGET_DIR/release/deps -name "$t-*" -newer $S/stamp013  | grep -v '\.d$' | head -1); [ -n "$b" ] && cp $b $S/$2_$t; done; rm -r $T/j2 $T/zz_j2*.rs $T/rv44.rs crates/ryustep/tests/zz_ord.rs; git status --short; echo "built $2"; done
ls $S/[CD]_zz_j2l2 | wc -l | grep -q 2 || { echo "error: a kernel is missing"; exit; }
cd $S/j2; H="PARTS=12 N=6000 LO=50 HI=10000 DNM=1200"; rm -rf h2a13; mkdir h2a13; for b in 0 1 2 3; do for p in $(seq 0 11); do for v in C D; do echo $v $b $p; done; done; done > jobsh13
export RAYON_NUM_THREADS=1; xargs -P5 -L1 sh -c 'env '"$H"' J2ALL=1 J2LIST=none BODY=$1 PART=$2 SECS=100000 '$S'/$0_zz_j2l2 --nocapture 2>/dev/null | grep -a "^H" | sed "s/^H L/b$1 L/" > h2a13/$0-$1-$2' < jobsh13; echo H13-DONE; sleep 2
