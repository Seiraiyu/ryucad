import re,sys
from collections import Counter
def L(v):
    d={}
    for l in open(f'/tmp/s2344/zt8-{v}.log',errors='replace'):
        m=re.search(r'P (\d+) (\S+) (\S+) (\S+) (\S+) (\S+) (\S+) \| (.*)',l)
        if m:
            for k,op in enumerate('SIU'): d[(int(m[1]),op)]=(m[2+k],m[5+k],m[8])
    return d
a,b=L(sys.argv[1]),L(sys.argv[2]); r={}
for l in open('/tmp/s2344/poses.txt'):
    if l[0]!='#':
        p=l.split(); r[(int(p[0]),p[1])]=p[2:5]
print(len(a),len(b))
for k in a:
    if a[k][:2]!=b.get(k,(0,0))[:2]: print(k,a[k][:2],b.get(k)and b[k][:2],r.get(k),a[k][2][:200])
