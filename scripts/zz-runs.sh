#!/bin/bash
# Scratch (#2492). ARGS: words "<model>@<threads>@<caps,comma>"; threads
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
slow() { sort -k5,5nr "$ZZ_MADE" | head -"$1" | awk '{printf "%s ", $5} END {print ""}'; }
last=
for word in $ARGS; do
  IFS=@ read -r name threads caps <<< "$word"
  [ "$threads" != full ] || threads=$(nproc)
  if [ "$name" != "$last" ]; then
    rm -rf "$ZZ_DIR"; mkdir -p "$ZZ_DIR"
    case "$name" in
      V0.2) file="$top/target/corpus/voron/V0.2R1 Master Assembly v63.step"; [ -f "$file" ] ;;
      *) file=$name ;;
    esac
    t setup ZZ_FILE="$file"; cold; t app; bits
    last=$name
    n=$(( ($(wc -l < "$ZZ_DIR/labels.txt") + 39) / 40 )); [ "$n" -ge 16 ] || n=16
  fi
  echo "== $word threads $threads size $n $(date -u +%T) $(uptime)"
  if [ "$caps" = one ]; then
    cold; t conns:1:256 RAYON_NUM_THREADS=1; bits; echo "$name ONE slowest $(slow 12)"
    awk '{s+=$5} END {print "ONE total", s, NR}' "$ZZ_MADE"
    continue
  fi
  for r in $(seq "$RUNS"); do
    cold; t conns:1:256 RAYON_NUM_THREADS="$threads" ROUND="$r"; bits; echo "   slowest $(slow 5)"
    for c in ${caps//,/ }; do
      cold; t "conns:4:$n" RAYON_NUM_THREADS="$threads" ZZ_LANES=1 ZZ_CAP="$c" ROUND="$r"; bits; echo "   slowest $(slow 5)"
    done
  done
done
echo "== done $(date -u +%T)"
