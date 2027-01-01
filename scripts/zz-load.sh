#!/bin/bash
# Scratch (#2492). ARGS: words "<model>@<cpus, or full>@<mode,mode…>@<rounds>".
# Main and the change in turn, each round starting with the other.
set -eo pipefail
top=$PWD
t() { # build mode
  local b=$1; shift
  local bin=$top/target/release tree=$top
  local w= c=; IFS=: read -r b w c <<< "$b"
  [ "$b" = main ] || { bin=$top/target/new/target/release; tree=$top/target/new; }
  local exe; exe=$(find "$bin/deps" -name 'zz_load-*' -type f -perm -u+x ! -name '*.*')
  # shellcheck disable=SC2086
  (cd "$tree/crates/ryucad-app" && env RYUCAD_TEST_PREBUILT=1 ${w:+ZZ_WIDTH=$w} ${c:+ZZ_CONN=$c} "$@" $pin $wrap "$exe" --ignored --nocapture --exact zz_load) > "$top/target/zz-out.txt" 2>&1 || { tail -c 5000 "$top/target/zz-out.txt"; exit 1; }
  grep -E '^(RESULT|SETUP)' "$top/target/zz-out.txt" | sed "s/^/$name cpus $cpus $b${w:+:$w:$c} /"
}
bits() { echo "$name $1 BITS $(cd "$ZZ_DIR/cache/v1/meshes"; find . -type f -exec sh -c 'for f; do tail -c +88 "$f" | sha256sum; done' _ {} + | sort | sha256sum | cut -c1-16) $(find "$ZZ_DIR/cache/v1/meshes" -type f | wc -l)"; }
last=
for word in $ARGS; do
  [ "$word" != PERF ] || { ALL=1; continue; }
  IFS=@ read -r name cpus modes rounds builds <<< "$word"
  builds=${builds:-main,new}; builds=${builds//,/ }
  pin=; wrap=; [ "$cpus" = full ] || pin="taskset -c 0-$((cpus - 1))"
  if [ "$name" != "$last" ]; then
    rm -rf "$ZZ_DIR"; mkdir -p "$ZZ_DIR"; last=$name
    case "$name" in V0.2) file="$top/target/corpus/voron/V0.2R1 Master Assembly v63.step" ;; *) file=$name ;; esac
    save=$pin; pin=; t main ZZ_MODE=setup ZZ_FILE="$file"; t new ZZ_MODE=warm; pin=$save
  fi
  echo "== $word $(date -u +%T) $(uptime)"
  for r in $(seq "$rounds"); do
    for m in ${modes//,/ }; do
      order=$builds; [ $((r % 2)) = 1 ] || order=$(printf "%s\n" $builds | tac | tr "\n" " ")
      for b in $order; do
        [ "$(date +%s)" -lt "${DEADLINE:-9999999999}" ] || { echo "$name $m $b round $r SKIPPED: out of time"; continue; }
        # `reopen`: the model with every mesh in the cache.
        case $m in reopen|after*) ;; *) rm -rf "$ZZ_DIR/cache/v1/meshes" ;; esac
        wrap=; export ZZ_MADE=$ZZ_DIR/made ZZ_DRAW= ZZ_TRACE=$ZZ_DIR/trace ZZ_AGENT=$ZZ_DIR/agent; rm -f "$ZZ_MADE" "$ZZ_MADE.sent" "$ZZ_TRACE" "$ZZ_AGENT"
        case $m in window*) wrap="${XVFB-xvfb-run -a}"; ZZ_DRAW=${m#window} ;; esac
        [ "$m" != looks ] || wrap="${PERF:+sudo -E $PERF record -q -g --call-graph fp -F 299 -o $top/target/perf.data}"
        rec=
        if [ -n "${ALL-}" ] && [ -n "$PERF" ]; then
          f=$top/target/perf-$m-$b.data
          sudo "$PERF" record -q -a -g --call-graph fp -e cpu-clock -F 199 -o "$f" sleep 900 & rec=1; sleep 1
        fi
        python3 "$top/scripts/zz/probe.py" "$ZZ_DIR/probe-file" "$ZZ_DIR/probe" & probe=$!
        t "$b" ZZ_MODE="${m/reopen/model}"
        kill $probe; wait $probe 2>/dev/null || true
        [ ! -f "$ZZ_AGENT" ] || python3 "$top/scripts/zz/trace.py" "$ZZ_TRACE" "$ZZ_AGENT" "$m $b $r" "$ZZ_DIR/probe"
        if [ -n "$rec" ]; then
          sudo pkill -INT -x sleep || true; wait || true
          for how in "--no-children --percent-limit 0.4" "--children --percent-limit 1.5"; do
            echo "== PERF $m $b $how"
            # shellcheck disable=SC2086
            sudo "$PERF" report -i "$f" $how --sort dso,symbol -g none --stdio -n --dsos ryucad,[kernel.kallsyms] 2>/dev/null | grep -v '^#' | grep . | cut -c1-230 | head -90
          done
          echo "== PERF comms"; sudo "$PERF" report -i "$f" --no-children --sort comm,dso -g none --stdio -n --percent-limit 0.5 2>/dev/null | grep -v '^#' | grep . | head -20
          sudo rm -f "$f"
        fi
        [ "$r" != 1 ] || bits "$b $m"
      done
    done
  done
done

if [ -f "$top/target/perf.data" ]; then
  sudo "$PERF" report -i "$top/target/perf.data" --no-children --percent-limit 0.7 -g none --stdio 2>/dev/null | grep -v '^#' | head -60
  echo "== with callers"
  sudo "$PERF" report -i "$top/target/perf.data" --children --percent-limit 2 -g none --stdio 2>/dev/null | grep -v '^#' | grep ryucad | head -70
fi
