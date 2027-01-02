#!/usr/bin/env bash
# A product's speed tests at their real limits, from scripts/release-bars.txt,
# which says how to start them all with one command. bars.yml runs this.
#
#   release-bars.sh list <product> [<where>]   prints the product's rows
#   release-bars.sh run <product> <where>      runs them all, one test at a
#                                              time, and fails if any failed
#   release-bars.sh judge <log> [<tests> [<named elsewhere>]]
#                                              prints what a strict run missed,
#                                              with its figures, and fails if
#                                              it missed anything or left any
#                                              test unjudged: one of <tests>
#                                              that didn't run, one ignored
#                                              that no other row names, or one
#                                              that skipped itself
set -euo pipefail
cd "$(dirname "$0")/.."
cmd=${1:?list, run or judge} product=${2:?a product, or a log} where=${3:-}

# What a run's log says it missed. A test may print a miss and pass, as
# ryueda's do for times once accepted, or say it judged nothing, or
# skip itself where a file is missing: here all fail, the first marked as
# missed before, with its issues. A miss that is accepted for a release is
# named in its notes, never in this script or its list.
judge() {
  local missed
  # The failed tests are named at the end, so the log is read twice; the
  # tests that expect a panic print one too, and aren't misses.
  missed=$(awk -v tests="${2:-}" -v elsewhere="${3:-}" '
    BEGIN {
      k = split(tests, t, " ")
      for (i = 1; i <= k; i++) if (t[i] !~ /^--/) wanted[t[i]] = 1
      k = split(elsewhere, t, " ")
      for (i = 1; i <= k; i++) excused[t[i]] = 1
    }
    NR == FNR {
      if (/^failures:$/) names = 1
      else if (names && /^    [^ ]+$/) failed[$1] = 1
      next
    }
    # `test a::name ... `, then what it printed, or `ignored, the reason`.
    /^test [^ ]+ \.\.\. / {
      name = $2
      sub(/.*::/, "", name)
      if ($4 ~ /^ignored,?$/) {
        if (!(name in excused)) print "  NOT JUDGED: " $2 " is ignored"
        next
      }
      ran[name] = 1
    }
    /unmet, accepted/ {
      line = $0
      sub(/.*unmet, accepted[^:]*: /, "", line)
      print "  missed before too: " line
      next
    }
    # Not a count, as "12 compared, 3 skipped".
    /the bar isn.t judged|(^|[^[:alnum:]_])([Ss]kipped|not fetched|isn.t fetched)([^[:alnum:]_]|$)/ && !/[0-9]+ skipped/ {
      print "  NOT JUDGED: " $0
      next
    }
    /panicked at/ {
      split($0, quoted, "\047")
      n = (quoted[2] in failed) ? 2 : 0
      if (n) print "  NEW: " quoted[2]
      next
    }
    n > 0 { n--; if ($0 !~ /^note:/ && $0 != "") print "    " $0 }
    END { for (w in wanted) if (!(w in ran)) print "  NOT JUDGED: " w " did not run" }' "$1" "$1")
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
  judge "$product" "$where" "${4:-}"
  exit
fi

rows() {
  awk -F'|' -v p="$product" -v w="$1" '
    /^#/ || NF == 0 { next }
    { for (i = 1; i <= NF; i++) gsub(/^ +| +$/, "", $i) }
    NF != 9 { print "release-bars.txt:" NR ": not nine columns" > "/dev/stderr"; exit 1 }
    $1 == p && (w == "" || $2 == w) {
      print $1 "|" $2 "|" $3 "|" $4 "|" $5 "|" $6 "|" $7 "|" $8 "|" $9
    }' scripts/release-bars.txt
}

# Waits until the machine has finished what it was doing, a build above all:
# v0.13.8's scale_bar was timed from a load of 39. It gives up after five
# minutes, as the load may be someone else's, and fails, `load` what it was.
settle() {
  [ -r /proc/loadavg ] || return 0
  local calm=$(($(nproc) / 4))
  [ "$calm" -ge 2 ] || calm=2
  for _ in $(seq 60); do
    read -r load _ < /proc/loadavg
    [ "${load%.*}" -ge "$calm" ] || return 0
    sleep 5
  done
  echo "the load is still $load after five minutes"
  return 1
}

# What this machine is doing, for a time nobody can explain. In a container
# the load average may be the whole host's: the cgroup's own figures say
# whether this job was short of CPU or waited on the disk. Programs by name
# alone, never their arguments.
machine() {
  [ -r /proc/loadavg ] || return 0
  echo "-- machine $1: load $(cut -d' ' -f1-4 /proc/loadavg)"
  local f
  for f in cpu.pressure io.pressure memory.pressure; do
    [ ! -r "/sys/fs/cgroup/$f" ] || sed "s/^/   $f /" "/sys/fs/cgroup/$f"
  done
  [ ! -r /sys/fs/cgroup/cpu.stat ] ||
    awk '/usage_usec|nr_throttled|throttled_usec/ { printf "   %s %s", $1, $2 } END { print "" }' /sys/fs/cgroup/cpu.stat
  ps -eo stat= 2>/dev/null | awk '/^R/ { r++ } /^D/ { d++ } END { printf "   processes running %d, waiting on the disk %d\n", r, d }'
  top -b -n 2 -d 1 -w 200 2>/dev/null | awk '
    /^ *PID/ { pass++; next }
    pass == 2 && n < 10 && NF { n++; printf "   %s%% cpu %s%% mem %s %s\n", $9, $10, $8, $12 }' || true
}

# The tests the other rows of this row's target name, `hand` ones too.
elsewhere() {
  awk -F'|' -v c="$1" -v t="$2" -v mine="$3" '
    !/^#/ && $3 == c && $4 == t && $8 != mine { printf "%s ", $8 }' scripts/release-bars.txt
}

list=$(rows "$where")
[ -n "$list" ] || { echo "release-bars.txt has no such rows: $product $where" >&2; exit 2; }
case $cmd in
  list) echo "$list" ;;
  run)
    : "${where:?bars or devcontainer}"
    passed="" failed="" busy=""
    summary=${GITHUB_STEP_SUMMARY:-/dev/null}
    # A test whose files are missing fails, not skips.
    export RYUCAD_REQUIRE_CORPUS=1 RYUSTEP_REQUIRE_KICAD=1 RYUSTEP_REQUIRE_VORON=1
    export RYUEDA_REQUIRE_ALTIUM=1 RYUEDA_REQUIRE_EDIF=1 RYUEDA_REQUIRE_IPC2581=1
    export RYUEDA_REQUIRE_GERBV=1 RYUEDA_REQUIRE_KICAD=1 RYUEDA_REQUIRE_KICAD_CLI=1
    export RYUDFM_REQUIRE_CORPUS=1
    # What the quiet runner leaves to a person: the last line names it.
    left=""
    if [ "$where" = bars ]; then
      left=$(rows hand | awk -F'|' '
        { printf "%s%s %s%s", (NR > 1 ? ", " : "; not run, by hand: "), $3, $4, ($8 == "" ? "" : " (" $8 ")") }')
    fi
    while IFS='|' read -r _ _ crate target switch features corpus args _ <&3; do
      line=(cargo test -p "$crate" --release --test "$target")
      [ -z "$features" ] || line+=(--features "$features")
      build=("${line[@]}" --no-run)
      # The arguments are words: names of tests, `--ignored`.
      # shellcheck disable=SC2206
      line+=(-- --nocapture --test-threads=1 $args)
      out=$(mktemp)
      ok=true
      for c in $corpus; do
        case $c in
          import) sh scripts/fetch-import-corpus.sh --no-kicad || ok=false ;;
          kicad)
            for l in symbols footprints packages3D; do
              sh scripts/fetch-kicad.sh target/kicad "kicad-$l-9.0.9" || ok=false
            done
            ;;
          kicad-3d) sh scripts/fetch-kicad.sh target/kicad kicad-packages3D-9.0.9 || ok=false ;;
          step) sh scripts/fetch-corpus.sh || ok=false ;;
          dfm) ls -l target/dfm-corpus/lpddr4-test-board || ok=false ;;
          *) echo "no corpus $c" >&2; exit 2 ;;
        esac
      done
      # Everything is built before the clock starts, the program these tests
      # build for themselves too.
      "${build[@]}" || ok=false
      case $crate in
        ryucad-app | ryueda) cargo build --release -p ryucad --bin ryucad || ok=false ;;
      esac
      settle || busy+="${busy:+, }$crate $target ($load)"
      echo "== $crate $target ($switch=1): $(uptime 2>/dev/null || date)"
      machine before
      env "$switch=1" "${line[@]}" 2>&1 | tee "$out" || ok=false
      machine after
      missed=$(judge "$out" "$args" "$(elsewhere "$crate" "$target" "$args")") || ok=false
      rm -f "$out"
      if $ok; then passed+="  $crate $target"$'\n'; else failed+="  $crate $target"$'\n'"$missed"$'\n'; fi
    done 3<<<"$list"
    [ -z "$busy" ] || left="; timed under load: $busy$left"
    printf '== passed:\n%s' "$passed"
    if [ -n "$failed" ]; then
      printf '== FAILED:\n%s' "$failed"
      last="release bars $product ($where) at $(git rev-parse HEAD) — FAIL$left"
      printf '%s\n\n<pre>\n%s</pre>\n' "$last" "$failed" >> "$summary"
      echo "$last"
      exit 1
    fi
    last="release bars $product ($where) at $(git rev-parse HEAD) — PASS$left"
    echo "$last" | tee -a "$summary"
    ;;
  *) echo "list, run or judge, not $cmd" >&2; exit 2 ;;
esac
