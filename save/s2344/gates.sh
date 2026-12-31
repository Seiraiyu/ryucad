cd /tmp/scr-2353; F=""
while :; do sleep 1200
 a=$(gh run view 52693156390 --json status,conclusion -q '.status+"/"+(.conclusion//"")')
 b=$(gh run list -L 100 --json databaseId,headBranch,status,conclusion -q '[.[]|select(.headBranch=="v0.13.6-pre.1")|"\(.databaseId):\(.status)/\(.conclusion)"]|join(" ")')
 c=$(gh run view 52699011943 --json status,conclusion -q '.status+"/"+(.conclusion//"")')
 date -u +%H:%M; echo "ryueda $a | v0.13.6-pre.1 [$b] | fuzz52 $c"
 case "$c" in completed*) [ -z "$F" ] && echo "FUZZ52-ENDED $c"; F=1;; esac
 case "$a|$b" in completed*'|'*completed*) case "$b" in *in_progress*|*queued*) ;; *) echo GATES-ENDED; break;; esac;; esac
done
