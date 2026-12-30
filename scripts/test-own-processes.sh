#!/usr/bin/env bash
# own-processes.sh ends a folder's processes and no others, and its guard ends
# them past its limit.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
[ "$(uname -s)" = Linux ] || { echo "own-processes.sh is Linux only: nothing to test"; exit 0; }
t=$(mktemp -d); guard=
trap '[ -z "$guard" ] || kill "$guard" 2>/dev/null || true; bash "$here/own-processes.sh" end "$t" >/dev/null; rm -rf "$t"' EXIT
mkdir "$t/mine" "$t/other"
for d in mine other; do cp "$(command -v sleep)" "$t/$d/stand-in"; done
alive() { kill -0 "$1" 2>/dev/null; }
fail() { echo "FAILED: $1"; exit 1; }

"$t/mine/stand-in" 300 & a=$!
"$t/other/stand-in" 300 & b=$!
sleep 0.2
rm "$t/mine/stand-in" # a program built again while its daemon runs
bash "$here/own-processes.sh" end "$t/mine"
! alive $a || fail "a process of the folder is still running"
alive $b || fail "another folder's process was ended"

bash "$here/own-processes.sh" guard "$t/other" 1000 & guard=$!
sleep 3
alive $b || fail "the guard ended a process within its limit"
kill $guard
bash "$here/own-processes.sh" guard "$t/other" 0 & guard=$!
sleep 3
! alive $b || fail "the guard let a process past its limit"
echo "own-processes.sh: ok"
