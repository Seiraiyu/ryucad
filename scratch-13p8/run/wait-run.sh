#!/bin/bash
# wait-run.sh <run id>: reads a run every 20 minutes, prints a line, and RUN-END when it completes or a job fails
while true; do sleep 1200; o=$(gh run view $1 -R Seiraiyu/ryucad --json status,conclusion,jobs --jq '.status+" "+(.conclusion//"")+" | done "+([.jobs[]|select(.status=="completed")]|length|tostring)+"/"+(.jobs|length|tostring)+" | bad: "+([.jobs[]|select(.conclusion=="failure" or .conclusion=="cancelled" or .conclusion=="timed_out")|.name]|join(", "))' 2>&1)
echo "$(date -u +%H:%M)Z $o"; case "$o" in completed*) echo "RUN-END $1"; exit;; *"bad: "?*) echo "RUN-END job failed"; exit;; esac; done
