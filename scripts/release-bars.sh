#!/usr/bin/env bash
# A product's speed tests at their real limits, from scripts/release-bars.txt,
# which says how to start them all with one command. bars.yml runs this.
#
#   release-bars.sh list <product> [<where>]   prints the product's rows
#   release-bars.sh run <product> <where>      runs them all, one test at a
#                                              time, and fails if any failed
set -euo pipefail
cd "$(dirname "$0")/.."
cmd=${1:?list or run} product=${2:?a product} where=${3:-}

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
          sh scripts/fetch-dfm-corpus.sh || ok=false
          require=(RYUDFM_REQUIRE_CORPUS=1)
          ;;
        *) echo "no corpus $corpus" >&2; exit 2 ;;
      esac
      env "$switch=1" "${require[@]}" "${line[@]}" 2>&1 | tee "$out" || ok=false
      # A name that matches nothing passes with no test run.
      grep -qE '^test result: ok\. [1-9]' "$out" || ok=false
      rm -f "$out"
      if $ok; then passed+="  $crate $target"$'\n'; else failed+="  $crate $target"$'\n'; fi
    done 3<<<"$list"
    printf '== passed:\n%s' "$passed"
    if [ -n "$failed" ]; then
      printf '== FAILED:\n%s' "$failed"
      exit 1
    fi
    echo "release bars $product ($where) at $(git rev-parse HEAD) — PASS"
    ;;
  *) echo "list or run, not $cmd" >&2; exit 2 ;;
esac
