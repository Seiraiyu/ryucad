import re,glob,collections
J={};G={}
for d in('v13','w13'):
    for f in glob.glob(f'/tmp/s2344/j2/{d}/r-*'):
        b=f.split('-')[1]
        for l in open(f,errors='replace'):
            m=re.match(r'b\d J2 L(\d+) ([SIU]) \| (.*)',l)
            if m: J.setdefault((b,m[1],m[2]),{})[d]=m[3]
            m=re.match(r'b\d L2 (\d+)([SIU]) .* d(\S+)nm out(\S+)nm',l)
            if m: G[b,m[1],m[2]]=(m[3],m[4])
c=collections.Counter(); n=0
for l in open('/tmp/s2344/h2diff13.txt'):
    k=tuple(l.split('|')[0].split()); r=J.get(k)
    if not r: n+=1; print('missing',k); continue
    x=r.get('w13',r.get('v13')); a=r['v13'].split()[0]; v=x.split()[0]; c[k[0],v]+=1
    if v!='WRONG': print(k,G.get(k),a,'->',x[:290])
print('missing',n,dict(c),sum(c.values()))
