import glob,collections,re,sys
D='/tmp/s2344/j2/h2a/'
def load(k):
    r={}
    for f in glob.glob(D+k+'-*'):
        for l in open(f):
            m=re.match(r'b(\S+) L(\d+) ([SIU]) (.*)',l.strip())
            if m: r[m[1],int(m[2]),m[3]]=m[4]
    return r
B,N=load('B'),load('N')
both=B.keys()&N.keys()
ref=lambda s:'refused' in s
c=collections.Counter(); rows=[]
for k in sorted(both):
    b,n=B[k],N[k]
    t='same' if b==n else ('refused->built' if ref(b) else 'built->refused' if ref(n) else 'other body')
    if b==n and ref(b): t='same refusal'
    c[t]+=1
    if b!=n: rows.append((k,t,b,n))
print('B',len(B),'N',len(N),'both',len(both),dict(c))
pb=collections.Counter((r[0][0],r[0][2],r[1]) for r in rows)
for k,v in sorted(pb.items()): print(k,v)
open('/tmp/s2344/h2diff.txt','w').writelines(f'{k[0]} {k[1]} {k[2]} | {t} | {b} | {n}\n' for k,t,b,n in rows)
