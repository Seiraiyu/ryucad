# every rt result that changed: was the first kernel's wrong by a count apart from the kernel (216,000 points of the box against the solid's formula)?
import re,glob,collections,sys
A,B,d=sys.argv[1],sys.argv[2],(sys.argv[3] if len(sys.argv)>3 else '.')
def rd(v):
    r={}
    for f in glob.glob(f'{d}/rt-{v}-*'):
        for l in open(f,errors='replace'):
            m=re.match(r'T(\d+)k(\d)(.*) \| (.*)',l)
            if not m: continue
            for op,st in re.findall(r' (\w):(\w+(?: f\d+ c\d+ v\S+ h\w+)?)',m[3]): r[(int(m[1]),int(m[2]),op)]=(st,m[4])
    return r
bare=[1,1,3,1,1]; names=['sphere','sphere','cylinder','torus','torus']
def verdict(k,st,g):
    if not st.startswith('OK'): return 'refused',''
    f,c,v=re.match(r'OK f(\d+) c(\d+) v(\S+)',st).groups(); f,c,v=int(f),int(c),float(v); cb=float(re.search(r'common/box (\S+)',g)[1]); n=cb*216000; op=k[2]
    if c: return 'wrong','fails its own check'
    if op=='I':
        if n==0: return ('right','') if f==0 else ('?','no sampled point shared')
        e=abs(v-1); 
        if f==0: return 'wrong','empty, %d points shared'%n
        if e<.02+4/n**.5: return 'right',''
        return 'wrong','volume %.3g times the sampled'%v
    if f==0: return 'wrong','nothing left'
    if f==bare[k[1]]:
        if op=='S': return ('wrong','solid unchanged, %d points shared'%n) if n>0 else ('right','')
        return ('wrong','box dropped, %d points of it outside'%(216000-n)) if n<216000 else ('right','')
    if op=='S' and f==6: return '?','six faces'
    return 'built','f%d'%f
a,b=rd(A),rd(B); c=collections.Counter(); ex=collections.defaultdict(list)
for k in a:
    if k not in b or a[k][0]==b[k][0]: continue
    x,y=verdict(k,*a[k]),verdict(k,*b[k]); t=(names[k[1]],k[2],x[0],x[1].split(',')[0].split(' ')[0] if x[1] else '',y[0]); c[t]+=1; ex[t].append((k,x,y,a[k][1][:90]))
print('results',len(a),len(b),'changed',sum(c.values()))
for t,n in sorted(c.items()): print(n,t)
tot=collections.Counter((t[2],t[4]) for t in c.elements()); print(dict(tot))
for t in ex:
    if t[2] in('right','?','built') or t[4] in ('wrong','?','built'): [print(' LOOK',t,e) for e in ex[t][:5]]
