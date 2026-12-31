. ~/.cargo/env; S=/tmp/s2344; export CARGO_BUILD_JOBS=5 PROPTEST_RNG_SEED=7275 CARGO_TERM_COLOR=never
while pgrep -x -f "bash /tmp/s2344/m52.sh" >/dev/null; do sleep 10; done
bin() { ls -t target/release/deps/$1-* | grep -v '\.d$' | head -1; }
# M = merged #2421, X = the new main
for v in L; do
 cd /tmp/fix-2351
 echo $v $(git rev-parse --short=9 HEAD) $(git status --short | wc -l)
 cp $S/zz_hash.rs $S/zz-final/zz_{win,round}.rs $S/zz_corner.rs $S/zz_t.rs $S/rv44.rs crates/ryukei/tests/
 cargo test -p ryukei --release --test zz_hash --test zz_win --test zz_corner --test zz_round --test zz_t --test rv44 --no-run >$S/m-$v.log 2>&1 || { echo M51-FAILED; exit 1; }
 for t in win corner round hash t; do cp $(bin zz_$t) $S/${v}_$t; done; cp $(bin rv44) $S/${v}_rv; rm crates/ryukei/tests/zz_*.rs crates/ryukei/tests/rv44.rs
done; echo M51-BUILT
cd /tmp/fix-2351
cargo clippy -p ryukei --all-targets -- -D warnings 2>&1 | grep -E "^(error|warning)|-->|Finished"
cargo test -p ryukei --release --lib --test lost_cuts --test booleans --test sections --test boolean_props --test determinism --test fuzz_regressions --no-run 2>&1 | grep Executable | sed 's/.*(\(.*\))/\1/' > $S/m51.bins; wc -l < $S/m51.bins
export RAYON_NUM_THREADS=1; cd crates/ryukei
{ for s in held turned old; do for v in L; do for p in 0 1 2 3 4 5; do echo hash $s $v $p; done; done; done
 for v in L; do echo zt $v x x; for p in $(seq 0 17); do echo corner $p cc $v; echo win $p nw $v; done; for p in $(seq 0 34); do echo round $p nr $v; done
 for p in graze steep touch near; do for f in 0 100; do echo rv $p $f $v; done; done; for f in 1000 1100 2000 2100 3000 3100; do echo rv graze $f $v; done; done; } | xargs -P5 -L1 sh -c '
 S=/tmp/s2344; case $0 in
 hash) SET=$1 PART=$3/6 $S/$2_hash --nocapture > $S/hs-$1-$2-$3.log 2>&1;;
 zt) N=8000 $S/$1_t --nocapture > $S/zt8-$1.log 2>&1;;
 rv) CORNER=1 PART=$1 FROM=$2 TO=$(($2+100)) SECS=100000 $S/$3_rv --nocapture > $S/rvl-$3-$1-$2.log 2>&1;;
 *) P=$1 $S/$3_$0 --nocapture > $S/$3$2-$1.log 2>&1;; esac || echo "PART $0 $* nonzero"'
echo M51-SETS
xargs -P3 -I{} sh -c '../../{} --test-threads=2 > /tmp/s2344/m51-$(basename {}).log 2>&1; e=$?; echo "$(basename {}) exit=$e $(grep "^test result" /tmp/s2344/m51-$(basename {}).log | cut -c1-80)"' < $S/m51.bins
echo M51-DONE
