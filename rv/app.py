# usage: app.py <main exe> <pr exe> <corpus dir>
import json,os,random,shutil,subprocess,sys,glob
M,P,C=map(os.path.abspath,sys.argv[1:4]); random.seed(2782)
os.environ["RYUCAD_CACHE_DIR"]="/tmp/rvcache"
env_n=dict(os.environ,RYUCAD_NO_DAEMON="1")
def run(exe,d,*a,env=env_n):
    r=subprocess.run([exe,*a],cwd=d,env=env,capture_output=True); return r.returncode,r.stdout
ok=bad=sets=refused=0; most=0; kinds={}
def same(d,*a):
    global ok,bad,most
    x,y=run(M,d,*a),run(P,d,*a)
    if x==y: ok+=1; most=max(most,len(x[1]))
    else:
        bad+=1; print("RV DIFFER",d,a,x[0],y[0],x[1][:300],y[1][:300])
    return x
for name in ["gearbox","radial-engine","printer-frame","enclosure","flat-pack-card","mfg-parts"]:
    d="/tmp/rvp/"+name; shutil.rmtree(d,ignore_errors=True); shutil.copytree(f"{C}/{name}",d)
    parts=sorted(os.listdir(d+"/parts")); asms=[p for p in parts if any(json.load(open(f)).get("type")=="instance" for f in glob.glob(f"{d}/parts/{p}/features/*.json"))]
    for a in asms[:1]:
        for top,below in (("rvsub",a),("rvtop","rvsub")):
            print("RV",name,top,run(M,d,"part","create",top,"--assembly")[0])
            f=f"{d}/parts/{top}/part.json"; j=json.load(open(f)); j["features"]=["one","two","three"]; open(f,"w").write(json.dumps(j,indent=2)+"\n"); os.makedirs(f"{d}/parts/{top}/features",exist_ok=True)
            for i,n in enumerate(j["features"]):
                open(f"{d}/parts/{top}/features/{n}.json","w").write(json.dumps({"format":4,"kind":"ryucad.feature","part":below,"pose":{"origin_m":[i*2,0,0],"x":[1,0,0],"z":[0,0,1]},"rev":"working","type":"instance"},indent=2)+"\n")
        asms+= ["rvsub","rvtop"]
    subprocess.run("git init -q; git add -A; git -c user.name=t -c user.email=t@example.com commit -q --no-verify -m a",shell=True,cwd=d)
    parts=sorted(os.listdir(d+"/parts"))
    faces={}
    for p in parts:
        c,o=run(M,d,"inspect",p); j=json.loads(o)
        if c or "result" not in j: continue
        faces[p]=[(b.get("solid") or b.get("feature"),f["name"]) for b in j["result"].get("bodies",[]) for f in b.get("faces",[])]
    draws={}
    for p in parts:
        c,o=same(d,"appearance",p); j=json.loads(o)
        if c==0: draws[p]=[s["solid"] for s in j["result"]["solids"]]
    for m in ("steel","oak"): run(M,d,"materials","set",m,"--density","7850 kg/m^3","--colour",random.choice(["#102030","#405060"]))
    print("RV",name,len(parts),"parts; assemblies",asms,"; solids drawn",{p:len(draws.get(p,[])) for p in asms})
    for step in range(60):
        p=random.choice(parts if random.random()<.5 or not asms else asms)
        how=random.random()
        if p in asms or how<.4:
            if not draws.get(p): continue
            s=random.choice(draws[p]); segs=s.split("/")
            ref=p+"/"+("/".join(segs[:random.randint(1,len(segs))]))
        elif how<.55: ref=p
        else:
            if not faces.get(p): continue
            a,b=random.choice(faces[p]); ref=f"{p}/{a or draws[p][0]}/{b}"
        what=random.choice([["--colour","#%06x"%random.randrange(1<<24)],["--opacity",random.choice(["0.5","0.25","1","0.3333"])],["--colour","#112233","--opacity","0.7"],["--no-colour"],["--clear"],["--material"],["--no-file-styles"]])
        if what[0]=="--no-file-styles": ref=p
        if random.random()<.1: run(M,d,"props","set",random.choice(parts),"material="+random.choice(["steel","oak"]))
        c,o=run(M,d,"colour",ref,*what); sets+=1
        if c: refused+=1; k=json.loads(o)["error"]["code"]; kinds[k]=kinds.get(k,0)+1; continue
        same(d,"appearance")
        for q in {p,random.choice(asms or parts),(asms or parts)[-1]}: same(d,"appearance",q)
        if step%10==0: same(d,"appearance","--rev","HEAD"); same(d,"appearance",p,"--rev","HEAD"); same(d,"appearance","nosuch"); same(d,"appearance","--pretty")
        if step%20==19: subprocess.run("git add -A; git -c user.name=t -c user.email=t@example.com commit -q --no-verify -m b",shell=True,cwd=d)
    # through the daemon too, whose answer keeps the text
    denv=dict(os.environ); got=[]
    for exe in (M,P):
        got.append([run(exe,d,"appearance",q,env=denv) for q in parts]+[run(exe,d,"appearance","--rev","HEAD",env=denv)]); run(exe,d,"daemon","stop",env=denv)
    print("RV",name,"daemon same" if got[0]==got[1] else "RV DIFFER by the daemon",len(got[0]))
print(f"RV {ok} answers the same, {bad} differ; longest {most} bytes; {sets} edits, {refused} refused {kinds}")
