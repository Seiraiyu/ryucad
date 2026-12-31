. ~/.cargo/env; S=/tmp/s2344; W=/home/stonelyd/.coxswain/worktrees/01MB1DMXRHSB59HYRPHB7DEKNP; export CARGO_BUILD_JOBS=5
bin() { ls -t target/release/deps/$1-* | grep -v '\.d$' | head -1; }
cd /tmp/base-2344; git rev-parse --short=9 HEAD; cargo test -p ryukei --release --test zz_hash --no-run >$S/h-b.log 2>&1 || { echo HASH-FAILED; exit 1; }; cp $(bin zz_hash) $S/hash_old
cd /tmp/gate-2344; git checkout -q -f --detach origin/cox/fix-2353-outline-near-tip; git rev-parse --short=9 HEAD; rm -f crates/ryukei/tests/zz_*.rs; cp $S/zz_hash.rs $S/zz-final/zz_{win,round}.rs $S/zz_corner.rs $S/rv44.rs crates/ryukei/tests/
cargo test -p ryukei --release --test zz_hash --test zz_win --test zz_corner --test zz_round --test rv44 --no-run >$S/h-f.log 2>&1 || { echo HASH-FAILED; exit 1; }
cp $(bin zz_hash) $S/hash_new; for t in win corner round; do cp $(bin zz_$t) $S/N_$t; done; cp $(bin rv44) $S/rv_n; echo HASH-BUILT
export RAYON_NUM_THREADS=1
{ for s in held turned old; do for v in old new; do for p in 0 1 2 3 4 5; do echo hash $s $v $p; done; done; done; } | xargs -P5 -L1 sh -c 'SET=$1 PART=$3/6 /tmp/s2344/hash_$2 --nocapture > /tmp/s2344/hs-$1-$2-$3.log 2>&1 || echo "PART $* nonzero"'; echo HASH-SETS
cd crates/ryukei
{ for p in $(seq 0 17); do echo sweep corner $p cc; echo sweep win $p nw; done; for p in $(seq 0 34); do echo sweep round $p nr; done
 for p in graze steep touch near; do for f in 0 100; do echo rv $p $f x; done; done; for f in 1000 1100 2000 2100 3000 3100; do echo rv graze $f x; done; } | xargs -P5 -L1 sh -c '
 S=/tmp/s2344; case $0 in
 sweep) P=$2 $S/N_$1 --nocapture > $S/N$3-$2.log 2>&1;;
 rv) CORNER=1 PART=$1 FROM=$2 TO=$(($2+100)) SECS=100000 $S/rv_n --nocapture > $S/rvl-n-$1-$2.log 2>&1;; esac || echo "PART $0 $1 $2 nonzero"'
echo HASH-DONE
