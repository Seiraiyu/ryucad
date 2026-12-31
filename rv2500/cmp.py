import glob,collections
def L(w,p):
    d={}
    for f in glob.glob(f'/tmp/rv2500/o-{w}-{p}-*.log'):
        for l in open(f):
            if l[:3]in('RV ','RVT'): k,v=l.rstrip().split(' | ',1); d[k]=v
    return d
for p in ['sphere','cylinder','frustum','tiny']:
    a,b=L('main',p),L('new',p); k=a.keys()&b.keys(); s=lambda v:' '.join(v.split()[:1]+[t for t in v.split() if t.isupper()])
    c=collections.Counter((s(a[x]) if p!='tiny' else a[x].split()[0][:7],s(b[x]) if p!='tiny' else b[x].split()[0][:7]) for x in k); print(p,len(k),'changed',sum(a[x]!=b[x] for x in k),dict(c))
    for x in k:
        if a[x]!=b[x] or (p!='tiny' and ('WRONG' in b[x] or 'FAULTY' in b[x] or 'CROSS' in b[x])): print('  ',x[:90],'|',a[x][:80],'=>',b[x][:110])
