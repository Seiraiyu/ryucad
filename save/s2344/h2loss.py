import re,collections,glob
exec(open('/tmp/s2344/h2cmp.py').read().split('B,N=')[0])
B,N=load('B'),load('N')
for tag in('h2B','h2L'):
    L={};P={}
    for l in open('/tmp/s2344/j2/'+tag,errors='replace'):
        m=re.search(r'L2 (\d+)([SIU]) .* b(\d) d(\S+)nm out(\S+)nm f(\d+) ?(\S*)',l)
        if m: (L if m[7]=='SPHERE' else P)[m[3],int(m[1]),m[2]]=(float(m[4]),float(m[5]))
    f=lambda k:'same as main' if N[k]==B[k] else 'refused' if N[k]=='refused' else 'other'
    print(tag,len(L),dict(collections.Counter(map(f,L))),[(k,L[k]) for k in L if N[k]==B[k]][:6])
    print('  part',len(P),dict(collections.Counter(map(f,P))))
    s=[(P[k],k) for k in P if N[k]==B[k]]
    if s: print('  part kept: out max nm',max(x[0][1] for x in s),'over 1000:',sum(x[0][1]>1000 for x in s),collections.Counter(k[2] for _,k in s))
