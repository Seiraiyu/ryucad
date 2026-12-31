. ~/.cargo/env; S=/tmp/s2344; cd /tmp/gate-2344; export CARGO_BUILD_JOBS=3
git checkout -q -f --detach d4c3eb123dac3e8dc705996ffb7ba6989aa2b787; echo "$(git rev-parse HEAD) $(git status -s | wc -l)"
cp $S/zz-final/zz_{win,round}.rs $S/zz_corner.rs $S/rv44.rs $S/zz_t.rs crates/ryukei/tests/
cargo test -p ryukei --release --test zz_win --test zz_round --test zz_corner --test rv44 --test zz_t --no-run > $S/final-b.log 2>&1 && cargo build -p ryucad --release >> $S/final-b.log 2>&1 || { echo FIN-FAILED; exit 1; }
b() { ls -t target/release/deps/$1-* | grep -v '\.d$'|head -1; }
for t in win round corner; do cp $(b zz_$t) $S/F_$t; done; cp $(b rv44) $S/rv_fast; cp $(b zz_t) $S/zt_fast; cp target/release/ryucad $S/ryucad-fast; rm crates/ryukei/tests/zz_*.rs crates/ryukei/tests/rv44.rs
export RAYON_NUM_THREADS=1; cd crates/ryukei
{ for p in $(seq 0 17); do echo sweep corner $p cc; echo sweep win $p nw; done; for p in $(seq 0 34); do echo sweep round $p nr; done
 for p in graze steep touch near; do for f in 0 100; do echo rv $p $f x; done; done; for f in 1000 1100 2000 2100 3000 3100; do echo rv graze $f x; done; } | xargs -P3 -L1 sh -c '
 S=/tmp/s2344; case $0 in
 sweep) P=$2 $S/F_$1 --nocapture > $S/F$3-$2.log 2>&1;;
 rv) CORNER=1 PART=$1 FROM=$2 TO=$(($2+100)) SECS=100000 $S/rv_fast --nocapture > $S/rvl-fast-$1-$2.log 2>&1;; esac || echo "PART $0 $1 $2 nonzero"'
N=8000 $S/zt_fast --nocapture > $S/zt8-fast.log 2>&1 || echo "zt nonzero"; echo FIN-SETS
export W=3 OLD=$S/ryucad-nmain NEW=$S/ryucad-fast
while pgrep -f "s2344/g\.sh" >/dev/null; do sleep 5; done
for g in side plane tip; do o=$S/m/fast-$g; mkdir -p $o; OUT=$o python3 $S/pronly.py $g > $o/sum.txt 2>&1; echo "GRID fast $g exit $?"; done
o=$S/m/far2; mkdir -p $o; OUT=$o python3 -I $S/grid_far.py plane > $o/run.log 2>&1; (cd $o && python3 -I /tmp/cone-grids-2344/show.py plane > sum.txt 2>&1); echo FIN-DONE
