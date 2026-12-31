. ~/.cargo/env; S=/tmp/s2344; export CARGO_BUILD_JOBS=5 CARGO_TERM_COLOR=never PROPTEST_RNG_SEED=7275
# A = #2356's branch; B = its base, main 0852dd04d
build() { cd $2; echo $1 $(git rev-parse --short=9 HEAD) $(git diff --stat HEAD | tail -1); rm -f crates/ryukei/tests/zz_*.rs crates/ryukei/tests/rv44.rs
 cp $S/zz_meet.rs $S/zz_hash.rs $S/zz-final/zz_{win,round}.rs $S/zz_corner.rs $S/zz_t.rs $S/zz_cost.rs $S/zz_tiny.rs $S/zz_judge3.rs $S/rv44.rs crates/ryukei/tests/
 cargo test -p ryukei --release --test zz_meet --test zz_hash --test zz_win --test zz_round --test zz_corner --test zz_t --test zz_cost --test zz_tiny --test zz_judge3 --test rv44 --no-run >$S/m-$1.log 2>&1 || { echo N56E-FAILED $1; return 1; }
 for t in win corner round hash t meet cost tiny judge3; do cp $(ls -t target/release/deps/zz_$t-* | grep -v '\.d$' | head -1) $S/${1}_$t; done; cp $(ls -t target/release/deps/rv44-* | grep -v '\.d$' | head -1) $S/${1}_rv; rm crates/ryukei/tests/zz_*.rs crates/ryukei/tests/rv44.rs; }
build A /tmp/fix-2352 && build B /tmp/base-2344 || exit 1; echo N56E-BUILT
cd /tmp/fix-2352; cargo clippy -p ryukei --all-targets -- -D warnings 2>&1 | grep -E "^(error|warning)|-->|Finished"
cargo test -p ryukei --release --lib --tests --no-run 2>&1 | grep Executable | sed 's/.*(\(.*\))/\1/' > $S/n56e.bins
export RAYON_NUM_THREADS=1; cd crates/ryukei
run() { xargs -P5 -L1 sh -c '
 S=/tmp/s2344; case $0 in
 meet) PART=$2/18 $S/$1_meet --nocapture > $S/$1mt-$2.log 2>&1;;
 hash) SET=$1 PART=$3/6 $S/$2_hash --nocapture > $S/hs-$1-$2-$3.log 2>&1;;
 tiny) PART=$2 N=18000 $S/$1_tiny --nocapture 2>&1 | grep -o "T[0-9].*" > $S/ty-$1-$2.log;;
 mesh) SET=$1 N=8000 K=4000 ONLY=$S/q-$1-$2 $S/A_judge3 --nocapture > $S/j6-$1-$2.log 2>&1;;
 zt) N=8000 $S/$1_t --nocapture > $S/zt8-$1.log 2>&1;;
 rv) CORNER=1 PART=$1 FROM=$2 TO=$(($2+100)) SECS=100000 $S/$3_rv --nocapture > $S/rvl-$3-$1-$2.log 2>&1;;
 *) P=$1 $S/$3_$0 --nocapture > $S/$3$2-$1.log 2>&1;; esac || echo "PART $0 $* nonzero"'; }
{ for v in A B; do for p in $(seq 0 34); do echo round $p nr $v; done; for p in $(seq 0 17); do echo corner $p cc $v; echo win $p nw $v; done
 for p in graze steep touch near; do for f in 0 100; do echo rv $p $f $v; done; done; for f in 1000 1100 2000 2100 3000 3100; do echo rv graze $f $v; done; done; } | run; echo N56E-NEAR
{ for v in A B; do for s in held turned old; do for p in 0 1 2 3 4 5; do echo hash $s $v $p; done; done; echo zt $v; done; for p in 0 1 2 3 4 5; do echo meet A $p; echo meet B $p; done; } | run; { for v in A B; do for p in 0 1 2 3 4 5; do echo tiny $v $p; done; done; for s in held old; do for p in 0 1 2; do echo mesh $s $p; done; done; } | run; echo N56E-POSES
xargs -P3 -I{} sh -c '../../{} --test-threads=2 > /tmp/s2344/n56e-$(basename {}).log 2>&1; e=$?; echo "$(basename {}) exit=$e $(grep "^test result" /tmp/s2344/n56e-$(basename {}).log | cut -c1-80)"' < $S/n56e.bins
echo N56E-DONE
