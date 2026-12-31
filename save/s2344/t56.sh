while pgrep -x -f "bash /tmp/s2344/n56e.sh" >/dev/null; do sleep 10; done
cd /tmp/s2344; for k in 1 2 3 4 5; do for v in A B; do ./${v}_cost --nocapture | grep TIME | sed "s/^/$v /"; done; done > t56.txt; uptime
python3 - <<'P'
import re
from collections import defaultdict
d=defaultdict(list)
for l in open('/tmp/s2344/t56.txt'):
    m=re.match(r'(\w+) TIME (.*): min (\S+) median (\S+)',l); d[m[2],m[1]].append((float(m[3]),float(m[4])))
for (c,v),x in d.items(): print(f"{c[:28]:28} {v:6} min {min(a for a,_ in x):8.2f}  medians {sorted(b for _,b in x)}")
P
echo T56-DONE
