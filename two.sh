#!/bin/bash
# Two daemons of one project, the first's runtime folder deleted under it.
# usage: two.sh <product> <binary>
set -u
N=$1; X=$2; V=$(echo $N | tr a-z A-Z)_RUNTIME_DIR; W=$(mktemp -d); export $V=$W/rt
mkdir $W/p; cd $W/p; git init -q; $X init >/dev/null || $X init --unit mm || exit 2
$X --version
s() { ls $W/rt/*.sock 2>/dev/null | wc -l | tr -d ' '; }
$X daemon run --idle-timeout 15 2>$W/one & A=$!
sleep 3; echo "first daemon $A, sockets $(s)"
rm -rf $W/rt
t=$(date +%s%N); $X daemon run --idle-timeout 90 2>$W/two & B=$!
for i in $(seq 200); do $X daemon status 2>/dev/null | grep -q '"running":true' && break; sleep 0.05; done
echo "second daemon $B answers after $(( ($(date +%s%N)-t)/1000000 )) ms, first alive $(kill -0 $A 2>/dev/null && echo yes || echo no), sockets $(s)"
wait $A; echo "first ended: $(tail -1 $W/one)"
echo "RESULT $N: second alive $(kill -0 $B 2>/dev/null && echo yes || echo no), sockets left $(s)"
$X daemon status
kill $B
