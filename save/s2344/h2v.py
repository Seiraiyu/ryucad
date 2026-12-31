import re,collections,glob
S='/tmp/s2344/'; J={};G={}
for f in glob.glob(S+'j2/h2v/[BN]-*'):
    v,b,s=f.split('/')[-1].split('-')
    for l in open(f,errors='replace'):
        m=re.match(r'b\d J2 L(\d+) ([SIU]) \| (.*)',l)
        if m: J[v,b,m[1],m[2]]=m[3]
        m=re.match(r'b\d L2 (\d+)([SIU]) .* d(\S+)nm out(\S+)nm',l)
        if m: G[b,m[1],m[2]]=(float(m[3]),float(m[4]))
c=collections.Counter(); odd=[]; miss=0
for l in open(S+'h2diff.txt'):
    b,s,o=l.split('|')[0].split()
    try: r=[J[v,b,s,o] for v in 'BN']
    except KeyError: miss+=1; continue
    t=tuple(x.split()[0] for x in r); c[t]+=1
    if t[1] not in('RIGHT','refused') or t[0] not in('WRONG','refused'): odd.append((b,s,o,t,G.get((b,s,o)),r))
print('missing',miss); [print(n,'main',a,'-> new',b) for (a,b),n in c.most_common()]
print(len(odd)); 
for x in odd[:45]: print(*x[:5],'\n   B',x[5][0][:260],'\n   N',x[5][1][:260])
