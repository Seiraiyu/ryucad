# waits for the seam and many-tools probe, then the wide probe on the new build, then the swallowed grazes
while [ -z "$(pgrep -x xargs)" ] && ! ls /tmp/rv2504/o/new-many-tor.log >/dev/null 2>&1; do sleep 2; done
while pgrep -x rvb-main >/dev/null || pgrep -x rvb-new >/dev/null || ! [ -f /tmp/rv2504/o/new-many-tor.log ]; do sleep 2; done
bash /tmp/rv2504/run.sh new; echo "W04 ENDED"; bash /tmp/rv2504/b3.sh
