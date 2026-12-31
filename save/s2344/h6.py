import glob,collections
def rd(g,w):
    d={}
    for f in glob.glob(g):
        for l in open(f):
            if l.startswith('RES '):
                r=l.rstrip().split(' '); i=next(j for j,x in enumerate(r) if x in list('SIU') and r[j-1].startswith('part')); d[' '.join(r[1:i+1])]=(r[i+1],r[i+3] if len(r)>i+3 else '-')
    return d
M=rd('c4/M*','M');P=rd('c4p/P*','P'); c=collections.Counter()
for k in M: c[(M[k][0],P[k][0],M[k][1]==P[k][1])]+=1
for k,n in sorted(c.items()): print(n,k)
print(len(M),len(P))
