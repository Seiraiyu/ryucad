exec(open('c6.py').read().split("c=collections.Counter(); show=[]")[0])
from math import pi
def split(k):
    t=k.split(' '); i=next(j for j,x in enumerate(t) if x.startswith('d') and x[1:].lstrip('-').isdigit()); return t,i
c=collections.Counter(); odd=[]
for k,v in V.items():
    if 'P' not in v or v['P'][1] is None or v['M'][0]=='ok' : continue
    t,i=split(k); n=t[0]; op=t[-1]
    if n.startswith('cone'): r=float(n[4:]); A=pi*r*r*2*r/3
    elif n.startswith('torus'): R=float(n[5:]); A=2*pi**2*R*(.3*R)**2
    elif n.startswith('sphere'): R=float(n[6:]); A=4/3*pi*R**3
    else: R=float(n[3:]); A=pi*R*R*4*R
    t[i]='d100'; r=V.get(' '.join(t[:-1]+['I']),{}).get('M') or None
    u=V.get(' '.join(t[:-1]+['U']),{}).get('M'); s=V.get(' '.join(t[:-1]+['S']),{}).get('M'); box=v['P'][2]
    O=None
    for x,f in ((r,lambda x:box-x),(u,lambda x:x-A),(s,lambda x:box-(A-x))):
        if x and x[1] is not None: O=f(x[1]); break
    if O is None: c['noref']+=1; odd.append(k); continue
    got={'I':box-v['P'][1],'U':v['P'][1]-A,'S':box-(A-v['P'][1])}[op]
    f=got/O; c[(v['M'][0],op,round(f,1))]+=1
    if not .85<f<1.15: odd.append((k,f,O/box))
for k,n in sorted(c.items(),key=str): print(n,k)
print(odd[:12])
