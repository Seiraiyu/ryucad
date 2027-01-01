#!/bin/bash
# pre138.sh: fetch pre.1, then every untimed check side by side
cd /home/stonelyd/rel13p7; sh run/fetch.sh v0.13.8-pre.1 || { echo "PRE138 FETCH FAILED"; exit 1; }
mkdir -p out138; bash run/all138.sh > out138/all.txt 2>&1 & bash run/more138.sh; wait; grep -E "^(BAD|DIFFERS|check exit|.* exit [1-9])" out138/all.txt; tail -3 out138/all.txt; uptime; echo "PRE138 over"
