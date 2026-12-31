#!/bin/bash
# usage: e2eg.sh TAG RUN... — every 15 minutes: the given runs, then the e2e run GitHub starts for TAG's release; wakes when all ended, or on the first failure
R=repos/Seiraiyu/ryucad; T=$1; shift
while :; do
  o=; d=1
  a=$(gh api "$R/actions/workflows/e2e.yml/runs?event=workflow_run&per_page=5" --jq '.workflow_runs[]|select(.created_at>"'$SINCE'")|.id' | tail -1)
  for r in "$@" ${a:-none}; do
    if [ $r = none ]; then s=notstarted; else s=$(gh api $R/actions/runs/$r --jq '.status+"/"+(.conclusion//"-")'); fi
    o="$o $r=$s"; case $s in completed/success) ;; completed/*) echo "E2E-WAKE failed$o"; exit;; *) d=0;; esac
  done
  echo "$(date -u +%H:%MZ)$o"; [ $d = 1 ] && { echo "E2E-WAKE all green$o"; exit; }
  sleep 900
done
