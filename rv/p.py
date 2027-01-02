# kills, two imports at once, a failing write, saves meanwhile: for a ryueda binary
import os,sys,json,random,subprocess,shutil,time,collections,hashlib
X,mode,seed,secs=sys.argv[1],sys.argv[2],int(sys.argv[3]),float(sys.argv[4]); g=random.Random(seed)
SRC=os.environ["RV_SRC"]
D=f"/tmp/g43/{os.path.basename(X)}-{mode}-{seed}"; shutil.rmtree(D,ignore_errors=True); os.makedirs(D+"/kicad")
E=dict(os.environ,RYUEDA_NO_DAEMON="1",GIT_CEILING_DIRECTORIES="/tmp",RYUEDA_ID_SEED="stopped")
for f in os.listdir(SRC): 
    if os.path.isfile(SRC+"/"+f): shutil.copy(SRC+"/"+f,D+"/kicad/"+f)
b=D+"/kicad/ryu_demo.kicad_pcb"; t=open(b).read().rstrip(); N=3000
def board(path,shift):
    L="".join(f'\t(gr_line (start {105+i%50} {101+i//50}.{1+shift}) (end {105+i%50}.5 {101+i//50}.1) (stroke (width 0.1) (type default)) (layer "F.SilkS") (uuid "00000000-0000-4000-8000-{i:012}"))\n' for i in range(N)); open(path,"w").write(t[:-1]+L+")\n")
board(b,0); shutil.copytree(D+"/kicad",D+"/kicad2"); board(D+"/kicad2/ryu_demo.kicad_pcb",5)
run=lambda root,*a: subprocess.run([X,*a],cwd=root,env=E,capture_output=True,text=True)
os.makedirs(D+"/empty"); run(D+"/empty","init"); imp=lambda k="kicad":["import","design",f"{D}/{k}/ryu_demo.kicad_pro"]
def files(r):
    o={}
    for a,d,f in os.walk(r):
        for x in f: p=os.path.join(a,x); o[os.path.relpath(p,r)]=open(p,"rb").read()
    return o
tmp=lambda p: os.path.basename(p).startswith(".") and p.endswith(".tmp")
def proj(n): r=f"{D}/{n}"; shutil.copytree(D+"/empty",r); return r
def chk(r):
    o=run(r,"check"); 
    try: v=json.loads(o.stdout)
    except Exception: return "nojson"
    d=v.get("result") or v["error"].get("details",{}).get("report",{}) ; return ("ok" if v["ok"] else "err")+":"+",".join(sorted({f["code"] for f in d.get("faults",[])})[:4])
w=proj("whole"); t0=time.time(); o=run(w,*imp()); el=time.time()-t0; whole=files(w); empty=files(D+"/empty"); wc=chk(w)
rec="imports/ryu_demo.json"; c=collections.Counter(); ex={}; print("whole",len(whole),"files",round(el,2),"s check",wc); n=0; T=time.time()
def note(k,v): c[k]+=1; ex.setdefault(k,v)
while time.time()-T<secs:
    n+=1; r=proj(f"r{n}")
    if mode=="kill":
        p=subprocess.Popen([X,*imp()],cwd=r,env=E,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL); time.sleep(el*g.uniform(.3,1.0)); p.kill(); p.wait()
        L=files(r); real={k:v for k,v in L.items() if not tmp(k)}; nt=len(L)-len(real); new=set(real)-set(empty)
        torn=[k for k,v in real.items() if v not in (whole.get(k),empty.get(k))]
        if torn: note("TORN",(r,torn[:3]))
        st="nothing" if not new and not nt else "all" if set(real)==set(whole) else "part"; c[st]+=1
        if nt: c["with temporaries"]+=1; c["most temporaries"]=max(c["most temporaries"],nt)
        if rec in real and set(whole)-set(real)-{k for k in whole if "/" not in k or k.startswith("imports/")}: note("RECORD EARLY",r)
        if st=="part":
            k=chk(r); d=any(x.startswith("designs/") for x in new); c[f"check design={d} {k}"]+=1
            g1=subprocess.run(["git","init","-q"],cwd=r); subprocess.run(["git","add","-A"],cwd=r); z=subprocess.run(["git","ls-files"],cwd=r,capture_output=True,text=True).stdout.split("\n"); c["git add takes temporaries"]+=any(tmp(x) for x in z); shutil.rmtree(r+"/.git")
            a=run(r,*imp()); 
            try: v=json.loads(a.stdout)
            except Exception: note("NOJSON",(r,a.stdout[:200],a.stderr[:200])); continue
            if v["ok"]:
                F=files(r); df=[x for x in set(F)|set(whole) if F.get(x)!=whole.get(x) and x!=rec]; c["again ok"]+=1
                if df: note("AGAIN DIFFERS",(r,df[:4])); c["differs left temps"]+=all(tmp(x) for x in df)
                elif chk(r)!=wc: note("CHECK DIFFERS",r)
            else: c["again refused "+v["error"]["code"]]+=1; ex.setdefault("refused",v["error"]["message"][:200]); 
    if mode=="two" or mode=="two2":
        ps=[]
        for k in ("kicad","kicad2" if mode=="two2" else "kicad"): ps.append(subprocess.Popen([X,*imp(k)],cwd=r,env=E,stdout=subprocess.PIPE,stderr=subprocess.DEVNULL,text=True)); time.sleep(el*g.choice([0,0,.05,.1,.3]))
        oo=[json.loads(p.communicate()[0]) for p in ps]; a=[("ok" if v["ok"] else v["error"]["code"]) for v in oo]; c["answers "+"/".join(sorted(a))]+=1
        for v in oo:
            if not v["ok"]: ex.setdefault(v["error"]["code"],v["error"]["message"][:160])
        L=files(r); nt=sum(map(tmp,L)); real={k for k in L if not tmp(k)}; 
        if nt: note("temporaries left",r)
        bad=[k for k in real if k.endswith(".json") and not L[k].strip().endswith(b"}")]
        if bad: note("TORN",(r,bad[:3]))
        if mode=="two":
            miss=set(whole)-real; c["whole" if not miss else "missing files"]+=1
            if miss and "ok" in a: note("ANSWERED OK, FILES MISSING",(r,sorted(miss)[:4]))
            df=[k for k in real if k in whole and L[k]!=whole[k] and k!=rec]; 
            if df: note("DIFFERS",(r,df[:3]))
        elif rec in real:
            H=json.loads(L[rec]).get("written",{}); wr=[k for k,h in H.items() if k not in real]; 
            if wr: note("RECORD NAMES A MISSING FILE",(r,wr[:3]))
    if mode=="full":
        lim=g.randint(3,el and 400)
        a=subprocess.run(["bash","-c",f'ulimit -n {g.choice([24,32,40,64])}; exec "$@"',"x",X,*imp()],cwd=r,env=E,capture_output=True,text=True)
        try: v=json.loads(a.stdout); c["ok" if v["ok"] else v["error"]["code"]]+=1
        except Exception: c["nojson "+a.stderr[:60]]+=1
        L=files(r); c["temporaries left"]+=any(map(tmp,L))
    if not any(isinstance(v,(tuple,str)) and r in str(v) for v in ex.values()): shutil.rmtree(r)
print(os.path.basename(X),mode,seed,"rounds",n); [print("  ",v,k) for k,v in sorted(c.items())]; [print("   ex",k,str(v)[:330]) for k,v in ex.items()]
