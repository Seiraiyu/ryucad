import glob
from collections import Counter
c=Counter(); us=[]; odd=[]
for f in glob.glob('/tmp/s2344/outl-*.log'):
    for l in open(f):
        if not l.startswith('OUTL'): continue
        p=l.split(); n=int(p[2]); us.append(int(p[3])); st=p[4]; c[(p[1],st,'flagged' if n else 'clean')]+=1
        if (st in('CROSSED','NOMASS'))!=bool(n): odd.append(l.strip()[:230])
for k,v in sorted(c.items()): print(v,k)
us=us or [0]; us.sort(); print(len(us),len(odd)); print("\n".join(o for o in odd if "WRONG" not in o)[:1500])
