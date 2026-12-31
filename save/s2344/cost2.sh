. ~/.cargo/env; S=/tmp/s2344; cd /tmp/gate-2344; export CARGO_BUILD_JOBS=3
git checkout -q -f --detach 0fc518617eae6b1df840af92dd69a0ea7f94d509 && git apply $S/fast.patch || { echo COST-FAILED patch; exit 1; }
cp $S/zz_cost.rs $S/zz-final/zz_{win,round}.rs $S/zz_corner.rs $S/rv44.rs $S/zz_t.rs crates/ryukei/tests/
cargo test -p ryukei --release --test zz_cost --test zz_win --test zz_round --test zz_corner --test rv44 --test zz_t --test lost_cuts --no-run > $S/cost-b.log 2>&1 || { echo COST-FAILED; exit 1; }
b() { ls -t target/release/deps/$1-* | grep -v '\.d$'|head -1; }
cp $(b zz_cost) $S/cost_fast; for t in win round corner; do cp $(b zz_$t) $S/F_$t; done; cp $(b rv44) $S/rv_fast; cp $(b zz_t) $S/zt_fast; cp $(b lost_cuts) $S/lost_fast
rm crates/ryukei/tests/zz_*.rs crates/ryukei/tests/rv44.rs
export RAYON_NUM_THREADS=1; for k in 1 2; do for v in nmain merged fast; do $S/cost_$v --nocapture | grep -E "TIME|panick" | sed "s/^/$v /"; done; done; (cd crates/ryukei; $S/lost_fast 2>&1 | tail -2); echo COST-DONE
