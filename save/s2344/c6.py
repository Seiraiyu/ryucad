import glob,collections
V={}
for f in glob.glob('c6/*'):
    w=f.split('/')[1][0]
    for l in open(f):
        if l.startswith('RES '):
            r=l.rstrip().split(' '); i=next(j for j,x in enumerate(r) if x in list('SIU') and r[j-1].startswith('part'))
            V.setdefault(' '.join(r[1:i+1]),{})[w]=(r[i+1],float(r[i+4]) if len(r)>i+4 else None, float(r[i+5]) if len(r)>i+5 else None, r[i+2] if len(r)>i+2 else '')
c=collections.Counter(); show=[]
for k,v in V.items():
    if len(v)<2: continue
    t=k.split(' '); i=next(j for j,x in enumerate(t) if x.startswith('d') and x[1:].lstrip('-').isdigit())
    if t[i]=='d100': continue
    t[i]='d100'; ref=V.get(' '.join(t),{}).get('M')
    if not ref or ref[1] is None: c['noref']+=1; show.append(('noref',k)); continue
    if v['M'][0]==v['P'][0] and v['M'][1:]==v['P'][1:]: continue
    box=ref[2]; 
    def j(x):
        if x[1] is None: return x[0]
        if x[1]!=x[1]: return 'nan'
        e=(x[1]-ref[1])/box; return 'good' if abs(e)<2e-3 else 'BADVOL'
    a,b=j(v['M']),j(v['P']); c[(v['M'][0],a,v['P'][0],b)]+=1
    if (a=='good' and b!='good') or b in('BADVOL','nan'): show.append((k,v['M'],v['P'],ref,(v['M'][1]-ref[1])/box if v['M'][1] else None,(v['P'][1]-ref[1])/box if v['P'][1] else None))
for k,n in sorted(c.items(),key=str): print(n,k)
for s in show[:40]: print(s)
print('=====')
def split(k):
    t=k.split(' '); i=next(j for j,x in enumerate(t) if x.startswith('d') and x[1:].lstrip('-').isdigit()); return t,i
F=collections.Counter(); odd=[]
for k,v in V.items():
    if len(v)<2: continue
    t,i=split(k); d=float(t[i][1:]); 
    if t[i]=='d100': continue
    t[i]='d100'; r=V.get(' '.join(t),{}).get('M')
    if not r or r[1] is None or v['M'][0]!='ok' or v['M'][1:]==v['P'][1:]: continue
    op=t[-1]; box=r[2]
    A={'torus0.05':2*3.141592653589793**2*.05*.015**2,'torus0.005':2*3.141592653589793**2*.005*.0015**2,'sphere0.05':4/3*3.141592653589793*.05**3,'sphere0.005':4/3*3.141592653589793*.005**3}.get(t[0])
    if t[0].startswith('cyl'): R=float(t[0][3:]); A=3.141592653589793*R*R*4*R
    O={'I':box-r[1],'U':r[1]-A,'S':None}[op] if A else None
    if op=='S' or not O: F[('S/none',v['M'][0],v['P'][0])]+=1; odd.append((k,v,r)); continue
    m=abs(v['M'][1]-r[1])/O; p=None if v['P'][1] is None else abs(v['P'][1]-r[1])/O
    F[(op,'M lost all' if m>.9 else 'M %.1f'%m, v['P'][0], None if p is None else round(p,1))]+=1
    if m<.9 or (p is not None and p>.1): odd.append((k,v,r,O/box,m,p))
for k,n in sorted(F.items(),key=str): print(n,k)
print(len(odd)); 
for o in odd[:14]: print(o)
