#!/bin/bash
# w2281.sh <bindir> <project> <outdir> <display>: the window opened, its daemon killed as the meshes load, then watched
B=$(realpath $1); P=$(realpath $2); mkdir -p $3; O=$(realpath $3); export DISPLAY=:$4
export PATH=$B:$PATH HOME=$O/home XDG_RUNTIME_DIR=$O/run XDG_CONFIG_HOME=$O/home/.config XDG_CACHE_HOME=$O/home/.cache XDG_STATE_HOME=$O/home/.state RYUCAD_CACHE_DIR=$O/cache RYUCAD_APP_HEARTBEAT=1 LIBGL_ALWAYS_SOFTWARE=1
export VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.json
mkdir -p $HOME $XDG_RUNTIME_DIR; chmod 700 $XDG_RUNTIME_DIR; unset WAYLAND_DISPLAY
cp -r $P $O/proj; cd $O/proj
Xvfb $DISPLAY -screen 0 1400x900x24 >$O/xvfb.log 2>&1 & XV=$!; sleep 1
ryucad-app $O/proj >$O/app.out 2>&1 & A=$!
log() { find $O/home $O/run $O/proj -name '*.log' 2>/dev/null | xargs -r grep -l "asked" 2>/dev/null | head -1; }
# the daemon runs 4 ms in every 100, until the window waits for meshes and has none
for i in $(seq 200); do D=$(pgrep -f "^$B/ryucad .*daemon|^$B/ryucad daemon" | head -1); [ -n "$D" ] && break; sleep .01; done
echo "daemon $D: $(tr '\0' ' ' </proc/$D/cmdline)"
for i in $(seq 700); do kill -STOP $D; sleep .09; L=$(log); [ -n "$L" ] && tail -1 "$L" | grep -q "meshes 0, asked [1-9]" && break; kill -CONT $D; sleep .004; done
echo "before: $(grep asked "$L" | tail -1 | cut -d' ' -f3-)"
kill -9 $D; echo killed
for i in 1 2 3 4 5 6; do sleep ${STEP:-3}; echo "after $((i*${STEP:-3})) s: $(grep asked "$L" | tail -1 | cut -d' ' -f3-)"; done
xwd -root -silent -out $O/s.xwd && python3 -I /home/stonelyd/rel13p7/x/shot.py $O/s.xwd $O/s.png
kill $A; ryucad daemon stop >/dev/null 2>&1; sleep .5; kill $XV; echo "log $L"
