#!/usr/bin/env bash
# A product's speed tests at their real limits, from scripts/release-bars.txt,
# which says how to start them all with one command. bars.yml runs this.
#
#   release-bars.sh list <product> [<where>]   prints the product's rows
#   release-bars.sh run <product> <where>      runs them all, one test at a
#                                              time, and fails if any failed
#   release-bars.sh judge <log>                prints what a strict run missed,
#                                              with its figures, and fails if
#                                              it missed anything or judged
#                                              nothing
set -euo pipefail
cd "$(dirname "$0")/.."
cmd=${1:?list, run or judge} product=${2:?a product, or a log} where=${3:-}

# What a run's log says it missed. A test may print a miss and pass, as
# ryueda's do for times once accepted, or say it judged nothing: here both
# fail, the first marked as missed before, with its issues. A miss that is accepted for a release is named in its notes, never
# in this script or its list.
judge() {
  local missed
  # The failed tests are named at the end, so the log is read twice; the
  # tests that expect a panic print one too, and aren't misses.
  missed=$(awk '
    NR == FNR {
      if (/^failures:$/) names = 1
      else if (names && /^    [^ ]+$/) failed[$1] = 1
      next
    }
    /unmet, accepted/ {
      line = $0
      sub(/.*unmet, accepted[^:]*: /, "", line)
      print "  missed before too: " line
      next
    }
    /the bar isn.t judged/ { print "  NOT JUDGED: " $0; next }
    /panicked at/ {
      split($0, quoted, "\047")
      n = (quoted[2] in failed) ? 2 : 0
      if (n) print "  NEW: " quoted[2]
      next
    }
    n > 0 { n--; if ($0 !~ /^note:/ && $0 != "") print "    " $0 }' "$1" "$1")
  if [ -n "$missed" ]; then
    printf '%s\n' "$missed"
    return 1
  fi
  # A name that matches nothing passes with no test run.
  if ! grep -qE '^test result: ok\. [1-9]' "$1" || grep -q '^test result: FAILED' "$1"; then
    echo "  no test ran, or one failed: see its log above"
    return 1
  fi
}

if [ "$cmd" = judge ]; then
  judge "$product"
  exit
fi

rows() {
  awk -F'|' -v p="$product" -v w="$where" '
    /^#/ || NF == 0 { next }
    { for (i = 1; i <= NF; i++) gsub(/^ +| +$/, "", $i) }
    NF != 8 { print "release-bars.txt:" NR ": not eight columns" > "/dev/stderr"; exit 1 }
    $1 == p && (w == "" || $2 == w) {
      print $1 "|" $2 "|" $3 "|" $4 "|" $5 "|" $6 "|" $7 "|" $8
    }' scripts/release-bars.txt
}

list=$(rows)
[ -n "$list" ] || { echo "release-bars.txt has no such rows: $product $where" >&2; exit 2; }
case $cmd in
  list) echo "$list" ;;
  run)
    : "${where:?bars or devcontainer}"
    passed="" failed=""
    summary=${GITHUB_STEP_SUMMARY:-/dev/null}
    while IFS='|' read -r _ _ crate target switch features corpus args <&3; do
      echo "== $crate $target ($switch=1): $(uptime 2>/dev/null || date)"
      line=(cargo test -p "$crate" --release --test "$target")
      [ -z "$features" ] || line+=(--features "$features")
      # The arguments are words: names of tests, `--ignored`.
      # shellcheck disable=SC2206
      line+=(-- --nocapture --test-threads=1 $args)
      out=$(mktemp)
      ok=true
      require=()
      case $corpus in
        "") ;;
        import)
          sh scripts/fetch-import-corpus.sh --no-kicad || ok=false
          require=(RYUEDA_REQUIRE_ALTIUM=1 RYUEDA_REQUIRE_IPC2581=1)
          ;;
        dfm)
          # The test fails without it: only the devcontainer's KiCad makes it.
          ls -l target/dfm-corpus/lpddr4-test-board || true
          require=(RYUDFM_REQUIRE_CORPUS=1)
          ;;
        *) echo "no corpus $corpus" >&2; exit 2 ;;
      esac
      env "$switch=1" "${require[@]}" "${line[@]}" 2>&1 | tee "$out" || ok=false
      missed=$(judge "$out") || ok=false
      rm -f "$out"
      if $ok; then passed+="  $crate $target"$'\n'; else failed+="  $crate $target"$'\n'"$missed"$'\n'; fi
    done 3<<<"$list"
    printf '== passed:\n%s' "$passed"
    if [ -n "$failed" ]; then
      printf '== FAILED:\n%s' "$failed"
      last="release bars $product ($where) at $(git rev-parse HEAD) — FAIL"
      printf '%s\n\n<pre>\n%s</pre>\n' "$last" "$failed" >> "$summary"
      echo "$last"
      exit 1
    fi
    last="release bars $product ($where) at $(git rev-parse HEAD) — PASS"
    echo "$last" | tee -a "$summary"
    ;;
  *) echo "list, run or judge, not $cmd" >&2; exit 2 ;;
esac
