# Times a warm session's dry-run placement: ms per edit, with and without the record's gaps.
import json,subprocess,time,sys,os,glob,statistics
exe,d=sys.argv[1:3]; b=os.listdir(d+"/boards")[0]
p=subprocess.Popen([exe,"session","--stdio","--no-daemon","--dry-run","--allow-errors","--brief"],cwd=d,stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.DEVNULL,text=True,env=dict(os.environ,RAYON_NUM_THREADS="4",GIT_CEILING_DIRECTORIES="/tmp"))
n=0
def ask(m,q):
    global n; n+=1; t=time.time(); p.stdin.write(json.dumps({"jsonrpc":"2.0","id":n,"method":m,"params":q})+"\n"); p.stdin.flush()
    while True:
        v=json.loads(p.stdout.readline())
        if v.get("id")==n: return time.time()-t,v
f=sorted(glob.glob(d+f"/boards/{b}/vias/*.json"))[5]; j=json.load(open(f)); vid=os.path.basename(f)[:-5]
print(ask("board.drc",{"board":b})[0])
ts=[]
for i in range(int(sys.argv[3])):
    t,v=ask("board.via.move",{"board":b,"ask":{"via":vid,"to":[j["at"][0]+1000*(i%2+1),j["at"][1]]}}); ts.append(t)
    if i==0: print(str(v)[:400])
print(d.split("/")[-1],"median",round(statistics.median(ts)*1000),"min",round(min(ts)*1000)); p.stdin.close()
