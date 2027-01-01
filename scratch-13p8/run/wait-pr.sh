#!/bin/bash
# wait-pr.sh <pr>: reads a PR's checks every 15 minutes; CI-END when none is pending, or as soon as one fails
while true; do sleep 900; o=$(gh pr view $1 -R Seiraiyu/ryucad --json headRefOid,statusCheckRollup --jq '(.headRefOid[0:9])+" pending "+([.statusCheckRollup[]|select((.status//"COMPLETED")!="COMPLETED" or .state=="PENDING")]|length|tostring)+" of "+(.statusCheckRollup|length|tostring)+" | bad: "+([.statusCheckRollup[]|select(.conclusion=="FAILURE" or .conclusion=="CANCELLED" or .conclusion=="TIMED_OUT" or .state=="FAILURE")|.name]|join(", "))' 2>&1)
echo "$(date -u +%H:%M)Z $o"; case "$o" in *"pending 0 of 0"*) ;; *" pending 0 of "*) echo "CI-END $1"; exit;; *"bad: "?*) echo "CI-END a check failed"; exit;; esac; done
