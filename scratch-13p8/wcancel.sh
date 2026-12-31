#!/bin/bash
# wcancel.sh <bindir> <project> <outdir> <display> <none|cancel> [seconds]: a slow model opened, Cancel pressed in the status line, meshes watched
B=$(realpath $1); P=$(realpath $2); mkdir -p $3; O=$(realpath $3); export DISPLAY=:$4; C=$5; N=${6:-30}
export PATH=$B:$PATH HOME=$O/home XDG_RUNTIME_DIR=$O/run XDG_CONFIG_HOME=$O/home/.config XDG_CACHE_HOME=$O/home/.cache XDG_STATE_HOME=$O/home/.state RYUCAD_CACHE_DIR=$O/cache RYUCAD_APP_HEARTBEAT=1 LIBGL_ALWAYS_SOFTWARE=1 RAYON_NUM_THREADS=${T:-1}
export VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.json VK_DRIVER_FILES=/usr/share/vulkan/icd.d/lvp_icd.json; unset WAYLAND_DISPLAY RYUCAD_NO_DAEMON
mkdir -p $HOME $XDG_RUNTIME_DIR; chmod 700 $XDG_RUNTIME_DIR; cp -r $P $O/proj; cd $O/proj
Xvfb $DISPLAY -screen 0 1400x900x24 >$O/xvfb.log 2>&1 & XV=$!; sleep 1; ryucad-app $O/proj >$O/app.out 2>&1 & A=$!
log() { find $O/home $O/run $O/proj -name '*.log' 2>/dev/null | xargs -r grep -l "asked" 2>/dev/null | head -1; }; line() { grep -o 'meshes [0-9]*, asked [0-9]*' "$L" | tail -1; }
shot() { xwd -root -silent -out $O/$1.xwd && python3 -I /home/stonelyd/rel13p7/x/shot.py $O/$1.xwd $O/$1.png; }
for i in $(seq 350); do L=$(log); [ -n "$L" ] && line | grep -q "asked [1-9]" && break; sleep .1; done; t0=$(date +%s.%N); [ $C = none ] && shot loading; echo "loading: $(line)"
if [ $C = cancel ]; then xdotool mousemove ${CX:-640} ${CY:-787}; sleep .3; xdotool mousedown 1; sleep .1; xdotool mouseup 1; sleep 1; shot cancelled; fi
for i in $(seq $N); do sleep 1; line | grep -q "asked 0" && break; done; echo "$C: idle after $(python3 -c "import time;print(round(time.time()-$t0,1))") s: $(line)"; sleep 3; echo "3 s later: $(line)"; shot end
kill $A; ryucad daemon stop >/dev/null 2>&1; sleep .3; kill $XV
