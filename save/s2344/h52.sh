cd /tmp/scr-2353; G=""
while :; do sleep 1200
 a=$(gh run view 52729102906 --json status,conclusion,jobs -q '.status+"/"+(.conclusion//"")+" ok "+([.jobs[]|select(.conclusion=="success")]|length|tostring)+" bad ["+([.jobs[]|select(.conclusion=="failure" or .conclusion=="cancelled")|.name]|join(", "))+"] waiting "+([.jobs[]|select(.status=="queued")]|length|tostring)')
 c=$(gh run view 52729061921 --json status,conclusion -q '.status+"/"+(.conclusion//"")')
 b=$(gh run list -L 60 --json databaseId,headBranch,status -q '[.[]|select((.headBranch|startswith("v0.13.6")) and .status!="completed")|"\(.databaseId) \(.headBranch) \(.status)"]|join("; ")')
 date -u +%H:%M; echo "hosted $a | ci $c | gate [$b]"
 [ -n "$b" ] && [ -z "$G" ] && { echo GATE-STARTED; G=1; }
 case "$a" in *"bad []"*) ;; *) echo HOSTED-BAD;; esac
 case "$a $c" in completed*" completed"*) echo HOSTED-ENDED; break;; esac
done
