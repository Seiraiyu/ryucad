. ~/.cargo/env; W=/home/stonelyd/.coxswain/worktrees/01MB1DMXRHSB59HYRPHB7DEKNP; cd $W
D=/tmp/base-2344; (cd $W; git diff HEAD) > /tmp/s2344/v3.patch; cd $D; git checkout -q -f --detach 1d9a4c4ef && git apply /tmp/s2344/v3.patch || { echo V3-FAILED patch; exit 1; }
cp /tmp/s2344/zz-final/zz_{win,round}.rs /tmp/s2344/zz_corner.rs /tmp/s2344/rv44.rs /tmp/s2344/zz_t.rs crates/ryukei/tests/
CARGO_BUILD_JOBS=2 cargo test -p ryukei --release --test lost_cuts --test zz_win --test zz_round --test zz_corner --test rv44 --test zz_t --no-run > /tmp/s2344/v3.log 2>&1 || { echo V3-FAILED build; exit 1; }
for t in win round corner; do cp $(ls -t target/release/deps/zz_$t-* | grep -v '\.d$'|head -1) /tmp/s2344/x_$t; done
cp $(ls -t target/release/deps/rv44-* | grep -v '\.d$'|head -1) /tmp/s2344/rv_v3; cp $(ls -t target/release/deps/zz_t-* | grep -v '\.d$'|head -1) /tmp/s2344/zt_v3
rm crates/ryukei/tests/zz_*.rs crates/ryukei/tests/rv44.rs
(cd crates/ryukei; RUST_TEST_THREADS=2 RAYON_NUM_THREADS=1 $(ls -t ../../target/release/deps/lost_cuts-* | grep -v '\.d$'|head -1) > /tmp/s2344/v3-lost.log 2>&1; echo "lost_cuts exit=$?")
sed 's/-P5/-P2/' /tmp/s2344/new3.sh > /tmp/s2344/new3-2.sh; bash /tmp/s2344/new3-2.sh x
cd $W/crates/ryukei
{ for p in graze steep touch near; do for f in 0 100; do echo $p $f; done; done; for f in 1000 1100 2000 2100 3000 3100; do echo graze $f; done; echo zt 0; } | xargs -P2 -L1 sh -c 'export RAYON_NUM_THREADS=1; if [ $0 = zt ]; then N=2500 /tmp/s2344/zt_v3 --nocapture > /tmp/s2344/zt-v3.log 2>&1; else CORNER=1 PART=$0 FROM=$1 TO=$(($1+100)) SECS=100000 /tmp/s2344/rv_v3 --nocapture > /tmp/s2344/rvl-v3-$0-$1.log 2>&1; fi || echo "PART $0 $1 nonzero"'
echo V3-DONE
