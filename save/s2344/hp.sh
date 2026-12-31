cd /tmp/scr-2353
sleep 1300; while :; do
 q='.status+"/"+(.conclusion//"")+" ok "+([.jobs[]|select(.conclusion=="success")]|length|tostring)+" bad ["+([.jobs[]|select(.conclusion=="failure" or .conclusion=="cancelled")|.name]|join(", "))+"] waiting "+([.jobs[]|select(.status=="queued")]|length|tostring)'
 a=$(gh run view 52843008156 --json status,conclusion,jobs -q "$q"); f=$(gh run view 52843012457 --json status,conclusion,jobs -q "$q")
 c=$(gh run list -b cox/fix-2504-loose-cuts -L 1 --json headSha,status,conclusion -q '.[]|.headSha[:9]+" "+.status+"/"+.conclusion')
 date -u +%H:%M; echo "suites $a | fuzz $f | ci $c"
 case "$a|$f" in *ok*"|"*ok*) ;; *) echo "no answer"; sleep 1200; continue;; esac
 case "$a$f" in *"bad []"*"bad []"*) ;; *) echo HP-BAD;; esac
 case "$c" in *failure*) echo HP-CI-BAD;; esac
 case "$a|$f|$c" in completed*"|"*completed*"|"*completed*) echo HP-ENDED; break;; esac
 sleep 1200; done
