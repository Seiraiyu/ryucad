. ~/.cargo/env; S=/tmp/s2344; export CARGO_BUILD_JOBS=3 CARGO_TERM_COLOR=never
# Y = new main, Z = #2445 merged with it (never pushed)
build() { cd $2; echo $1 $(git rev-parse --short=9 HEAD); rm -f crates/ryukei/tests/zz_*.rs crates/ryukei/tests/rv44.rs
 cp $S/zz_meet.rs $S/zz_hash.rs $S/zz-final/zz_win.rs $S/zz_corner.rs $S/zz_t.rs $S/rv44.rs crates/ryukei/tests/
 cargo test -p ryukei --release --test zz_meet --test zz_hash --test zz_win --test zz_corner --test zz_t --test rv44 --no-run >$S/m-$1.log 2>&1 || { echo MZ-FAILED $1; return 1; }
 for t in win corner hash t meet; do cp $(ls -t target/release/deps/zz_$t-* | grep -v '\.d$' | head -1) $S/${1}_$t; done; cp $(ls -t target/release/deps/rv44-* | grep -v '\.d$' | head -1) $S/${1}_rv; rm crates/ryukei/tests/zz_*.rs crates/ryukei/tests/rv44.rs; }
build Y /tmp/base-2344 & a=$!; build Z /tmp/gate-2344 & b=$!; wait $a && wait $b || exit 1; echo MZ-BUILT
export RAYON_NUM_THREADS=1; cd /tmp/gate-2344/crates/ryukei
run() { xargs -P5 -L1 sh -c '
 S=/tmp/s2344; case $0 in
 meet) PART=$2/18 $S/$1_meet --nocapture > $S/$1mt-$2.log 2>&1;;
 hash) SET=$1 PART=$3/6 $S/$2_hash --nocapture > $S/hs-$1-$2-$3.log 2>&1;;
 zt) N=8000 $S/$1_t --nocapture > $S/zt8-$1.log 2>&1;;
 rv) CORNER=1 PART=$1 FROM=$2 TO=$(($2+100)) SECS=100000 $S/$3_rv --nocapture > $S/rvl-$3-$1-$2.log 2>&1;;
 *) P=$1 $S/$3_$0 --nocapture > $S/$3$2-$1.log 2>&1;; esac || echo "PART $0 $* nonzero"'; }
for p in $(seq 0 17); do echo meet Y $p; echo meet Z $p; done | run; echo MZ-MEET
{ for p in $(seq 0 17); do for v in Y Z; do echo corner $p cc $v; echo win $p nw $v; done; done
 for v in Y Z; do for p in graze steep touch near; do for f in 0 100; do echo rv $p $f $v; done; done; for f in 1000 1100 2000 2100 3000 3100; do echo rv graze $f $v; done; done; } | run; echo MZ-NEAR
{ for s in held turned old; do for v in Y Z; do for p in 0 1 2 3 4 5; do echo hash $s $v $p; done; done; done; echo zt Y; echo zt Z; } | run
echo MZ-DONE
