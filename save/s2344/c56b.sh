. ~/.cargo/env; S=/tmp/s2344; export CARGO_BUILD_JOBS=5 CARGO_TERM_COLOR=never PROPTEST_RNG_SEED=7275
# C = #2356 + #2350, D = main + #2350
build() { cd $2; echo $1 $(git rev-parse --short=9 HEAD) $(git diff --stat HEAD | tail -1); rm -f crates/ryukei/tests/zz_*.rs crates/ryukei/tests/rv44.rs
 cp $S/zz_meet.rs $S/zz_hash.rs $S/zz-final/zz_{win,round}.rs $S/zz_corner.rs $S/zz_t.rs $S/zz_cost.rs $S/rv44.rs crates/ryukei/tests/
 cargo test -p ryukei --release --test zz_meet --test zz_hash --test zz_win --test zz_round --test zz_corner --test zz_t --test zz_cost --test rv44 --no-run >$S/m-$1.log 2>&1 || { echo C56B-FAILED $1; return 1; }
 for t in win corner round hash t meet cost; do cp $(ls -t target/release/deps/zz_$t-* | grep -v '\.d$' | head -1) $S/${1}_$t; done; cp $(ls -t target/release/deps/rv44-* | grep -v '\.d$' | head -1) $S/${1}_rv; rm crates/ryukei/tests/zz_*.rs crates/ryukei/tests/rv44.rs; }
while pgrep -x -f "bash /tmp/s2344/n56b.sh" >/dev/null; do sleep 10; done; build C /tmp/gate-2344 && build D /tmp/scr-2353 || exit 1; echo C56B-BUILT
cd /tmp/gate-2344; cargo clippy -p ryukei --all-targets -- -D warnings 2>&1 | grep -E "^(error|warning)|-->|Finished"
cargo test -p ryukei --release --lib --test booleans --test lost_cuts --test sections --test seams --test snug_fits --no-run 2>&1 | grep Executable | sed 's/.*(\(.*\))/\1/' > $S/c56.bins
export RAYON_NUM_THREADS=1; cd crates/ryukei
run() { xargs -P5 -L1 sh -c '
 S=/tmp/s2344; case $0 in
 meet) PART=$2/18 $S/$1_meet --nocapture > $S/$1mt-$2.log 2>&1;;
 hash) SET=$1 PART=$3/6 $S/$2_hash --nocapture > $S/hs-$1-$2-$3.log 2>&1;;
 zt) N=8000 $S/$1_t --nocapture > $S/zt8-$1.log 2>&1;;
 rv) CORNER=1 PART=$1 FROM=$2 TO=$(($2+100)) SECS=100000 $S/$3_rv --nocapture > $S/rvl-$3-$1-$2.log 2>&1;;
 *) P=$1 $S/$3_$0 --nocapture > $S/$3$2-$1.log 2>&1;; esac || echo "PART $0 $* nonzero"'; }
{ for v in C D; do for p in $(seq 0 34); do echo round $p nr $v; done; for p in $(seq 0 17); do echo corner $p cc $v; echo win $p nw $v; done
 for p in graze steep touch near; do for f in 0 100; do echo rv $p $f $v; done; done; for f in 1000 1100 2000 2100 3000 3100; do echo rv graze $f $v; done; done; } | run; echo C56B-NEAR
{ for v in C D; do for s in held turned old; do for p in 0 1 2 3 4 5; do echo hash $s $v $p; done; done; echo zt $v; done; for p in 0 1 2 3 4 5; do echo meet C $p; echo meet D $p; done; } | run; echo C56B-POSES
xargs -P3 -I{} sh -c '../../{} --test-threads=2 > /tmp/s2344/c56b-$(basename {}).log 2>&1; e=$?; echo "$(basename {}) exit=$e $(grep "^test result" /tmp/s2344/c56b-$(basename {}).log | cut -c1-80)"' < $S/c56.bins
echo C56B-DONE
