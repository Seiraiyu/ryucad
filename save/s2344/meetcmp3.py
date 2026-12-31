import glob
from collections import Counter,defaultdict
def L(v):
    d={}
    for f in glob.glob(f'/tmp/s2344/{v}mt-*.log'):
        for l in open(f,errors='replace'):
            if 'CASE ' in l:
                p=l[l.index('CASE '):].split(); d[p[1],p[2]]=p[4:]
    return d
a,b=L('B'),L('A'); print(len(a),len(b), set(a)^set(b))
c=Counter(); x=defaultdict(list); vb=0
for k in a:
    t=(k[0],a[k][0],b[k][0]); c[t]+=1; x[t].append((k[1],a[k][1:],b[k][1:]))
    if a[k][0]==b[k][0] and a[k][1:2]!=b[k][1:2]: vb+=1; x['v'].append((k,a[k],b[k]))
for t,n in sorted(c.items()): print(n,t,x[t][:4] if t[1]!=t[2] else '')
print('same state, volume bits differ',vb,x['v'][:3])
wr=[(k,v) for k,v in b.items() if v[0] in('WRONGVOL','DROPPED')]
for k,v in wr[:40]: print(k,v, '%.2e'%(float(v[2])-float(v[3])))
