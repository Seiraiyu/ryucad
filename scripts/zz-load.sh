#!/bin/bash
# Scratch (#2492). ARGS: words "<model>@<cpus, or full>@<mode,mode…>@<rounds>".
# Main and the change in turn, each round starting with the other.
set -eo pipefail
top=$PWD
gcc -shared -fPIC -O2 -o "$top/target/zzsync.so" zz/sync.c -ldl
t() { # build mode
  rm -f "$top/target/zz-sync.txt"; local pre=; case " $* " in *ZZ_MODE=after*) pre="LD_PRELOAD=$top/target/zzsync.so ZZ_SYNCLOG=$top/target/zz-sync.txt" ;; esac
  local b=$1; shift
  local bin=$top/target/release tree=$top
  local w= c=; IFS=: read -r b w c <<< "$b"
  [ "$b" = main ] || { bin=$top/target/new/target/release; tree=$top/target/new; }
  local exe; exe=$(find "$bin/deps" -name 'zz_load-*' -type f -perm -u+x ! -name '*.*')
  # shellcheck disable=SC2086
  (cd "$tree/crates/ryucad-app" && env ZZ_WRITES=${RUNS:-40} RYUCAD_TEST_PREBUILT=1 $pre ${w:+ZZ_WIDTH=$w} ${c:+ZZ_CONN=$c} "$@" $pin $wrap "$exe" --ignored --nocapture --exact zz_load) > "$top/target/zz-out.txt" 2>&1 || { tail -c 5000 "$top/target/zz-out.txt"; exit 1; }
  grep -E '^(RESULT|SETUP)' "$top/target/zz-out.txt" | sed "s/^/$name cpus $cpus $b${w:+:$w:$c} /"
}
bits() { echo "$name $1 BITS $(cd "$ZZ_DIR/cache/v1/meshes"; find . -type f -exec sh -c 'for f; do tail -c +88 "$f" | sha256sum; done' _ {} + | sort | sha256sum | cut -c1-16) $(find "$ZZ_DIR/cache/v1/meshes" -type f | wc -l)"; }
last=
for word in $ARGS; do
  IFS=@ read -r name cpus modes rounds builds <<< "$word"
  builds=${builds:-main,new}; builds=${builds//,/ }
  pin=; wrap=; [ "$cpus" = full ] || pin="taskset -c 0-$((cpus - 1))"
  if [ "$name" != "$last" ]; then
    rm -rf "$ZZ_DIR"; mkdir -p "$ZZ_DIR"; last=$name
    case "$name" in V0.2) file="$top/target/corpus/voron/V0.2R1 Master Assembly v63.step" ;; *) file=$name ;; esac
    repo=${name#*+}; file=${file%+*}; save=$pin; pin=; t main ZZ_REPO="$repo" ZZ_MODE=setup ZZ_FILE="$file"; t new ZZ_MODE=warm; pin=$save
  fi
  echo "== $word $(date -u +%T) $(uptime)"
  for r in $(seq "$rounds"); do
    for m in ${modes//,/ }; do
      order=$builds; [ $((r % 2)) = 1 ] || order=$(printf "%s\n" $builds | tac | tr "\n" " ")
      for b in $order; do
        [ "$(date +%s)" -lt "${DEADLINE:-9999999999}" ] || { echo "$name $m $b round $r SKIPPED: out of time"; continue; }
        # `reopen`: the model with every mesh in the cache.
        [ "$m" = reopen ] || rm -rf "$ZZ_DIR/cache/v1/meshes"
        wrap=; [ "$m" != window ] || wrap="xvfb-run -a"
        t "$b" ZZ_MODE="${m/reopen/model}"
        [ "$r" != 1 ] || bits "$b $m"
      done
    done
  done
done
