import sys
from collections import Counter,defaultdict
def load(f):
    d={}
    for l in open(f):
        if l.startswith('LIST'):
            p=l.split(); d[(p[1],p[-1])]=' '.join(p[2:-1]).replace(' {','')
    return d
a,b=load(sys.argv[1]),load(sys.argv[2]); c=Counter(); ex=defaultdict(list)
for k in set(a)|set(b):
    v=(k[0],a.get(k,'right'),b.get(k,'right')); 
    if v[1]!=v[2]: c[v]+=1; ex[v].append(k[1])
for v,n in sorted(c.items()): print(n,v,sorted(ex[v])[:4])
