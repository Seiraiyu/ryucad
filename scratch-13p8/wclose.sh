#!/bin/bash
# wclose.sh <bindir> <outdir> <display> <wait|stay|leave>: an undo sent while another process has the project's lock, then Ctrl+Q
B=$(realpath $1); mkdir -p $2; O=$(realpath $2); export DISPLAY=:$3; W=$4
export PATH=$B:$PATH HOME=$O/home XDG_RUNTIME_DIR=$O/run XDG_CONFIG_HOME=$O/home/.config XDG_CACHE_HOME=$O/home/.cache XDG_STATE_HOME=$O/home/.state RYUCAD_CACHE_DIR=$O/cache RYUCAD_APP_HEARTBEAT=1 LIBGL_ALWAYS_SOFTWARE=1
export VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.json VK_DRIVER_FILES=/usr/share/vulkan/icd.d/lvp_icd.json; unset WAYLAND_DISPLAY RYUCAD_NO_DAEMON
mkdir -p $HOME $XDG_RUNTIME_DIR $O/proj; chmod 700 $XDG_RUNTIME_DIR; cd $O/proj
r() { ryucad "$@" >/dev/null 2>>$O/cli.err; }; rad() { ryucad feature show p b | python3 -I -c 'import json,sys;print(json.load(sys.stdin)["result"]["params"]["x"]["value"])'; }
r init --no-agents-md; r part create p; r feature add p box --id b --param x=10 --param y=10 --param z=10
Xvfb $DISPLAY -screen 0 1400x900x24 >$O/xvfb.log 2>&1 & XV=$!; sleep 1
ryucad-app $O/proj >$O/app.out 2>&1 & A=$!
log() { find $O/home $O/run $O/proj -name '*.log' 2>/dev/null | xargs -r grep -l "asked" 2>/dev/null | head -1; }
for i in $(seq 60); do L=$(log); [ -n "$L" ] && tail -1 "$L" | grep -q "meshes [1-9][0-9]*, asked 0" && break; sleep .3; done; sleep 2
r feature edit p b --param x=25; I=$(xdotool search --onlyvisible --name ryucad | head -1); xdotool windowfocus $I; sleep .2; xdotool mousemove ${MODE:-564} 42; sleep .3; xdotool mousedown 1; sleep .1; xdotool mouseup 1; sleep 8; echo "$W: agent set $(rad)"
shot() { xwd -root -silent -out $O/$1.xwd && python3 -I /home/stonelyd/rel13p7/x/shot.py $O/$1.xwd $O/$1.png; }
python3 -I - $O/run 12 <<'P' &
import fcntl,glob,json,os,sys,time
l=glob.glob(sys.argv[1]+'/**/*.write.lock',recursive=True)
if not l: print('no write lock in this version')
else:
    f=open(l[0],'r+'); fcntl.flock(f,fcntl.LOCK_EX); open(l[0][:-len('.write.lock')]+'.writer','w').write(json.dumps({'pid':os.getpid(),'method':'import'}))
time.sleep(int(sys.argv[2]))
P
H=$!; sleep .7; I=$(xdotool search --onlyvisible --name ryucad | head -1); xdotool windowfocus $I; sleep .2; xdotool mousemove 1250 720; sleep .3; xdotool mousemove 1255 722; sleep .3; xdotool mousedown 1; sleep .1; xdotool mouseup 1; sleep .3; shot clicked; xdotool key --clearmodifiers ctrl+q; sleep 1; kill -0 $A 2>/dev/null && echo "1 s after the close: open" || echo "1 s after the close: gone"
sleep 3; shot asked; case $W in stay) xdotool key Escape;; leave) xdotool key Tab; sleep .3; xdotool key space;; esac
sleep 1; kill -0 $A 2>/dev/null && echo "after the choice: open" || echo "after the choice: gone"; wait $H; sleep 3
kill -0 $A 2>/dev/null && echo "lock freed, 3 s later: open" || echo "lock freed, 3 s later: gone"; echo "x is now $(rad)"; shot end
kill $A 2>/dev/null; r daemon stop; sleep .3; kill $XV
