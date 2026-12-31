#!/bin/bash
# usage: up43.sh NEW — a board the published 0.4.2 imported, before and after NEW's import update
cd $HOME/rv2266-mine; N=$1; O=$(ls -d $PWD/rel/0.4.2/*/ryueda); W=$PWD/up43/run; rm -rf ${W:?}; mkdir -p $W; cd $W; export RYUEDA_NO_DAEMON=1
$O init >/dev/null; $O import design ../plane.xml >/dev/null
show() { jq -c 'select(.at==[7620000,7620000])|[.from,.to,.drill_nm]' boards/*/vias/*.json | sort | tr '\n' ' '; echo; echo "preset $(grep -ohE '"blind_vias": ?[a-z]+' presets/*.json) roles $(grep -ohE '"role": ?"[a-z]+"' boards/*/board.json | sort | uniq -c | tr '\n' ' ')"; }
z() { "$1" board impedance --calc --layer top --width 0.2mm | jq -c '[.result.references,.result.single.impedance_mohm]'; }
d() { "$1" board drc 2>&1 | jq -c '(.result//.error.details.report)|[.errors,([.findings[].code]|sort)]'; }
echo "before"; show; z $N; d $N; echo "update $($N import update plane | jq -c .ok)"; echo "after"; show; z $N; d $N; $N import check plane | jq -c .ok; echo "0.4.2 opens it: $($O check | jq -c .ok)"
