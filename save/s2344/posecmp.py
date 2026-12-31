import re
from collections import Counter
def L(v):
    d={}
    for l in open(f'/tmp/s2344/zt8-{v}.log',errors='replace'):
        m=re.search(r'P (\d+) (\S+) (\S+) (\S+) (\S+) (\S+) (\S+) \| (.*)',l)
        if m:
            for k,op in enumerate('SIU'): d[(int(m[1]),op)]=(m[2+k],m[5+k],m[8])
    return d
a,b=L('nmain'),L('merged'); r={}
for l in open('/tmp/s2344/poses.txt'):
    if l[0]!='#':
        p=l.split(); r[(int(p[0]),p[1])]=p[2:5]
print(len(a),len(b),len(r)); c=Counter(); by=Counter()
for k in a:
    if a[k][:2]!=b[k][:2]:
        v=r.get(k,['?']*3)[2]; s=('built' if a[k][0].startswith('ok') else a[k][0],'built' if b[k][0].startswith('ok') else b[k][0],k[1],v); c[s]+=1; print('CHANGED',k,a[k][0],b[k][0],v,a[k][2][:170])
    v=r.get(k,['?']*3)
    if v[0]=='built' and not a[k][0].startswith('ok'): by[(k[1],v[2],'refused by main, not by the pick')]+=1
print('by #2353:',dict(c)); print('main against the pick:',dict(by))
