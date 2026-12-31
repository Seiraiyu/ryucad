# k2355.py <ryucad>: a thin hole running nearly along a cone's side; every result against its own integral (mm)
import json,math,os,subprocess,sys,tempfile
from concurrent.futures import ThreadPoolExecutor
X=os.path.realpath(sys.argv[1]); W=tempfile.mkdtemp(prefix='k2355.',dir='/home/stonelyd/rel13p7/tmp')
def unit(v):
    n=math.sqrt(sum(a*a for a in v)); return [a/n for a in v]
def cross(a,b): return [a[1]*b[2]-a[2]*b[1],a[2]*b[0]-a[0]*b[2],a[0]*b[1]-a[1]*b[0]]
def shared(R,H,z0,o,z,r,L,n=900):
    # the rod's strands: each strand's length in the cone (base R at z0, tip at z0+H) from its quadratic
    x=unit(cross(z,[0.3,0.8,0.5])); y=cross(z,x); s=0; m=0; k=(R/H)**2
    for i in range(n):
        for j in range(n):
            a,b=((i+.5)/n*2-1)*r,((j+.5)/n*2-1)*r
            if a*a+b*b>r*r: continue
            m+=1; p=[o[q]+a*x[q]+b*y[q] for q in range(3)]; zt=z0+H-p[2]
            A=z[0]**2+z[1]**2-k*z[2]**2; B=2*(p[0]*z[0]+p[1]*z[1]+k*zt*z[2]); C=p[0]**2+p[1]**2-k*zt*zt
            t=sorted({0.0,L,*([(-B+q*math.sqrt(B*B-4*A*C))/2/A for q in(1,-1)] if A and B*B>4*A*C else []),*([(z0-p[2])/z[2],(z0+H-p[2])/z[2]] if z[2] else [])})
            for u,v in zip(t,t[1:]):
                w=(u+v)/2
                if u>=0 and v<=L:
                    h=[p[q]+w*z[q] for q in range(3)]
                    if z0<h[2]<z0+H and h[0]**2+h[1]**2<k*(z0+H-h[2])**2: s+=v-u
    return s/m*math.pi*r*r if m else 0
J=[]
b=51.096800203035767; zz=[0.7745661839611685,0.25514226217125574,-0.5787483500779657]; L=6*b
J.append(('seed 941',3*b,2.25*b,-1.5*b,[ [b,0,0][q]-zz[q]*L/2 for q in range(3)],zz,1.2068676585803445,L))
for R,H in((30,40),(50,50),(20,60)):
    for d in(0.5,2,5,15):              # how far the hole leans from the side, degrees
        for depth in(1.0,0.0,-0.5,-0.9,-0.99,-0.999):  # its axis under the side at half height
            for r in(1.0,):
                a=math.atan2(R,H)+math.radians(d); z=[math.sin(a),0,-math.cos(a)]; nrm=unit([H,0,R]); L=4*max(R,H)
                c=[R/2-nrm[0]*depth,0,H/2-nrm[2]*depth]; J.append((f'cone r{R} h{H}, hole 2 mm, {d} deg off the side, axis {depth} mm under',R,H,0,[c[q]-z[q]*L/2 for q in range(3)],z,r,L))
m=1e3
for tr,th,R,H,o,z,nm in((1.755126926555935e-5,0.025466766024232847,0.005152604607472355,0.01080600395549997,[0.00688410758545705,0.0013110033063522216,-0.013484539985050333],[-0.4534771232966765,-0.08624482276712313,0.8870852998401215],'needle 1'),(1.576656484150405e-5,0.04453966140777865,0.006955081113136832,0.0055707348927357654,[-0.015010238878127267,0.0,-0.012585673315882983],[0.7659484223474987,0.0,0.6429020254310743],'needle 2')):
    J.append((nm,R*m,H*m,-H*m,[q*m for q in o],z,-tr*m,th*m))
def go(j):
    n,R,H,z0,o,z,r,L=j; nd=r<0; r=abs(r); E=dict(os.environ,RYUCAD_NO_DAEMON='1',RAYON_NUM_THREADS='1'); I=0.0 if nd else shared(R,H,z0,o,z,r,L); V=math.pi*R*R*H/3; T=math.pi*r*r*L/(3 if nd else 1); x=unit(cross(z,[0.1,1,0.2])); out=[]
    for op,want in(('cut',V-I),('intersect',I),('join',V+T-I)):
        d=tempfile.mkdtemp(dir=W); e=dict(E,RYUCAD_CACHE_DIR=d+'/c')
        def run(*a):
            p=subprocess.run([X,*a],capture_output=True,text=True,env=e,cwd=d); return json.loads((p.stdout.strip() or p.stderr.strip()).splitlines()[-1])
        def cs(q,s):
            if isinstance(q,dict):
                if isinstance(q.get('code'),str): s.add(q['code'])
                [cs(v,s) for v in q.values()]
            elif isinstance(q,list): [cs(v,s) for v in q]
            return s
        f=lambda v:','.join(repr(float(q)) for q in v); mm=lambda v:','.join(f'{q!r}mm' for q in v)
        run('init','--no-agents-md'); run('part','create','p')
        q=[run('feature','add','p','cone','--id','c','--param',f'radius={R}mm','--param',f'height={H}mm',f'--origin=0mm,0mm,{z0}mm'),run('feature','add','p','cone' if nd else 'cylinder','--id','h','--param',f'radius={r}mm','--param',f'height={L}mm','--origin='+mm(o),'--z='+f(z),'--x='+f(x),'--operation',op,'--target','c')]
        bad=[w['error']['message'][:160] for w in q if not w['ok']]
        c,m,t=run('check','p'),run('mass','p'),run('export','p','--out','a.stl')
        g=m['result']['volume']['m3']*1e9 if m['ok'] else None; miss=None if g is None else g-want
        codes=sorted(cs(run('rebuild','p'),set())|cs(c,set())); tag='refused' if bad or g is None else 'right' if abs(miss)<max(3e-2*I,2e-9*(V+T)) else 'WRONG'
        out.append(f"{op} {tag} {'' if g is None else f'{g:.7g} (want {want:.7g}, off {miss:.3g})'} {codes} stl {'ok' if t['ok'] else 'fails'} {bad or ''}")
    return n+f' [shared {I:.4g}]\n    '+'\n    '.join(out)
if __name__=='__main__':
    from concurrent.futures import ProcessPoolExecutor
    with ProcessPoolExecutor(8) as p:
        for s in p.map(go,J): print(s,flush=True)
