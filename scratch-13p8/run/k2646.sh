#!/bin/bash
export PATH=$PATH:~/.cargo/bin; cd ~/.coxswain/worktrees/01MB5TKDP8XFS000ZFTGGNZR7D; O=/home/stonelyd/rel13p7/v0.13.8
nice cargo test --locked --release -j8 -p ryukei --no-run --test narrow_cuts --test determinism --test booleans > $O/k-build.log 2>&1 || { tail -20 $O/k-build.log; echo KERN-END build failed; exit; }
echo "built $(date -u +%H:%M:%S)"
for t in narrow_cuts determinism booleans; do cargo test --locked --release -p ryukei --test $t -- --test-threads=6 > $O/k-$t.log 2>&1; echo "$t exit $? $(grep -a 'test result' $O/k-$t.log)"; grep -aE 'FAILED|panicked' $O/k-$t.log | head -5; done
git diff --stat -- crates/ryukei/tests/golden; echo "KERN-END $(date -u +%H:%M:%S)"
