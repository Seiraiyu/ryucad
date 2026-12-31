#!/bin/sh
# watches run $1 every 25 minutes: says each newly failed job, and when the run ends
seen=" "
while :; do
 f=$(gh run view "$1" -R Seiraiyu/ryucad --json status,conclusion,jobs --jq '(.status+" "+.conclusion+" done "+([.jobs[]|select(.status=="completed")]|length|tostring)+"/"+(.jobs|length|tostring)),(.jobs[]|select(.conclusion=="failure" or .conclusion=="cancelled" or .conclusion=="timed_out")|"\(.databaseId) \(.conclusion) \(.name)")' </dev/null) || f="unread"
 s=$(echo "$f" | head -1); echo "$(date -u +%H:%M) $s"
 echo "$f" | tail -n +2 | while read -r id rest; do case "$seen" in *" $id "*) ;; *) echo "JOB-RED $id $rest";; esac; done
 seen=" $(echo "$f" | tail -n +2 | cut -d' ' -f1 | tr '\n' ' ') "
 case "$s" in completed*) echo "RUN-DONE $s"; exit;; esac
 sleep 1500
done
