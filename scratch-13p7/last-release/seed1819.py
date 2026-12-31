"""seed1819.py <ryucad>: #2353's seed 1819 (a box through a steep cone's tip), what each command says."""
import json,math,os,subprocess,sys,tempfile
from concurrent.futures import ThreadPoolExecutor
B=os.path.realpath(sys.argv[1]); W=tempfile.mkdtemp(); E=dict(os.environ,RYUCAD_NO_DAEMON="1",RAYON_NUM_THREADS="2")
def run(d,*a):
    try: p=subprocess.run([B,*a],cwd=d,env=E,capture_output=True,text=True,timeout=80); return json.loads((p.stdout.strip() or p.stderr.strip()).splitlines()[-1])
    except subprocess.TimeoutExpired: return {"ok":"TIMEOUT"}
def codes(o):
    s=set()
    def w(x):
        if isinstance(x,dict):
            if isinstance(x.get("code"),str) and not x["code"].startswith("git_"): s.add(x["code"])
            for v in x.values(): w(v)
        elif isinstance(x,list):
            for v in x: w(v)
    w(o); return sorted(s)
r,h=.0017456056981758044,.035449115989588206; b=(.16548061484042262,.16241372550084993,.016324610614536005)
off,A,L,dz=3.779603151266055e-9,1.150811424695765,.049202829626078436,-.0056711522636780495
ca,sa,cl,sl=math.cos(A),math.sin(A),math.cos(L),math.sin(L)
X=(ca*cl,sa*cl,-sl); Z=(ca*sl,sa*sl,cl); O=(dz*Z[0]+off,dz*Z[1],dz*Z[2])
J=lambda v,u="":",".join(repr(c)+u for c in v)
def case(op):
    d=tempfile.mkdtemp(dir=W); subprocess.run(["git","init","-q","."],cwd=d); run(d,"init"); run(d,"part","create","p"); a=[]
    a.append(run(d,"feature","add","p","cone","--param",f"radius={r!r} m","--param",f"height={h!r} m","--origin",f"0 m,0 m,{-h!r} m"))
    a.append(run(d,"feature","add","p","box",*sum([["--param",f"{k}={v!r} m"] for k,v in zip("xyz",b)],[]),"--origin",J(O," m"),"--x",J(X),"--z",J(Z)))
    a.append(run(d,"feature","add","p","boolean","--op",op,"--target","cone-1","--tool","box-1"))
    out=[f"adds {[x.get('ok') for x in a]}"]
    for n,c in (("rebuild",("rebuild","p")),("check",("check","p")),("mass",("mass","p")),("stl",("export","p","--out","p.stl")),("3mf",("export","p","--out","p.3mf")),("step",("export","p","--out","p.step")),("render",("render","p","--out","p.png"))):
        o=run(d,*c); out.append(f"{n}={o.get('ok')} {codes(o) or ''}")
    return op,"; ".join(out)
with ThreadPoolExecutor(3) as ex:
    for op,s in ex.map(case,("unite","subtract","intersect")): print(op,s)
