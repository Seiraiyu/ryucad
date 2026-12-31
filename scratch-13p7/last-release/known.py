"""known.py <ryucad>: the known issues' own cuts (#2352, #2355's needles, #2351,
the reviewer's four poses moved 0.001 mm), and what each command says of them."""
import json,math,os,subprocess,sys,tempfile
from concurrent.futures import ThreadPoolExecutor
B=os.path.realpath(sys.argv[1]); W=tempfile.mkdtemp(); E=dict(os.environ,RYUCAD_NO_DAEMON="1",RAYON_NUM_THREADS="1")
q=lambda v:f"{v!r} m"
def run(d,*a):
    p=subprocess.run([B,*a],cwd=d,env=E,capture_output=True,text=True,timeout=55)
    try: return p.returncode,json.loads((p.stdout.strip() or p.stderr.strip()).splitlines()[-1])
    except (ValueError,IndexError): return p.returncode,{"ok":None,"raw":(p.stdout+p.stderr)[-300:]}
def codes(o,out=None):
    out=[] if out is None else out
    if isinstance(o,dict):
        if isinstance(o.get("code"),str): out.append(o["code"]+(":"+str(o["details"].get("reason")) if isinstance(o.get("details"),dict) and o["details"].get("reason") else ""))
        for v in o.values(): codes(v,out)
    elif isinstance(o,list):
        for v in o: codes(v,out)
    return sorted(set(out))
def cone_box(R,H,b,p,n=700):     # cone on z=0: overlap in m3, columns of the box
    s=0
    for i in range(n):
        x=p[0]+(i+.5)*b[0]/n
        for j in range(n):
            y=p[1]+(j+.5)*b[1]/n; s+=min(b[2],max(0,H*(1-math.hypot(x,y)/R)-p[2]))
    return s*b[0]*b[1]/n/n
def cone_needle(R,H,r,h,o,x,z,nt=6000,nr=12,na=24): # apex at origin, base z=-H
    y=(z[1]*x[2]-z[2]*x[1],z[2]*x[0]-z[0]*x[2],z[0]*x[1]-z[1]*x[0]); s=0
    for i in range(nt):
        t=(i+.5)/nt*h; rr=r*(1-t/h); c=[o[k]+t*z[k] for k in range(3)]; hit=0
        for j in range(nr):
            u=rr*math.sqrt((j+.5)/nr)
            for a in range(na):
                w=2*math.pi*(a+.5)/na; cu,su=u*math.cos(w),u*math.sin(w)
                P=[c[k]+cu*x[k]+su*y[k] for k in range(3)]
                if -H<=P[2]<=0 and math.hypot(P[0],P[1])<=-P[2]*R/H: hit+=1
        s+=math.pi*rr*rr*h/nt*hit/(nr*na)
    return s
jobs=[]
def box(tag,R,H,b,p,ops=("subtract","intersect","unite")):
    for op in ops: jobs.append((tag,op,"box",R,H,b,p))
box("2352 repro",.05,.1,(.0028,.0008,.004),(.04,-.00016,.016-2e-8))
box("2352 repro, round height",.05,.1,(.0028,.0008,.004),(.04,-.00016,.016))
box("2352 b",.02,.01,(.0005,.0002,.0014),(.0055,-.0001,.0056+4e-8))
box("2352 c",.01,.01,(.0001,.0002,.002),(.0059,-.0001,.002+6e-8))
box("2352 d",.01,.01,(.0014,.0003,.001),(.0066,-.00015,.001+2e-8))
rev=[(.01,.1,(.0016,.0008,.008),(.0064,-.00016,.01199995)),(.03,.06,(.0009,.0005,.018),(.0111,0.,.01800002)),
 (.1,.1,(.0031,.0026,.015),(.021900000000000003,-.0013,.060000015)),
 (.002,.01,(.0009413380565229271,.00010046518558604372,.00039999999999999996),(.0008586619434770731,-.0000020093037117208746,.0006000531213209862))]
