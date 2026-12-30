"""Replays a list of ryueda commands: replay.py <ryueda> <project> <script.bin>."""
import subprocess,sys
exe,p,f=sys.argv[1:4]; n=bad=0
for c in open(f,encoding="utf8").read().split("\x1e"):
    if not c: continue
    r=subprocess.run([exe,"-C",p,*c.split("\x1f")],capture_output=True,text=True); n+=1
    if r.returncode: bad+=1; print(n,c.replace("\x1f"," ")[:200],r.stdout[:300])
print(n,"commands",bad,"failed")
