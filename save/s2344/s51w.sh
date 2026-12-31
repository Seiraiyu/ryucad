. ~/.cargo/env; S=/tmp/s2344; cd /tmp/fix-2351; export CARGO_BUILD_JOBS=5
while pgrep -x -f "bash /tmp/s2344/kfix.sh" >/dev/null; do sleep 20; done
rm -f crates/ryukei/tests/zz_eight.rs; cp $S/zz-final/zz_{win,round}.rs $S/zz_{corner,cost,t}.rs $S/rv44.rs crates/ryukei/tests/
cargo test -p ryukei --release --test zz_win --test zz_round --test zz_corner --test rv44 --test zz_t --test zz_cost --no-run > $S/s51w-b.log 2>&1 || { echo S51W-FAILED; exit 1; }
b() { ls -t target/release/deps/$1-* | grep -v '\.d$'|head -1; }
for t in win round corner; do cp $(b zz_$t) $S/W_$t; done; cp $(b rv44) $S/rv_w; cp $(b zz_t) $S/zt_w; cp $(b zz_cost) $S/cost_w
rm crates/ryukei/tests/zz_*.rs crates/ryukei/tests/rv44.rs; echo S51W-BUILT
export RAYON_NUM_THREADS=1; cd crates/ryukei
{ for p in $(seq 0 17); do echo sweep corner $p cc; echo sweep win $p nw; done; for p in $(seq 0 34); do echo sweep round $p nr; done
 for p in graze steep touch near; do for f in 0 100; do echo rv $p $f x; done; done; for f in 1000 1100 2000 2100 3000 3100; do echo rv graze $f x; done; } | xargs -P5 -L1 sh -c '
 S=/tmp/s2344; case $0 in
 sweep) P=$2 $S/W_$1 --nocapture > $S/W$3-$2.log 2>&1;;
 rv) CORNER=1 PART=$1 FROM=$2 TO=$(($2+100)) SECS=100000 $S/rv_w --nocapture > $S/rvl-w-$1-$2.log 2>&1;; esac || echo "PART $0 $1 $2 nonzero"'
echo S51W-SETS
N=8000 $S/zt_w --nocapture > $S/zt8-w.log 2>&1 || echo "zt nonzero"; echo S51W-DONE
