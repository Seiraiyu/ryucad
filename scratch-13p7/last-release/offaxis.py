"""offaxis.py <ryucad>: cuts on a cone's axis and 0.001 mm off it. Each is
rebuilt, weighed against the exact volume, checked and exported as STL."""
import json,math,os,subprocess,sys,tempfile,time
from concurrent.futures import ThreadPoolExecutor
B=os.path.realpath(sys.argv[1]); W=tempfile.mkdtemp(); E=dict(os.environ,RYUCAD_NO_DAEMON="1",RAYON_NUM_THREADS="1")
def run(d,*a,t=40):
    try: o=subprocess.run([B,*a],cwd=d,env=E,capture_output=True,text=True,timeout=t).stdout
    except subprocess.TimeoutExpired: return {"ok":None}
    try: return json.loads(o.strip().splitlines()[-1])
    except (ValueError,IndexError): return {"ok":False}
def case(c):
    R,H,cut,op,off=c; d=tempfile.mkdtemp(dir=W); t0=time.time()
    subprocess.run(["git","init","-q","."],cwd=d); run(d,"init"); run(d,"part","create","p")
    run(d,"feature","add","p","cone","--param",f"radius={R} mm","--param",f"height={H} mm")
    s=2.5*R+2*H
    x=-s/2 if cut=="half" else off
    run(d,"feature","add","p","box","--param",f"x={s} mm","--param",f"y={s} mm","--param",f"z={H+20} mm","--origin",f"{x} mm,{off} mm,-10 mm")
    run(d,"feature","add","p","boolean","--op",op,"--target","cone-1","--tool","box-1")
    built=run(d,"rebuild","p").get("ok")
    V=math.pi*R*R*H/3
    part=V/2-off*R*H if cut=="half" else V/4-off*R*H+off*off*H
    want=part if op=="intersect" else V-part
    if not built: return c,"refused",time.time()-t0
    m=run(d,"mass","p"); got=(m.get("result") or {}).get("volume",{}).get("m3")
    if got is None: return c,"NO MASS",time.time()-t0
    if abs(got*1e9-want)>1e-5*V: return c,f"WRONG {got*1e9:.5f} for {want:.5f}",time.time()-t0
    k=run(d,"check","p"); x=run(d,"export","p","--out","p.stl")
    if not (k.get("ok") and x.get("ok")): return c,f"UNDRAWABLE check={k.get('ok')} stl={x.get('ok')}",time.time()-t0
    return c,"ok",time.time()-t0
cones=[(10,3),(10,8),(10,12),(10,20),(10,50),(5,100),(1,100)]
cs=[(R,H,cut,op,off) for R,H in cones for cut in("half","quarter") for op in("subtract","intersect") for off in(0,0.001,-0.001)]
with ThreadPoolExecutor(4) as ex: res=list(ex.map(case,cs))
got={c:(r,t) for c,r,t in res}
print("cone r x h, cut, op: on the axis | +0.001 mm | -0.001 mm")
for R,H in cones:
    for cut in("half","quarter"):
        for op in("subtract","intersect"): print(f"{R}x{H} {cut} {op}:"," | ".join(got[R,H,cut,op,o][0] for o in(0,0.001,-0.001)))
print("slowest",max((t,c) for c,_,t in res))
