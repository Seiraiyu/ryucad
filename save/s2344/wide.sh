# Choice 2's first evidence, once the long run is over: the sweeps with the outline test on every cone section edge
while pgrep -f 's2344/all3\.sh' >/dev/null; do sleep 10; done
. ~/.cargo/env; W=/home/stonelyd/.coxswain/worktrees/01MB1DMXRHSB59HYRPHB7DEKNP; cd $W
cp /tmp/s2344/zz-final/zz_{win,round}.rs /tmp/s2344/zz_corner.rs /tmp/s2344/rv44.rs /tmp/s2344/zz_t.rs crates/ryukei/tests/
CARGO_BUILD_JOBS=6 cargo test -p ryukei --release --test zz_win --test zz_round --test zz_corner --test rv44 --test zz_t --no-run > /tmp/s2344/wide.log 2>&1 || { echo WIDE-FAILED; exit 1; }
for t in win round corner; do cp $(ls -t target/release/deps/zz_$t-* | grep -v '\.d$'|head -1) /tmp/s2344/w_$t; done
cp $(ls -t target/release/deps/rv44-* | grep -v '\.d$'|head -1) /tmp/s2344/rv_wide; cp $(ls -t target/release/deps/zz_t-* | grep -v '\.d$'|head -1) /tmp/s2344/zt_wide
rm crates/ryukei/tests/zz_*.rs crates/ryukei/tests/rv44.rs
bash /tmp/s2344/new3.sh w
cd crates/ryukei
{ for p in graze steep touch near; do for f in 0 100; do echo $p $f; done; done; for f in 1000 1100 2000 2100 3000 3100; do echo graze $f; done; } | xargs -P6 -L1 sh -c 'CORNER=1 PART=$0 FROM=$1 TO=$(($1+100)) SECS=100000 RAYON_NUM_THREADS=1 /tmp/s2344/rv_wide --nocapture > /tmp/s2344/rvl-wide-$0-$1.log 2>&1 || echo "PART $0 $1 nonzero"'
N=2500 RAYON_NUM_THREADS=1 /tmp/s2344/zt_wide --nocapture > /tmp/s2344/zt-wide.log 2>&1
echo WIDE-DONE
