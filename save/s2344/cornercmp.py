import glob,sys
from collections import Counter,defaultdict
def L(g):
    d={}
    for f in glob.glob(f'/tmp/s2344/{g}-*.log'):
        for l in open(f,errors='replace'):
            if l.startswith('CASE'):
                p=l.split(); d[p[1],p[2]]=(p[4],float(p[3]))
    return d
a,b=L(sys.argv[1]),L(sys.argv[2]); print(len(a),len(b))
c=Counter(); x=defaultdict(list)
for k in a: t=(k[0],a[k][0],b[k][0]); c[t]+=1; x[t].append((k[1],a[k][1]))
for t,n in sorted(c.items()): print(n,t, x[t][:3] if t[1]!=t[2] or t[2]=='DROPPED' else '')
