#!/usr/bin/env bash
# own-processes.sh ends a folder's processes and no others, and its guard ends
# them past its limit.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
[ "$(uname -s)" = Linux ] || { echo "own-processes.sh is Linux only: nothing to test"; exit 0; }
t=$(mktemp -d); guard=
trap '[ -z "$guard" ] || kill "$guard" 2>/dev/null || true; bash "$here/own-processes.sh" end "$t" >/dev/null; rm -rf "$t"' EXIT
mkdir "$t/mine" "$t/other"
mkfifo "$t/never"
# A shell, not `sleep`: where the core tools are one program, a copy of it
# under another name does nothing.
for d in mine other; do cp "$(command -v bash)" "$t/$d/stand-in"; done
# shellcheck disable=SC2016
wait_for_ever() { exec "$t/$1/stand-in" -c 'read -r _ <>"$1"' _ "$t/never"; }
alive() { kill -0 "$1" 2>/dev/null; }
fail() { echo "FAILED: $1"; exit 1; }

wait_for_ever mine & a=$!
wait_for_ever other & b=$!
sleep 0.5
if ! alive $a || ! alive $b; then fail "the stand-ins did not start"; fi
rm "$t/mine/stand-in" # a program built again while its daemon runs
bash "$here/own-processes.sh" end "$t/mine"
! alive $a || fail "a process of the folder is still running"
alive $b || fail "another folder's process was ended"

bash "$here/own-processes.sh" guard "$t/other" 1000 & guard=$!
sleep 3
alive $b || fail "the guard ended a process within its limit"
kill $guard
bash "$here/own-processes.sh" guard "$t/other" 0 & guard=$!
for _ in $(seq 30); do
  alive $b || break
  sleep 1
done
! alive $b || fail "the guard let a process past its limit"
echo "own-processes.sh: ok"
