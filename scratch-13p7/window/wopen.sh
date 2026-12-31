#!/bin/bash
# wopen.sh <bindir> <project> <outdir> <display> [xdotool args]: the window opened, clicked, photographed
B=$(realpath $1); P=$(realpath $2); mkdir -p $3; O=$(realpath $3); export DISPLAY=:$4
export PATH=$B:$PATH HOME=$O/home XDG_RUNTIME_DIR=$O/run XDG_CONFIG_HOME=$O/home/.config XDG_CACHE_HOME=$O/home/.cache XDG_STATE_HOME=$O/home/.state RYUCAD_CACHE_DIR=$O/cache RYUCAD_APP_HEARTBEAT=1 LIBGL_ALWAYS_SOFTWARE=1
export VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.json
mkdir -p $HOME $XDG_RUNTIME_DIR; chmod 700 $XDG_RUNTIME_DIR; unset WAYLAND_DISPLAY
cp -r $P $O/proj; cd $O/proj
Xvfb $DISPLAY -screen 0 1400x900x24 >$O/xvfb.log 2>&1 & XV=$!; sleep 1
ryucad-app $O/proj >$O/app.out 2>&1 & A=$!
log() { find $O/home $O/run $O/proj -name '*.log' 2>/dev/null | xargs -r grep -l "asked" 2>/dev/null | head -1; }
for i in $(seq 60); do L=$(log); [ -n "$L" ] && tail -1 "$L" | grep -q "meshes [1-9][0-9]*, asked 0" && break; sleep .3; done; sleep 4
grep asked "$L" | tail -1 | cut -d' ' -f3-; shift 4; [ $# -gt 0 ] && xdotool "$@" && sleep 2
xwd -root -silent -out $O/s.xwd && python3 -I /home/stonelyd/rel13p7/x/shot.py $O/s.xwd $O/s.png
kill $A; ryucad daemon stop >/dev/null 2>&1; sleep .5; kill $XV; echo "log $L"
