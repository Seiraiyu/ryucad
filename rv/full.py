# an import onto a disk that fills part way, then given room and imported again
import os,sys,json,random,subprocess,shutil,collections
X,seed,N=sys.argv[1],int(sys.argv[2]),int(sys.argv[3]); g=random.Random(seed); SRC=os.environ["RV_SRC"]
B=f"/tmp/full/{os.path.basename(X)}"; os.makedirs(B+"/kicad"); E=dict(os.environ,RYUEDA_NO_DAEMON="1",GIT_CEILING_DIRECTORIES="/tmp:/mnt",RYUEDA_ID_SEED="stopped")
for f in os.listdir(SRC):
    if os.path.isfile(SRC+"/"+f): shutil.copy(SRC+"/"+f,B+"/kicad/"+f)
b=B+"/kicad/ryu_demo.kicad_pcb"; t=open(b).read().rstrip()
open(b,"w").write(t[:-1]+"".join(f'\t(gr_line (start {105+i%50} {101+i//50}.1) (end {105+i%50}.5 {101+i//50}.1) (stroke (width 0.1) (type default)) (layer "F.SilkS") (uuid "00000000-0000-4000-8000-{i:012}"))\n' for i in range(1500))+")\n")
run=lambda r,*a: subprocess.run([X,*a],cwd=r,env=E,capture_output=True,text=True)
imp=["import","design",b.replace("_pcb","_pro")]
tmp=lambda p: os.path.basename(p).startswith(".") and p.endswith(".tmp")
def files(r):
    o={}
    for a,d,f in os.walk(r):
        for x in f: p=os.path.join(a,x); o[os.path.relpath(p,r)]=open(p,"rb").read()
    return o
os.makedirs(B+"/empty"); run(B+"/empty","init"); empty=files(B+"/empty"); shutil.copytree(B+"/empty",B+"/w"); run(B+"/w",*imp); whole=files(B+"/w")
pages=lambda F:sum((len(v)+4095)//4096+1 for v in F.values()); lo,hi=pages(empty)+10,int(pages(whole)*1.15)+40
c=collections.Counter(); ex={}; rec="imports/ryu_demo.json"; M=f"/mnt/{os.path.basename(X)}"; sh=lambda s: subprocess.run(s,shell=True,check=True)
def note(k,v): c[k]+=1; ex.setdefault(k,v)
sh(f"sudo mkdir -p {M}")
for n in range(N):
    sz=g.randint(lo,hi)*4; sh(f"sudo mount -t tmpfs -o size={sz}k,mode=777 t {M}"); r=M+"/p"
    try:
        shutil.copytree(B+"/empty",r); a=run(r,*imp)
        try:
            v=json.loads(a.stdout); k="ok" if v["ok"] else v["error"]["code"]
            if not v["ok"]: ex.setdefault(k,v["error"]["message"][:200])
        except ValueError: k="NOJSON"; ex.setdefault(k,(a.returncode,a.stdout[:200],a.stderr[:300]))
        c["first "+k]+=1; L=files(r); real={x:y for x,y in L.items() if not tmp(x)}; c["temporaries left"]+=len(real)!=len(L)
        torn=[x for x,y in real.items() if y not in (whole.get(x),empty.get(x))]
        if torn: note("TORN",(k,torn[:4]))
        if k=="ok" and set(whole)-set(real): note("OK BUT MISSING",sorted(set(whole)-set(real))[:4])
        if rec in real and [x for x in whole if x not in real]: note("RECORD WITH MISSING",[x for x in whole if x not in real][:4])
        c["part written"]+=(k!="ok" and len(real)>len(empty))
        sh(f"sudo mount -o remount,size=200M {M}"); a=run(r,*imp); v=json.loads(a.stdout); k2="ok" if v["ok"] else v["error"]["code"]; c["again "+k2]+=1
        if k2!="ok": ex.setdefault("again "+k2,v["error"]["message"][:250])
        F=files(r); d=[x for x in set(F)|set(whole) if F.get(x)!=whole.get(x) and x!=rec]
        if k2=="ok" and d: note("AGAIN: only temporaries over" if all(map(tmp,d)) else "AGAIN DIFFERS",d[:4])
    finally: sh(f"sudo umount {M}")
print(os.path.basename(X),"full disk",N,"whole",len(whole),"pages",lo,hi); [print("  ",v,k) for k,v in sorted(c.items())]; [print("   ex",k,str(v)[:400]) for k,v in ex.items()]
# temporaries lying about in, and committed with, a whole project
w=B+"/w"; q=lambda *a:(lambda o:(o.returncode,o.stdout.replace(w,"")))(run(w,*a)); cmds=[["check"],["doctor"],["board","check","ryu_demo"],["library","list"]]
git=lambda m: subprocess.run(f"git init -q; git add -A; git -c user.name=a -c user.email=a@b commit -qm {m}",shell=True,cwd=w)
git("a"); pre=[q(*a) for a in cmds]
for x in [x for x in whole if x.endswith(".json")]: p=os.path.join(w,os.path.dirname(x),"."+os.path.basename(x)+".tmp"); open(p,"w").write('{"torn')
post=[q(*a) for a in cmds]; print("temporaries lying about, same answer:",[(a,x==y,x[0]) for a,x,y in zip(cmds,pre,post)])
git("b"); post=[q(*a) for a in cmds]; print("committed, same answer:",[(a,x==y,y[0]) for a,x,y in zip(cmds,pre,post)],"tracked",subprocess.run("git ls-files | grep -c '\\.tmp$'",shell=True,cwd=w,capture_output=True,text=True).stdout.strip())
for a,x,y in zip(cmds,pre,post):
    if x!=y: print(a,x[1][:300],"\n-->",y[1][:600])
