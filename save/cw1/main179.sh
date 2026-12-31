# main before (P) and after (M) #2523 on the 179 rows; the aimed run is paused while it works
. /tmp/s2344/env.sh; S=/tmp/s2344; K=~/s2344-keep; export RAYON_NUM_THREADS=1
until grep -qs CTL-DONE $K/ctl.log; do sleep 5; done; sleep 6
Q=$(pgrep -f '^/tmp/s2344/[CD]_zz_j2aim --nocapture$'); kill -STOP $Q; trap 'kill -CONT $Q 2>/dev/null' EXIT
b1() { W=/tmp/main-$2; [ -d $W ] || git -C /tmp/scr-2353 worktree add -q --detach $W $1 || return 1
export CARGO_TARGET_DIR=$S/t-$2; cd $W; T=crates/ryukei/tests; cp -r $S/j2/j2 $S/j2/zz_j2aim.rs $T/
# only third-party crates are reused from t-D; ryukei's own are cleaned, and the four SHA-256s are compared below
[ -d $CARGO_TARGET_DIR ] || cp -r $S/t-D $CARGO_TARGET_DIR; for p in ryukei ryukei-testkit ryu-math ryu-name; do cargo clean -q --release -p $p; done
nice cargo test -p ryukei --release --test zz_j2aim --no-run -j2 2>&1 | grep '^error' -A9 | head -40
cp $(ls -t $CARGO_TARGET_DIR/release/deps/zz_j2aim-* | grep -v '\.d$' | head -1) $S/$2_zz_j2aim; echo "$2 $(git log -1 --format=%h)"; }
b1 420a1f36c^ P & b1 420a1f36c M & wait %1 %2
sha256sum $S/[CDPM]_zz_j2aim; [ $(sha256sum $S/[CDPM]_zz_j2aim | cut -c1-64 | sort -u | wc -l) = 4 ] || { echo "MAIN179 error: kernels missing or the same"; exit 1; }
cd $S/j2; mkdir -p $K/m179; for i in 0 1 2 3; do echo M $i; done > $K/jobsM; for i in 0 1 2 3; do echo P $i; done >> $K/jobsM
xargs -P4 -L1 sh -c 'LIST='$K'/s179-$1 J2LIST='$K'/k179 SHARD=0 PART=0 OF=1 PARTS=1 N=100000 '$S'/$0_zz_j2aim --nocapture 2>&1 | grep --line-buffered -a "^J2\|panick" > '$K'/m179/$0-$1' < $K/jobsM
echo MAIN179-DONE; sleep 3
