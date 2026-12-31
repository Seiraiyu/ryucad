. ~/.cargo/env; W=/home/stonelyd/.coxswain/worktrees/01MB1DMXRHSB59HYRPHB7DEKNP; S=/tmp/s2344; D=/tmp/gate-2344; mkdir -p $S/m
build() { # version commit letter
 git checkout -q -f --detach $2 && echo "$1 $(git rev-parse HEAD) $(git status -s|wc -l)"; 
 cp $S/zz-final/zz_{win,round}.rs $S/zz_corner.rs $S/rv44.rs $S/zz_t.rs crates/ryukei/tests/
 cargo test -p ryukei --release --test zz_win --test zz_round --test zz_corner --test rv44 --test zz_t --no-run > $S/m/b-$1.log 2>&1 || return 1
 for t in win round corner; do cp $(ls -t target/release/deps/zz_$t-* | grep -v '\.d$'|head -1) $S/$3_$t; done
 cp $(ls -t target/release/deps/rv44-* | grep -v '\.d$'|head -1) $S/rv_$1; cp $(ls -t target/release/deps/zz_t-* | grep -v '\.d$'|head -1) $S/zt_$1
 rm crates/ryukei/tests/zz_*.rs crates/ryukei/tests/rv44.rs
 cargo build -p ryucad --release >> $S/m/b-$1.log 2>&1 && cp target/release/ryucad $S/ryucad-$1; }
cd $D; export CARGO_BUILD_JOBS=4
build nmain ffc190d4e J && build merged 0fc518617eae6b1df840af92dd69a0ea7f94d509 K || { echo M-FAILED build; exit 1; }
cmp -s $S/rv_nmain $S/rv_merged && { echo M-FAILED same binaries; exit 1; }
echo M-BUILT
until grep -q "RESULT c-2" $S/ev/results.txt; do sleep 10; done; pkill -TERM -g $(cat $S/ev3.pgid); sleep 2; echo "ev3 stopped before its grids"
export RAYON_NUM_THREADS=1; cd $W/crates/ryukei
{ for v in nmain merged; do L=J; [ $v = merged ] && L=K
 for p in $(seq 0 17); do echo sweep $L corner $p cc; echo sweep $L win $p nw; done; for p in $(seq 0 34); do echo sweep $L round $p nr; done
 for p in graze steep touch near; do for f in 0 100; do echo rv $v $p $f x; done; done; for f in 1000 1100 2000 2100 3000 3100; do echo rv $v graze $f x; done; echo zt $v 0 0 x; done; } | xargs -P6 -L1 sh -c '
 S=/tmp/s2344; case $0 in
 sweep) P=$3 $S/$1_$2 --nocapture > $S/$1$4-$3.log 2>&1;;
 rv) CORNER=1 PART=$2 FROM=$3 TO=$(($3+100)) SECS=100000 $S/rv_$1 --nocapture > $S/rvl-$1-$2-$3.log 2>&1;;
 zt) N=2500 $S/zt_$1 --nocapture > $S/zt-$1.log 2>&1;; esac || echo "PART $0 $1 $2 $3 nonzero"'
echo M-SETS
export W=6
for v in nmain merged; do for g in side plane tip; do o=$S/m/$v-$g; mkdir -p $o; NEW=$S/ryucad-$v OUT=$o python3 $S/pronly.py $g > $o/sum.txt 2>&1; echo "GRID $v $g exit $?"; done; done
o=$S/m/far; mkdir -p $o; OLD=$S/ryucad-nmain NEW=$S/ryucad-merged OUT=$o python3 -I $S/grid_far.py plane > $o/run.log 2>&1; (cd $o && python3 -I /tmp/cone-grids-2344/show.py plane > sum.txt 2>&1); echo M-DONE
