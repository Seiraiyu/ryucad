import glob,re,collections,sys
f,v=sys.argv[1:3]  # diff file, version
A={}
for l in open(f'diff-{f}.txt'):
    s,t,k,x,y=l.rstrip('\n').split('\t'); A[s,k]=(x or 'refused',y or 'refused')
c=collections.Counter()
def sph():
    for g in glob.glob(f'nr2/o-sph-{v}-*'):
        for l in open(g):
            w=l.split(); i=next(j for j,x in enumerate(w) if x in list('SIU') and w[j-1].startswith('part')); yield ' '.join(w[1:i+1]),' '.join(w[i+1:i+2]+w[i+3:])
def h(s): m=re.search(r'\b[0-9a-f]{16}\b',s); return m[0] if m else 'refused'
for k,r in sph():
    if ('sph',k) not in A: c['sph not in list']+=1; continue
    x,y=A['sph',k]; n=h(r); s='as the PR now' if n==h(y) else 'as before the PR' if n==h(x) else 'OTHER'
    c['sph',s,'before:'+x.split()[0],'PR:'+y.split()[0],'now:'+r.split()[0]]+=1
    if s!='as the PR now': print('sph',k,'|',x,'|',y,'|',r)
R=collections.Counter()
for g in glob.glob(f'nr2/o-rt-{v}-*'):
    for l in open(g):
        w=l.split(); key=w[0][1:]+w[1]; op=w[2]
        if w[3]=='refused': n='refused'
        else: a=[int(q) for q in re.search(r'nm: \[(.*?)\]',l)[1].split(',')]; n='right' if a[2]==0 else f'WRONG'
        x,y=A.get(('rt',f'T{key} {op}'),('same','same')); kk=lambda z:'refused' if z=='refused' else 'built' if z!='same' else 'unchanged'
        c['rt','before:'+kk(x),'PR:'+kk(y),'now:'+n]+=1
        if n!='refused' : print('rt',key,op,kk(x),kk(y),n,l[:0])
for k,n in sorted(c.items(),key=str): print(n,k)
