sleep 1200; while :; do n=0
for r in 52873058859 52873004573 52873370942; do s=$(gh run view $r -R Seiraiyu/ryucad --json status,conclusion,jobs -q '.status+"/"+(.conclusion//"")+" ok "+([.jobs[]|select(.conclusion=="success")]|length|tostring)+" left "+([.jobs[]|select(.status!="completed")]|length|tostring)+" bad ["+([.jobs[]|select(.conclusion=="failure")|.name]|join(", "))+"]"'); echo "$(date -u +%H:%M) $r $s"; case "$s" in completed*) n=$((n+1));; esac; case "$s" in *"bad []"*) ;; *) echo "HQ-BAD $r $s";; esac; done
[ $n = 3 ] && { echo HQ-ENDED; sleep 3; break; }; sleep 1200; done