for i,(R,H,b,p) in enumerate(rev,1):
    for dx in (0,1e-6,-1e-6): box(f"near {i} x{dx*1e3:+.3f} mm",R,H,b,(p[0]+dx,p[1],p[2]),("intersect","unite"))
for tag,R,H,b,p in (("2351 a e+30nm",.1,.1,(.0464,.0607,.045),(-.0364,-.0607,.045+3e-8)),("2351 a e+100nm",.1,.1,(.0464,.0607,.045),(-.0364,-.0607,.045+1e-7)),
 ("2351 f",.01,.01,(.0009,.0072,.004),(.0011,-.0072,.004+4e-8)),("2351 g",.02,.01,(.0003,.009,.0016),(.0037,0.,.0064+1.5e-8)),("2351 lost 81um",.01,.05,(.0012,.002,.008),(.0048,-.001,.012-5e-8))): box(tag,R,H,b,p)
for tag,R,H,b,p in (("a e+30nm",.1,.1,(.0464,.0607,.045),(-.0364,-.0607,.045+3e-8)),("a e+50nm",.1,.1,(.0464,.0607,.045),(-.0364,-.0607,.045+5e-8)),("a e+100nm",.1,.1,(.0464,.0607,.045),(-.0364,-.0607,.045+1e-7)),
 ("f",.01,.01,(.0009,.0072,.004),(.0011,-.0072,.004+4e-8)),("g",.02,.01,(.0003,.009,.0016),(.0037,0.,.0064+1.5e-8)),("h",.1,.1,(.0261,.0277,.02),(.0339,0.,.02+4e-8)),("i",.01,.05,(.0012,.002,.008),(.0048,-.001,.012-5e-8))):
    for k in range(3):
        for s in (1e-6,-1e-6): box(f"moved {tag} {'xyz'[k]}{s*1e3:+.3f}",R,H,b,tuple(c+s*(i==k) for i,c in enumerate(p)))
for tag,R,H,b,p in (("b",.02,.01,(.0005,.0002,.0014),(.0055,-.0001,.0056+4e-8)),("c",.01,.01,(.0001,.0002,.002),(.0059,-.0001,.002+6e-8)),("d",.01,.01,(.0014,.0003,.001),(.0066,-.00015,.001+2e-8))):
    for k in (0,2):
        for s in (1e-6,-1e-6): box(f"refused {tag} {'xyz'[k]}{s*1e3:+.3f}",R,H,b,tuple(c+s*(i==k) for i,c in enumerate(p)))
for i,(R,H,b,p) in enumerate(rev,1):
    for s in (1e-6,-1e-6): box(f"near {i} z{s*1e3:+.3f} mm",R,H,b,(p[0],p[1],p[2]+s),("intersect","unite"))
for s in (1e-6,-1e-6): 
    for k in (0,2): box(f"2352 moved {'xyz'[k]}{s*1e3:+.3f}",.05,.1,(.0028,.0008,.004),tuple(c+s*(i==k) for i,c in enumerate((.04,-.00016,.016-2e-8))))
mm=lambda t:tuple(v/1e3 for v in t)
c53=[(R,H,b,(o[0],o[1],o[2]+e*1e-6)) for R,H,b,o,es in (
 (10,50,(3,1,14),(3,-.35,21),(-25,-30,-35)),(10,50,(2.8,.8,4),(8,-.16,6),(-25,*range(-30,-51,-5))),
 (10,100,(3,1,28),(3,-.35,42),(-20,-25,*range(-30,-56,-5))),(10,100,(2.8,.8,8),(8,-.16,12),(-20,-25,*range(-30,-96,-5))),
 (50,100,(3,1,28),(15,-.35,42),(-20,))) for e in es]+[(10,20,(2.1,4.4,2),(5,-.88,7.99998)),(10,100,(3,1,28),(3,-.35,41.99998)),
 (10,100,(1.839,.323,45),(5,-.113,4.99998)),(10,100,(2.8,.8,8),(8,-.16,11.99995)),(50,1000,(22.656,11.199,280),(15,-2.240,419.9999)),(50,500,(8.521,6.666,85),(-1.021,-2.333,339.99999))]
