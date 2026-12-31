. ~/.cargo/env; S=/tmp/s2344; cd /tmp/fix-2352; export CARGO_BUILD_JOBS=2
cp $S/zz-final/zz_{win,round}.rs $S/zz_corner.rs $S/rv44.rs $S/zz_t.rs crates/ryukei/tests/
cargo test -p ryukei --release --test zz_held --test zz_win --test zz_round --test zz_corner --test rv44 --test zz_t --no-run > $S/f52-b.log 2>&1 || { echo F52-FAILED; exit 1; }
b() { ls -t target/release/deps/$1-* | grep -v '\.d$'|head -1; }
for t in win round corner; do cp $(b zz_$t) $S/H_$t; done; cp $(b rv44) $S/rv_h; cp $(b zz_t) $S/zt_h; cp $(b zz_held) $S/held_h
rm crates/ryukei/tests/zz_*.rs crates/ryukei/tests/rv44.rs
export RAYON_NUM_THREADS=1; cd crates/ryukei
$S/held_h zz_now_right --nocapture 2>&1 | cut -c1-700 > $S/held.log; echo F52-HELD
{ for p in $(seq 0 17); do echo sweep corner $p cc; echo sweep win $p nw; done; for p in $(seq 0 34); do echo sweep round $p nr; done
 for p in graze steep touch near; do for f in 0 100; do echo rv $p $f x; done; done; for f in 1000 1100 2000 2100 3000 3100; do echo rv graze $f x; done; } | xargs -P3 -L1 sh -c '
 S=/tmp/s2344; case $0 in
 sweep) P=$2 $S/H_$1 --nocapture > $S/H$3-$2.log 2>&1;;
 rv) CORNER=1 PART=$1 FROM=$2 TO=$(($2+100)) SECS=100000 $S/rv_h --nocapture > $S/rvl-h-$1-$2.log 2>&1;; esac || echo "PART $0 $1 $2 nonzero"'
echo F52-SETS
N=8000 $S/zt_h --nocapture > $S/zt8-h.log 2>&1 || echo "zt nonzero"; echo F52-DONE
