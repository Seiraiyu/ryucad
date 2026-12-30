#!/bin/bash
# every command of $1, one after the other, whatever the last did
bad=0; mkdir -p out
while IFS= read -r c <&3; do
  a=$(date +%s); echo "::group::$c"; bash -c "$c" 2>&1 | tee out/last.log; x=${PIPESTATUS[0]}; echo "::endgroup::"
  s=$(grep '^test result' out/last.log | awk '{p+=$4;f+=$6;i+=$8} END{print p+0" passed "f+0" failed "i+0" ignored"}')
  [ $x = 0 ] && k=PASS || { k=FAIL; bad=1; grep -E '^test .*FAILED' out/last.log | sort -u; }
  echo "RESULT $k $(($(date +%s)-a))s $s | $c" | tee -a "$GITHUB_STEP_SUMMARY"
done 3<"$1"
exit $bad
