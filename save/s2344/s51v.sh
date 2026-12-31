. ~/.cargo/env; S=/tmp/s2344; cd /tmp/fix-2351; export CARGO_BUILD_JOBS=5
(cd /tmp/fix-2352; cp $S/zz_cost.rs crates/ryukei/tests/; cargo test -p ryukei --release --test zz_cost --no-run >/dev/null 2>&1; cp $(ls -t target/release/deps/zz_cost-* | grep -v '\.d$'|head -1) $S/cost_h; rm crates/ryukei/tests/zz_cost.rs)
rm -f crates/ryukei/tests/zz_eight.rs; cp $S/zz-final/zz_{win,round}.rs $S/zz_{corner,cost,t}.rs $S/rv44.rs crates/ryukei/tests/
cargo test -p ryukei --release --test zz_win --test zz_round --test zz_corner --test rv44 --test zz_t --test zz_cost --no-run > $S/s51v-b.log 2>&1 || { echo S51V-FAILED; exit 1; }
b() { ls -t target/release/deps/$1-* | grep -v '\.d$'|head -1; }
for t in win round corner; do cp $(b zz_$t) $S/V_$t; done; cp $(b rv44) $S/rv_v; cp $(b zz_t) $S/zt_v; cp $(b zz_cost) $S/cost_v
rm crates/ryukei/tests/zz_*.rs crates/ryukei/tests/rv44.rs; echo S51V-BUILT
export RAYON_NUM_THREADS=1; cd crates/ryukei
{ for p in $(seq 0 17); do echo sweep corner $p cc; echo sweep win $p nw; done; for p in $(seq 0 34); do echo sweep round $p nr; done
 for p in graze steep touch near; do for f in 0 100; do echo rv $p $f x; done; done; for f in 1000 1100 2000 2100 3000 3100; do echo rv graze $f x; done; } | xargs -P5 -L1 sh -c '
 S=/tmp/s2344; case $0 in
 sweep) P=$2 $S/V_$1 --nocapture > $S/V$3-$2.log 2>&1;;
 rv) CORNER=1 PART=$1 FROM=$2 TO=$(($2+100)) SECS=100000 $S/rv_v --nocapture > $S/rvl-v-$1-$2.log 2>&1;; esac || echo "PART $0 $1 $2 nonzero"'
echo S51V-SETS
for k in 1 2; do for v in nmain h q v; do $S/cost_$v --nocapture | grep -E "TIME|panick" | sed "s/^/$v /"; done; done; echo S51V-COST
N=8000 $S/zt_v --nocapture > $S/zt8-v.log 2>&1 || echo "zt nonzero"; echo S51V-DONE
