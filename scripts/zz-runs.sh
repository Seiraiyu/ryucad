#!/bin/bash
# Scratch (#2492). ARGS: words "<model>@<threads>@<caps,comma>[@<connections,comma>]"; threads
# "full" is the machine's. A model met again keeps its project. "one" as
# caps: a single run on one thread, each body's time printed.
set -eo pipefail
top=$PWD
cd crates/ryucad-app
t() {
  mode=$1; shift
  env "$@" ZZ_MODE="$mode" "$ZZ_BIN" --ignored --nocapture --exact zz_real > "$top/target/zz-out.txt" 2>&1 || { tail -c 6000 "$top/target/zz-out.txt"; exit 1; }
  grep -E '^(RESULT|SETUP|LEVELS)' "$top/target/zz-out.txt" | awk -v p="$name ${*##*/} | " '{print p $0}'
}
cold() { rm -rf "$ZZ_DIR/cache/v1/meshes"; : > "$ZZ_MADE"; }
bits() { echo "$name BITS $(cd "$ZZ_DIR/cache/v1/meshes"; find . -type f | sort | xargs sha256sum | sha256sum | cut -c1-16) $(find "$ZZ_DIR/cache/v1/meshes" -type f | wc -l)"; }
slow() { sort -k5,5nr "$ZZ_MADE" | awk -v n="$1" 'NR <= n {printf "%s ", $5} END {print ""}'; }
# How many slow bodies ($SLOW, by hash) were being meshed at once: the mean
# from the first's start to the last's end, and the share of that time with
# each number. On main a body set aside inside another's counts too.
at_once() {
  awk 'NR == FNR {slow[$1]; next} $2 in slow {printf "%.3f 1\n%.3f -1\n", $4, $4 + $5}' "$SLOW" "$ZZ_MADE" | sort -k1,1g -k2,2n | awk '
    NR > 1 {d = $1 - last; t[n] += d; all += d; area += n * d}
    {n += $2; last = $1; if (n > top) top = n}
    END {printf "   AT ONCE slow mean %.1f most %d span %.1f |", area / all, top, all; for (k = 0; k <= top; k++) printf " %d:%.0f%%", k, 100 * t[k] / all; print ""}'
}
late() { [ "$(date +%s)" -lt "${DEADLINE:-9999999999}" ] || { echo "$name SKIPPED ($1): out of time"; return 0; }; false; }
run() { bits; echo "   slowest $(slow 5)"; at_once; }
SLOW=$ZZ_DIR-slow.txt
last=
# <model>@<threads>@<cap>@<connections>x<bodies>,...
for word in $ARGS; do
  IFS=@ read -r name threads cap conns <<< "$word"
  [ "$threads" != full ] || threads=$(nproc)
  if [ "$name" != "$last" ]; then
    late setup && continue
    rm -rf "$ZZ_DIR"; mkdir -p "$ZZ_DIR"
    case "$name" in
      V0.2) file="$top/target/corpus/voron/V0.2R1 Master Assembly v63.step"; [ -f "$file" ]; many=5 ;;
      *) file=$name; many=${name#springs:}; many=${many%%:*} ;;
    esac
    t setup ZZ_FILE="$file"; cold; t app; bits
    last=$name; : > "$SLOW"
  fi
  echo "== $word threads $threads $(date -u +%T) $(uptime)"
  for r in $(seq "$RUNS"); do
    first=1
    for k in ${conns//,/ }; do
      # A setting ending in ! is run in the first round only.
      case "$k" in *!) [ "$r" = 1 ] || continue; k=${k%!} ;; esac
      late "$k round $r" && continue
      cold; t "conns:${k%x*}:${k#*x}" RAYON_NUM_THREADS="$threads" ZZ_LANES=1 ZZ_CAP="$cap" ROUND="$r"
      [ -s "$SLOW" ] || sort -k5,5nr "$ZZ_MADE" | awk -v n="$many" 'NR <= n {print $2}' > "$SLOW"
      run
      if [ -n "$first" ]; then
        first=
        late "main round $r" && continue
        cold; t conns:1:256 RAYON_NUM_THREADS="$threads" ROUND="$r"; run
      fi
    done
  done
done
echo "== done $(date -u +%T)"
