import glob,sys
from collections import Counter,defaultdict
P=sys.argv[3] if len(sys.argv)>3 else 'graze'
def L(v):
    r,k,inp={}, set(), {}
    for f in glob.glob(f'/tmp/s2344/rvl-{v}-{P}-*.log'):
        for l in open(f,errors='replace'):
            if l.startswith('RV '):
                a,b=l[3:].split(' | '); r[a]=b.strip()
            elif l.startswith('RVK'): k.add(l[4:].split(' | ')[0])
    return r,k
(a,ka),(b,kb)=L(sys.argv[1]),L(sys.argv[2]); print(len(a),len(b),len(ka),len(kb))
def s(r,k,x):
    v=r.get(x,'?'); p=v.split(); w=p[0]+(' '+p[1][:11] if p[0]=='ERR' else ' '+p[-1] if p[-1].isupper() else '')
    return ('DROPPED ' if x in k else '')+w
c=Counter();e=defaultdict(list)
for x in sorted(a):
    t=(x.split()[-1],s(a,ka,x),s(b,kb,x)); c[t]+=1; e[t].append(x)
for t,n in sorted(c.items(),key=str): print(n,t,'' if t[1]==t[2] else e[t][:int(sys.argv[4]) if len(sys.argv)>4 else 2])
