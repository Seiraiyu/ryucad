#!/bin/bash
# wbranches.sh <bindir> <outdir> <display>: a repository with 2,500 commits and 150 remote branches, a window open, 12 edits each followed by reads
B=$(realpath $1); mkdir -p $2; O=$(realpath $2); export DISPLAY=:$3
export PATH=$B:$PATH HOME=$O/home XDG_RUNTIME_DIR=$O/run XDG_CONFIG_HOME=$O/home/.config XDG_CACHE_HOME=$O/home/.cache XDG_STATE_HOME=$O/home/.state RYUCAD_CACHE_DIR=$O/cache RYUCAD_APP_HEARTBEAT=1 LIBGL_ALWAYS_SOFTWARE=1 GIT_CONFIG_NOSYSTEM=1
export VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.json VK_DRIVER_FILES=/usr/share/vulkan/icd.d/lvp_icd.json; unset WAYLAND_DISPLAY RYUCAD_NO_DAEMON
mkdir -p $HOME $XDG_RUNTIME_DIR $O/proj; chmod 700 $XDG_RUNTIME_DIR; cd $O/proj; git init -q -b main .
python3 -I -c '
import sys
w=sys.stdout.write
for i in range(2500): w(f"commit refs/heads/main\nmark :{i+1}\ncommitter T <t@example.com> {1700000000+i} +0000\ndata 1\nx\n"+(f"from :{i}\n" if i else "")+"\n")
n=2501
for b in range(150):
    for k in range(3): w(f"commit refs/remotes/origin/b{b}\nmark :{n}\ncommitter T <t@example.com> {1710000000+n} +0000\ndata 1\ny\nfrom :{n-1 if k else 1+b*16}\n\n"); n+=1
' | git fast-import --quiet; git reset -q --hard
ryucad init --no-agents-md >/dev/null; ryucad part create p >/dev/null; ryucad feature add p box --id b --param x=10 --param y=10 --param z=10 >/dev/null
Xvfb $DISPLAY -screen 0 1400x900x24 >$O/xvfb.log 2>&1 & XV=$!; sleep 1; ryucad-app $O/proj >$O/app.out 2>&1 & A=$!
for i in $(seq 60); do L=$(find $O -name '*.log' | xargs -r grep -l "meshes [1-9][0-9]*, asked 0" 2>/dev/null | head -1); [ -n "$L" ] && break; sleep .3; done; sleep 1
python3 -I - <<'P'
import subprocess,time
r=lambda *a:subprocess.run(["ryucad",*a],capture_output=True)
r("part","list"); T=[]
for k in range(12):
    r("feature","edit","p","b","--param",f"x={11+k}"); m=0; e=time.time()+1.2
    while time.time()<e: t=time.time(); r("part","list"); m=max(m,time.time()-t); time.sleep(.02)
    T.append(round(m*1e3))
print("branches", subprocess.run("git branch -a | wc -l",shell=True,capture_output=True,text=True).stdout.strip(), "longest read after each edit, ms:", sorted(T), "median", sorted(T)[6])
P
kill $A; ryucad daemon stop >/dev/null 2>&1; sleep .3; kill $XV
