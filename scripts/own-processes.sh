#!/usr/bin/env bash
# The processes whose program lives under a folder: a job's own tests and the
# daemons they start, never another job's on a shared runner. Linux only (it
# reads /proc); elsewhere it does nothing.
#
#   own-processes.sh end <folder>           ends them, by force after 5 seconds
#   own-processes.sh guard <folder> <MiB>   watches until killed, and ends them
#                                           once together they hold more
set -u
cmd=${1:?end or guard} dir=$(cd "${2:?a folder}" && pwd -P)
[ "$(uname -s)" = Linux ] || exit 0

own() {
  local p exe
  for p in /proc/[0-9]*; do
    exe=$(readlink "$p/exe" 2>/dev/null) || continue
    case "$exe" in "$dir"/*) echo "${p#/proc/}" ;; esac
  done
}

end() { # signal
  local p
  for p in $(own); do kill "-$1" "$p" 2>/dev/null; done
}

case $cmd in
  end)
    left=$(own)
    [ -n "$left" ] || exit 0
    # shellcheck disable=SC2086
    echo "ending $(echo $left | wc -w) processes left under $dir:"
    for p in $left; do ps -o pid=,rss=,args= -p "$p"; done
    end TERM
    for _ in 1 2 3 4 5; do
      sleep 1
      [ -n "$(own)" ] || exit 0
    done
    end KILL
    ;;
  guard)
    limit=${3:?a limit in MiB}
    while sleep 2; do
      kib=0
      for p in $(own); do
        rss=$(awk '/^VmRSS/ { print $2 }' "/proc/$p/status" 2>/dev/null)
        kib=$((kib + ${rss:-0}))
      done
      if [ "$kib" -gt $((limit * 1024)) ]; then
        echo "== $((kib / 1024)) MiB held by this job's own processes, over $limit: ended"
        for p in $(own); do ps -o pid=,rss=,args= -p "$p"; done
        end KILL
      fi
    done
    ;;
  *) echo "own-processes.sh: $cmd is neither end nor guard" >&2; exit 2 ;;
esac
