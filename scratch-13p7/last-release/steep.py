"""steep.py <ryucad>: #2351 on needle-like cones (r 1 mm), intersect, the box moved
along the axis by 0.001 and 0.01 mm. wrong = the whole box comes back."""
import json,math,os,subprocess,sys,tempfile
from concurrent.futures import ThreadPoolExecutor
B=os.path.realpath(sys.argv[1]); W=tempfile.mkdtemp(); E=dict(os.environ,RYUCAD_NO_DAEMON="1",RAYON_NUM_THREADS="1")
def run(d,*a):
    p=subprocess.run([B,*a],cwd=d,env=E,capture_output=True,text=True,timeout=50); return json.loads((p.stdout.strip() or p.stderr.strip()).splitlines()[-1])
def case(c):
    h,e=c; d=tempfile.mkdtemp(dir=W); subprocess.run(["git","init","-q","."],cwd=d); run(d,"init"); run(d,"part","create","p")
    x,y,z,z0=.075,.1145,.16*h,.24*h+e*1e-6
    run(d,"feature","add","p","cone","--param","radius=1 mm","--param",f"height={h} mm")
    run(d,"feature","add","p","box","--param",f"x={x} mm","--param",f"y={y} mm","--param",f"z={z!r} mm","--origin",f"0.6 mm,-0.05725 mm,{z0!r} mm")
    run(d,"feature","add","p","boolean","--op","intersect","--target","cone-1","--tool","box-1")
    if not run(d,"rebuild","p").get("ok"): return c,"refused"
    g=run(d,"mass","p")["result"]["volume"]["m3"]*1e9; n=300; s=0
    for i in range(n):
        for j in range(n): s+=min(z,max(0,h*(1-math.hypot(.6+(i+.5)*x/n,-.05725+(j+.5)*y/n))-z0))
    s*=x*y/n/n; return c,"right" if abs(g-s)<abs(x*y*z-s)/10 else "WRONG" if abs(g-x*y*z)<1e-9 else f"? {g} {s}"
E0={100:(-500,-700,-900),150:(-700,-1000,-1500),200:(-700,-1000,-1500,-2000),300:(-700,-1500,-2500),1000:(-2000,-5000,-9000)}
cs=sorted({(h,e+m) for h,es in E0.items() for e in es for m in (0,1000,-1000,10000,-10000)})
with ThreadPoolExecutor(5) as ex: R=dict(ex.map(case,cs))
print("h    at nm | as is | +0.001 -0.001 mm | +0.01 -0.01 mm")
for h,es in E0.items():
    for e in es: print(h,e,"|",R[h,e],"|",R[h,e+1000],R[h,e-1000],"|",R[h,e+10000],R[h,e-10000])
