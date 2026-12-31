. ~/.cargo/env
export CARGO_BUILD_JOBS=2 RAYON_NUM_THREADS=2
W=/home/stonelyd/.coxswain/worktrees/01MB1DMXRHSB59HYRPHB7DEKNP
cp /tmp/s2344/zz_count.rs $W/crates/ryukei/tests/zz_count.rs
for d in /tmp/base-2344 $W; do n=$(basename $d); cd $d; cargo test -p ryukei --release --test zz_count zz_count -- --nocapture > /tmp/s2344/count-$n.log 2>&1; echo "$n $? $(grep -c ^CASE /tmp/s2344/count-$n.log)"; done
rm $W/crates/ryukei/tests/zz_count.rs
echo DONE-COUNT
