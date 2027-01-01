#!/usr/bin/env bash
# release-bars.sh's judge passes a log only if every test in it was judged.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
log=$(mktemp)
trap 'rm -f "$log"' EXIT

# judged <pass|fail> <what it must say> <tests> <named elsewhere>, the log on stdin
judged() {
  cat > "$log"
  local said got=pass
  said=$(bash "$here/release-bars.sh" judge "$log" "$3" "$4") || got=fail
  if [ "$got" != "$1" ] || [[ "$said" != *"$2"* ]]; then
    printf 'FAILED: wanted %s with "%s", got %s:\n%s\nfor:\n' "$1" "$2" "$got" "$said"
    cat "$log"
    exit 1
  fi
}

judged pass "" "" "" <<'L'
running 2 tests
test quick ... 12 compared, 3 skipped
ok
test props::none_skipped ... ok
test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
L
ignored='running 2 tests
test slow ... ignored, a quiet machine
test quick ... ok
test result: ok. 1 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out'
judged fail "slow is ignored" "" "" <<<"$ignored"
judged pass "" "" "other slow" <<<"$ignored"
judged fail "slow did not run" "quick slow" "slow" <<<"$ignored"
judged pass "" "--include-ignored quick" "slow" <<<"$ignored"
judged fail "skipped: /x/SMA.step missing" "" "" <<'L'
running 1 test
test reads_a_file ... skipped: /x/SMA.step missing
ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
L
judged fail "testcase1: not fetched" "" "" <<'L'
test timed ... 
testcase1: not fetched, skipped
ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
L
judged fail "missed before too: 1.2 s (#1)" "" "" <<'L'
test a ... unmet, accepted once: 1.2 s (#1)
ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
L
judged fail "NEW: a" "" "" <<'L'
test a ... 
thread 'a' (7) panicked at crates/x/tests/bar.rs:1:1:
1.2 s over 1 s
FAILED
failures:
    a
test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out
L
judged fail "no test ran" "" "" <<'L'
running 0 tests
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 9 filtered out
L
echo "release-bars.sh: ok"
