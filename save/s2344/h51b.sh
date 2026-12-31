cd /tmp/scr-2353; G=""
sleep ${1:-1200}; while :; do
 q='.status+"/"+(.conclusion//"")+" ok "+([.jobs[]|select(.conclusion=="success")]|length|tostring)+" bad ["+([.jobs[]|select(.conclusion=="failure" or .conclusion=="cancelled")|.name]|join(", "))+"] waiting "+([.jobs[]|select(.status=="queued")]|length|tostring)'
 a=$(gh run view 52739808736 --json status,conclusion,jobs -q "$q"); f=$(gh run view 52739811864 --json status,conclusion,jobs -q "$q")
 r=$(gh run list -L 60 --json databaseId,headBranch,status,conclusion -q '[.[]|select((.headBranch=="cox/fix-2351-lost-corner") or ((.headBranch|startswith("v0.13.6")) and .status!="completed"))|"\(.databaseId) \(.headBranch) \(.status)/\(.conclusion)"]|join("; ")')
 date -u +%H:%M; echo "suites $a | fuzz $f | $r"
 case "$r" in *v0.13.6*) [ -z "$G" ] && echo GATE-STARTED; G=1;; esac
 case "$a|$f" in *ok*"|"*ok*) ;; *) echo "no answer"; sleep 1200; continue;; esac
 case "$a$f" in *"bad []"*"bad []"*) ;; *) echo HOSTED-BAD;; esac
 case "$a|$f" in completed*"|"completed*) echo HOSTED-ENDED; break;; esac
 sleep 1200; done
