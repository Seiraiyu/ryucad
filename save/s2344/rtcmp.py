import re,collections,glob
def rd(v):
    r={}
    for f in glob.glob(f'rt-{v}-*'):
        for l in open(f,errors='replace'):
            m=re.match(r'T(\d+)k(\d)(.*) \| (.*)',l)
            if not m: continue
            for op,st in re.findall(r' (\w):(\w+(?: f\d+ c\d+ v\S+ h\w+)?)',m[3]): r[(int(m[1]),int(m[2]),op)]=(st,m[4])
    return r
B,L=rd('B'),rd('L'); K=['sphere','sphere','cyl','torus-out','torus-in']; bare=[1,1,3,1,1]
def st(k,x):
    if not x.startswith('OK'): return 'refused'
    f=int(x.split()[1][1:]); c=x.split()[2]; op=k[2]
    if (op=='S' or op=='U') and f==bare[k[1]] : s='bare'
    elif op=='I' and f==0: s='empty'
    elif op=='I' and f==6 and abs(float(x.split()[3][1:])-1)>.02: s='box?'
    else: s='built'
    return s+('' if c=='c0' else '!bad')
c=collections.Counter(); ex=collections.defaultdict(list); same=0
for k in B:
    if k not in L: continue
    if B[k][0]==L[k][0]: same+=1; c0=st(k,B[k][0]); continue
    t=(K[k[1]],k[2],st(k,B[k][0]),st(k,L[k][0])); c[t]+=1; ex[t].append((k,B[k][0][:40],L[k][0][:60],L[k][1][:140]))
print(len(B),len(L),'same',same)
for t,n in sorted(c.items()): print(n,t,ex[t][0] if 'bare' in t[3] or 'empty' in t[3] or 'bad' in t[3] or t[3]=='refused' else '')
print(collections.Counter((k[2],st(k,B[k][0])) for k in B))
print('--- left on L')
c=collections.Counter(); ex=collections.defaultdict(list); ch=collections.Counter()
def p(d): 
    g=re.search(r'under(\S+) .*common/box (\S+)',d); s=[float(x) for x in re.search(r' s([^, ]+),([^, ]+),([^, ]+) ',d).groups()]; return float(g[1]),float(g[2]),s
for k in L:
    if not re.search(r"common/box \d",L[k][1]): continue
    a=L[k][0]; s=st(k,a); u,cb,z=p(L[k][1]); d='<1um' if u<1e-6 else '1-3um' if u<3e-6 else '>3um'
    wrong=None
    if s in('bare','empty') and k[2]!='U' and cb>.02: wrong=s
    if s=='bare' and k[2]=='U' and cb<.98: wrong=s
    if k[2]=='I' and a.startswith('OK'):
        v=float(a.split()[3][1:]); 
        if s!='empty' and cb>.05 and not .9<v<1.1: wrong='vol'
    if 'bad' in s: wrong='bad'
    if a.startswith('OK f0') and k[2]!='I': wrong='nothing'
    if wrong: c[(K[k[1]],k[2],wrong,d)]+=1; ex[(K[k[1]],k[2],wrong,d)].append((k,a[:30],L[k][1][:120]))
for t,n in sorted(c.items()): print(n,t,ex[t][0] if t[3]!='<1um' else '')
D={}
for f in glob.glob('rd-?'):
    for l in open(f):
        t=l.split(); D[int(t[0][1:])]=(float(t[1]),float(t[2]))
print('--- by depth lost: what part was dropped, how deep'); 
def loss(k,a):
    "depth in um of what the result lost, None if it seems right"
    di,dn=D[k[0]]; s=st(k,a); f=int(a.split()[1][1:]); op=k[2]
    if s in('empty',) or (op=='S' and s=='bare'): return di   # pocket lost
    if (op=='U' and s=='bare') or (op=='I' and f==6 and dn>0 and s in('box?','built') and .0==0 and abs(float(a.split()[3][1:])*cbx[k]-1)<.02): return dn
    return None
cbx={}
for R in (B,L):
    for k in R:
        g=re.search(r'common/box (\d\S*)',R[k][1]); cbx[k]=float(g[1]) if g else 0
for nm,R in (('main',B),('L',L)):
    h=collections.Counter(); w=[]
    for k in R:
        a=R[k][0]
        if k not in B or k not in L or not a.startswith('OK') or k[0] not in D: continue
        x=loss(k,a)
        if x is None: continue
        h['<=0.1um' if x<1e-7 else '<=0.5' if x<5e-7 else '<=1um' if x<=1.02e-6 else '<=2' if x<2e-6 else '>2']+=1
        if x>1.02e-6: w.append((x,k,a[:36],R[k][1][:90]))
    print(nm,dict(h)); w.sort(reverse=True); [print('   ',q) for q in w[:6]]
print('--- >2um, depth inside'); w=[]
for k in L:
    a=L[k][0]
    if not a.startswith('OK') or k not in B: continue
    x=loss(k,a)
    if x and x>2e-6 and k[2]=='I': w.append((D[k[0]][0],x,k,L[k][1][:75]))
h=collections.Counter(min(20,int(q[0]*1e7)) for q in w); print('inside depth in 0.1um steps',sorted(h.items()))
w.sort(key=lambda q:-q[0]); [print('  %.2fum in, %.1fum out'%(q[0]*1e6,q[1]*1e6),q[2:]) for q in w[:5]+w[-3:]]
