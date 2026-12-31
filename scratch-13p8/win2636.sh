#!/bin/bash
# The three apps' closing tests on lavapipe, ryuplm-app's pictures compared and the two new ones redrawn
export PATH=$PATH:~/.cargo/bin; cd ~/.coxswain/worktrees/01MB5TKDP8XFS000ZFTGGNZR7D
export VK_DRIVER_FILES=/usr/share/vulkan/icd.d/lvp_icd.json VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.json RYUCAD_REQUIRE_GPU=1 RYUEDA_REQUIRE_GPU=1 RYUPLM_REQUIRE_GPU=1
O=/home/stonelyd/rel13p7/v0.13.8; nice cargo build --locked -j8 -p ryucad -p ryueda -p ryuplm > $O/build.log 2>&1 || { tail -20 $O/build.log; echo WIN-END build failed; exit; }
nice cargo test --locked --no-run -j8 -p ryu-app -p ryucad-app -p ryueda-app -p ryuplm-app > $O/build2.log 2>&1 || { tail -20 $O/build2.log; echo WIN-END test build failed; exit; }
echo "built $(date -u +%H:%M:%S)"
t(){ n=$1; shift; cargo test --locked "$@" > $O/$n.log 2>&1; echo "$n exit $? $(grep -a 'test result' $O/$n.log | grep -v ' 0 passed; 0 failed' | tr '\n' ' ')"; grep -aE '^test .*(FAILED|ignored)|panicked|drawn, not compared|skipped' $O/$n.log | head; }
t ryu-app -p ryu-app & t ryucad-win -p ryucad-app --test window -- a_window_waits & t ryueda-win -p ryueda-app --test window -- a_window_waits &
t ryuplm-win -p ryuplm-app --test window & t ryuplm-old -p ryuplm-app --test snapshot -- --skip not_saved_yet & wait
UPDATE_SNAPSHOTS=1 t ryuplm-new -p ryuplm-app --test snapshot -- not_saved_yet
t ryuplm-again -p ryuplm-app --test snapshot -- not_saved_yet
echo "WIN-END $(date -u +%H:%M:%S)"
