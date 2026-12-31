import re,glob,sys,collections
A,B,d=sys.argv[1],sys.argv[2],(sys.argv[3] if len(sys.argv)>3 else '.')
K={}
def rd(v):
    r={}
    for f in glob.glob(f'{d}/mt-{v}-*'):
        for l in open(f,errors='replace'):
            m=re.match(r'MT(\d+) n(\d) k(\d)(.*)',l)
            if not m:
                if 'panicked' in l: print('PANIC',f,l[:150])
                continue
            for op,s in re.findall(r'(\w):(\S+(?: f\d+ h\w+)?)',m[4]): r[int(m[1]),op]=s; K[int(m[1])]=(m[2],['block','cylinder','sphere','cone','frustum','torus'][int(m[3])])
    return r
a,b=rd(A),rd(B); c=collections.Counter(); ch=set()
for k in a:
    if k in b:
        x,y=[('OK' if q.startswith('OK') else 'refused') for q in(a[k],b[k])]; s=a[k]==b[k] or x==y=='refused'
        c[(*K[k[0]],k[1],x,y,'same' if s else 'DIFF')]+=1
        if not s: ch.add(k[0])
print(len({k[0] for k in a if k in b}),'layouts'); [print(n,t) for t,n in sorted(c.items())]; open('mtch','w').write(' '.join(map(str,sorted(ch)))); print('changed layouts',len(ch))
