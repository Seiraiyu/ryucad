. /tmp/s2344/env.sh; export CARGO_TARGET_DIR=/tmp/base-2344/target; D=/tmp/base-2344; S=/tmp/s2344; cd $D
for x in "c1364bc3b LA" "e86a38d8d NA" "cbb25adfe BA"; do set -- $x; git checkout -q -- crates/ryukei/src; git checkout -q $1 || exit 1
[ $2 = BA ] || python3 -I $S/mark.py . ; cp $S/zz_aim.rs crates/ryukei/tests/; touch crates/ryukei/src/lib.rs
cargo test -p ryukei --release --test zz_aim --no-run -j4 2>&1 | grep '^error' -A9; b=$(ls -t target/release/deps/zz_aim-* | grep -v '\.d$' | head -1); [ -n "$b" ] && cp $b $S/$2_aim; rm crates/ryukei/tests/zz_aim.rs; echo "built $2"
[ $2 = LA ] && { mkdir -p $S/aim; rm -f $S/aim/*; for i in 0 1; do (LOOSE_LOG=$S/aim/LA.log$i SHARD=$i OF=2 N=1000000 SECS=240 RAYON_NUM_THREADS=1 $S/LA_aim --nocapture > $S/aim/LA.out$i 2>&1) & done; }
done; git checkout -q -- crates/ryukei/src; git checkout -q cbb25adfe; git status --short; wait; echo AIM-DONE; sleep 3
