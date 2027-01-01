#!/bin/bash
# f2424.sh <ryucad> <outdir>: #2424's repro, unite and subtract, and mesh/render of the hole project (#2360)
X=$(realpath $1); mkdir -p $2; cd $2; export RYUCAD_NO_DAEMON=1 RYUCAD_CACHE_DIR=$PWD/c; R=/home/stonelyd/rel13p7
for op in unite subtract; do mkdir $op; ( cd $op; "$X" init --no-agents-md; "$X" part create p; "$X" materials set al --density "2700 kg/m^3" --default
"$X" feature add p cone --param radius=10mm --param height=9.5mm
"$X" feature add p box --param x=30mm --param y=30mm --param z=78mm --origin -28.257073112180112mm,-15mm,-17.38007617423931mm --z 0.72499950246935629,0,0.68874938941474628 --x 0.68874938941474628,0,-0.72499950246935629
"$X" feature add p boolean --op $op --target cone-1 --tool box-1 ) >$op.log 2>&1; echo "#2424 $op: $(cd $op; "$X" mass p | cut -c1-1300)"; done
cp -r $R/scratch-13p7/projects/hole hole; cd hole
echo "mesh: $("$X" mesh cols --out ../m.json 2>&1 | python3 -I -c 'import json,sys; d=json.loads(sys.stdin.read()); print(d.get("ok"),json.dumps(d.get("warnings"))[:500],json.dumps(d.get("error"))[:300])')"
echo "render: $("$X" render cols --out ../r.png 2>&1 | python3 -I -c 'import json,sys; d=json.loads(sys.stdin.read()); print(d.get("ok"),json.dumps(d.get("warnings"))[:500],json.dumps(d.get("error"))[:300])')"
