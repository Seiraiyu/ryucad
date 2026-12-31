# every 4 minutes: the aimed results so far, onto scratch/compare-sets
. /tmp/s2344/env.sh; cd /tmp/scr-2353
while :; do D=0; pgrep -f aim13r.sh >/dev/null || D=1; cp -r /tmp/s2344/j2/a13/. save/a13/; git add save; git commit -qm "Scratch: aimed results so far" && git push -q origin scratch/compare-sets 2>&1 | grep -i "error\|reject"; [ $D = 1 ] && break; sleep 240; done; git status -sb | head -1; echo SAVER-DONE; sleep 2
