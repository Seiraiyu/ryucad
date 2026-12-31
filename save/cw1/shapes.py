import os,collections,math
K=os.path.expanduser('~/s2344-keep/'); g={}; exec(open(K+'cmp179.py').read().split("print(len(K)")[0],g); C,D,w,mk=g['C'],g['D'],g['w'],g['mk']; M=(1<<64)-1
class R:
    def __init__(s,x): s.x=x
    def n(s):
        s.x=(s.x+0x9e3779b97f4a7c15)&M; z=s.x; z=((z^(z>>30))*0xbf58476d1ce4e5b9)&M; z=((z^(z>>27))*0x94d049bb133111eb)&M; return ((z^(z>>31))>>11)/(1<<53)
def shape(i):
    q=R(i*6007+101); r=math.exp(math.log(.002)+(math.log(.05)-math.log(.002))*q.n()); h=(1+2*q.n())*r; k=min(int(q.n()*8),7); return ['Sphere']*3+['Cyl']*2+['Cone','Fru','Tor'], k
nm=lambda i:(lambda t:t[0][t[1]])(shape(i))
for t,ks in [('0.13 only',[k for k in w if k not in mk]),('main too',[k for k in w if k in mk])]:
    print(t,len(ks),collections.Counter((nm(int(k[1:].split()[0])),k[-1]) for k in ks))
    s=sorted({int(k[1:].split()[0]) for k in ks}); print('  third op on 0.13 before:',collections.Counter(C[f'A{i} {o}'] if C[f'A{i} {o}']=='refused' else 'built' for i in s for o in 'SIU' if f'A{i} {o}' not in ks))