for i,(R,H,b,o) in enumerate(c53):
    for s in (0,1e-3,-1e-3): box(f"2353 {i:02} z{s:+.3f}",R/1e3,H/1e3,mm(b),mm((o[0],o[1],o[2]+s)),("unite",))
nd=[(.005152604607472355,.01080600395549997,1.755126926555935e-5,.025466766024232847,(.00688410758545705,.0013110033063522216,-.013484539985050333),(-.8714646133387942,-.16574002802794666,-.46160553593686626),(-.4534771232966765,-.08624482276712313,.8870852998401215)),
 (.006955081113136832,.0055707348927357654,1.576656484150405e-5,.04453966140777865,(-.015010238878127267,0.,-.012585673315882983),(.6429020254310743,0.,-.7659484223474987),(.7659484223474987,0.,.6429020254310743))]
for i,n in enumerate(nd,1):
    for op in ("subtract","intersect","unite"): jobs.append((f"needle {i}",op,"needle",*n))
if len(sys.argv)>2: jobs=[j for j in jobs if sys.argv[2] in j[0]]
def case(j):
    tag,op,kind=j[:3]; d=tempfile.mkdtemp(dir=W); R,H=j[3:5]; cone=math.pi*R*R*H/3
    subprocess.run(["git","init","-q","."],cwd=d); run(d,"init"); run(d,"part","create","p")
    v3=lambda v:",".join(q(c) for c in v); n3=lambda v:",".join(repr(c) for c in v)
    add=[run(d,"feature","add","p","cone","--param",f"radius={q(R)}","--param",f"height={q(H)}",*(["--origin",f"0 m,0 m,{q(-H)}"] if kind=="needle" else []))]
    if kind=="box":
        b,p=j[5:]; tool="box-1"; o=cone_box(R,H,b,p); tv=b[0]*b[1]*b[2]
        add.append(run(d,"feature","add","p","box",*sum([["--param",f"{k}={q(v)}"] for k,v in zip("xyz",b)],[]),"--origin",v3(p)))
    else:
        r,h,og,x,z=j[5:]; tool="cone-2"; o=cone_needle(R,H,r,h,og,x,z); tv=math.pi*r*r*h/3
        add.append(run(d,"feature","add","p","cone","--param",f"radius={q(r)}","--param",f"height={q(h)}","--origin",v3(og),"--x",n3(x),"--z",n3(z)))
    add.append(run(d,"feature","add","p","boolean","--op",op,"--target","cone-1","--tool",tool))
    bad=[a for a in add if a[1].get("ok") is not True]
    want={"intersect":o,"unite":cone+tv-o,"subtract":cone-o}[op]*1e9
    rb=run(d,"rebuild","p")
    if rb[1].get("ok") is not True: return tag,op,f"REFUSED {codes(rb[1])}"+(f" ADD? {bad[0][1]}" if bad and not codes(rb[1]) else "")
    m=run(d,"mass","p"); 
    try: g=m[1]["result"]["volume"]["m3"]*1e9; ms=f"mass {g:.7g} off {g-want:+.3g} mm3 (tool {tv*1e9:.3g}, overlap {o*1e9:.3g})"
    except (KeyError,TypeError): ms=f"mass FAILS {codes(m[1])}"
    r=[f"rebuild ok {codes(rb[1])}",ms]
    for name,a in (("check",("check","p")),("stl",("export","p","--out","p.stl")),("3mf",("export","p","--out","p.3mf")),("step",("export","p","--out","p.step")),("render",("render","p","--out","p.png"))):
        c,o_=run(d,*a); r.append(f"{name}={'ok' if o_.get('ok') else 'FAILS'} exit {c} {codes(o_)or ''}{o_.get('raw','')}")
    return tag,op,"; ".join(r)
with ThreadPoolExecutor(4) as ex:
    for t,op,r in ex.map(case,jobs): print(f"{t:26} {op:9} {r.replace(' exit 0','').replace('=ok ;','=ok;')}",flush=True)
