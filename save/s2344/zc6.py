import re
from collections import Counter,defaultdict
def L(v):
    d={}
    for l in open(f'/tmp/s2344/zt-{v}.log',errors='replace'):
        m=re.search(r'P (\d+) (\S+) (\S+) (\S+) (\S+) (\S+) (\S+) \| (.*)',l)
        if m: d[int(m[1])]=(m.groups()[1:4],m.groups()[4:7],m[8])
    return d
a,b=L('nmain'),L('merged'); print(len(a),len(b))
c=Counter(); ex=defaultdict(list); hashes=0
for i in [i for i in a if i in b]:
    for k,op in enumerate('SIU'):
        x,y=a[i][0][k],b[i][0][k]
        if x!=y: t=(op,x if not x.startswith('ok') else 'ok',y if not y.startswith('ok') else 'ok'); c[t]+=1; ex[t].append((i,a[i][2]))
        elif a[i][1][k]!=b[i][1][k]: hashes+=1
print('same status, other bytes',hashes)
for t,n in sorted(c.items()): print(n,t,*ex[t][:3],sep='\n   ')
