# Scratch (#2824): the daemon's and the machine's state every 5 s, and the
# daemon's stacks when the test marks that an answer is late.
mark=$1
while :; do
  d=$(pgrep -x ryucad | head -1)
  if [ -n "$d" ]; then
    echo "W $(date +%T) load $(cut -d' ' -f1 /proc/loadavg) $(free -m | awk '/Mem/{printf "avail %s", $7} /Swap/{printf " swap %s", $3}') daemon rss $(awk '/VmRSS/{print int($2/1024)}' /proc/$d/status) cpu $(awk '{print ($14+$15)/100}' /proc/$d/stat) states $(cat /proc/$d/task/*/stat 2>/dev/null | sed 's/.*) //' | cut -c1 | sort | uniq -c | tr -s ' \n' ' ') psi $(awk '/some/{print $2}' /proc/pressure/memory) $(awk '/some/{print $2}' /proc/pressure/io)"
    if [ -e "$mark" ]; then
      rm -f "$mark"; echo "STACKS $(date +%T)"
      sudo timeout 60 gdb -p "$d" -batch -ex "set print frame-arguments none" -ex "thread apply all bt 25" 2>/dev/null | grep -E '^(Thread|#)' | cut -c1-170
      echo "STACKS END"
    fi
  fi
  sleep 5
done
