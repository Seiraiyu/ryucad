#!/bin/bash
# all137.sh: the non-window checks on v0.13.7-pre.1's Linux x64 archive, one after the other
R=/home/stonelyd/rel13p7; B=$(echo $R/x-v0.13.7-pre.1/*/ryucad); O=$R/out137; export RYUCAD_CACHE_DIR=$O/cache-check
echo "STEP check"; sh $R/scratch-13p7/last-release/check.sh $B 2>&1 | tee $O/check
echo "check exit ${PIPESTATUS[0]}"
echo "STEP mass cols"; cp -r $R/scratch-13p7/projects/hole $O/hole-mass; (cd $O/hole-mass; "$B" --no-daemon mass cols; echo "exit $?") 2>&1 | tee $O/mass-cols
unset RYUCAD_CACHE_DIR
echo "STEP known"; bash $R/run/known-issues.sh $B $O/known
for v in 0136; do cmp $O/known/round $R/scratch-13p7/results/round-new.out && echo "round same as round-new"; done
echo "STEP byhand"; bash $R/run/byhand.sh $B $O/byhand
echo ALL-DONE
