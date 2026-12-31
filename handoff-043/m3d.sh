#!/bin/bash
# m3d.sh RYUEDA: a model whose meshing fails once; is it tried again?
E=$1; X=$(ls -d $HOME/rv2266-mine/cadrel/*/ryucad); W=$(mktemp -d $HOME/rv2266-mine/m3d/XXXX); T=$HOME/rv2266-mine/pick/crates/ryueda/tests/data
export XDG_CACHE_HOME=$W/cache RYUEDA_CACHE_DIR=$W/cache RYUCAD_EXE=$W/ryucad
cp -r $T/cli-fixtures/buck-board $W/p; cd $W/p/board; mkdir -p library/models; cp $T/models/{box_2x2x1,box_1x2x3,cyl_5x10}.step library/models/
printf '#!/bin/sh\nif [ -f %s/fail ] && [ "$1" = mesh ]; then echo passing trouble >&2; exit 1; fi\nexec %s "$@"\n' $W $X > $W/ryucad; chmod +x $W/ryucad
python3 -I - <<'P'
import json
H=json.load(open(__import__('os').path.expanduser('~/rv2266-mine/m3d-hashes.json')))
for f,m in dict(l_srn6045="box_2x2x1",hsop8_ep="box_1x2x3",c_0603="cyl_5x10",c_0805="cyl_5x10",c_1206="cyl_5x10").items():
    p=f'library/footprints/{f}.json'; v=json.load(open(p))
    v['models']=[{"model":{"step":{"path":f"library/models/{m}.step","blake3":H[m]}}}]; json.dump(v,open(p,'w'),indent=2,sort_keys=True)
P
B=mi637mewmf
s() { for i in $(seq 20); do a=$($E board model3d $B); echo "$a" | jq -e '[.result.meshes[]?|select(.state=="pending")]|length==0' >/dev/null && break; sleep 0.5; done; echo "$1: $(echo "$a" | jq -c 'if .ok then {states:([.result.meshes[].state]|group_by(.)|map({(.[0]):length})|add), placeholders:([.result.parts[]|.placeholder.reason//empty]|group_by(.)|map({(.[0]):length})|add), err:([.result.meshes[].error.code//empty]|unique)} else .error end' | cut -c1-500)"; }
$E --version | jq -c .result.ryueda
touch $W/fail; s "1 ryucad failing"
rm $W/fail; s "2 ryucad well again, asked again"; sleep 2; s "3 asked once more"
$E daemon stop | cut -c1-120; s "4 after daemon stop"
$E daemon stop >/dev/null
