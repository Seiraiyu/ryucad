. /tmp/s2344/env.sh; export CARGO_TARGET_DIR=/tmp/base-2344/target RAYON_NUM_THREADS=1; S=/tmp/s2344; H="PARTS=12 N=6000 LO=50 HI=10000 DNM=1200"
for x in "base-2344 B" "fix-2504 N"; do set -- $x; cd /tmp/$1; T=crates/ryukei/tests; cp -r $S/j2/j2 $S/j2/zz_j2l2.rs $T/; touch crates/ryukei/src/lib.rs
cargo test -p ryukei --release --test zz_j2l2 --no-run -j5 2>&1 | grep '^error' -A9; cp $(ls -t $CARGO_TARGET_DIR/release/deps/zz_j2l2-* | grep -v '\.d$' | head -1) $S/$2J_l2; rm -r $T/j2 $T/zz_j2*.rs; git status --short; done
cd $S/j2; rm -rf h2a; mkdir h2a; for b in 0 1 2 3; do for p in $(seq 0 11); do for v in B N; do echo $v $b $p; done; done; done > jobsh
xargs -P5 -L1 sh -c 'env '"$H"' J2ALL=1 J2LIST=none BODY=$1 PART=$2 SECS=100000 '$S'/$0J_l2 --nocapture 2>/dev/null | grep -a "^H" | sed "s/^H L/b$1 L/" > h2a/$0-$1-$2' < jobsh; echo H2ALL-DONE; sleep 2
