. ~/.cargo/env; cd /tmp/s2344
W=/home/stonelyd/.coxswain/worktrees/01MB1DMXRHSB59HYRPHB7DEKNP
build() { cp rv44.rs $2/crates/ryukei/tests/rv44.rs; (cd $2; CARGO_BUILD_JOBS=2 cargo test -p ryukei --release --test rv44 --no-run > /tmp/s2344/rvb-$1.log 2>&1 || { echo "RV-FAILED build $1"; exit 1; }; cp $(ls -t target/release/deps/rv44-* | grep -v '\.d$'|head -1) /tmp/s2344/rv_$1; rm crates/ryukei/tests/rv44.rs); }
echo built
cd $W/crates/ryukei
{ for v in new head main; do for f in 0 100 1000 1100 2000 2100 3000 3100; do echo $v graze $f; done; done
  for v in new head; do for p in round near slip touch steep; do for f in 0 100; do echo $v $p $f; done; done; done; } |
 xargs -P6 -L1 sh -c 'CORNER=1 PART=$1 FROM=$2 TO=$(($2+100)) SECS=100000 RAYON_NUM_THREADS=1 /tmp/s2344/rv_$0 --nocapture > /tmp/s2344/rvl-$0-$1-$2.log 2>&1 || echo "PART $0 $1 $2 nonzero"; echo done $0 $1 $2'
echo RV-DONE
