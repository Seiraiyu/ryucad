# usage: names.sh <ryucad> <empty dir>: one plate, three flanges, only the sketch's ID differs
set -eu; R=$1; mkdir -p $2; cd $2; git init -q .; export RYUCAD_NO_DAEMON=1; $R init --unit mm --no-agents-md >/dev/null
P='-1.5,0 10.5,0 10.5,1.2 96.5,1.2 96.5,0 108.5,0 108.5,71.2 105,71.2 105,72.7 108.5,72.7 108.5,76 -1.5,76 -1.5,72.7 2,72.7 2,71.2 -1.5,71.2'
OPS=$(python3 -I -c "
import json,sys
P=[p.split(',') for p in '''$P'''.split()]; n=len(P)
print(json.dumps([{'op':'add','id':f'p{i}','type':'point','at':[x+' mm',y+' mm']} for i,(x,y) in enumerate(P)]+[{'op':'add','id':f'pl{i}','type':'line','start':f'p{i}','end':f'p{(i+1)%n}'} for i in range(n)]))")
for s in floor-outline a b c d e f g h i j k; do
 $R part create t-$s >/dev/null; $R feature add t-$s sketch --id $s --plane xy >/dev/null; $R sketch edit t-$s $s "$OPS" >/dev/null
 $R feature add t-$s base_flange --id sheet --sketch $s --thickness 1.5mm --radius 1.5mm --k-factor 0.44 >/dev/null
 $R inspect t-$s | python3 -I -c "
import json,sys
b=json.load(sys.stdin)['result']['bodies'][0]; v={x['name']:[1e3*c for c in x['point']] for x in b['vertices']}
up=[f['name'] for f in b['faces'] if f['surface']['type']=='plane' and abs(f['surface']['frame']['origin'][2]*1e3-1.5)<1e-6 and abs(f['surface']['frame']['z'][2])>.5][0]
def e(k,c):
  return [x['name'] for x in b['edges'] if all(abs(v[x[q]][k]-c)<1e-6 and abs(v[x[q]][2]-1.5)<1e-6 for q in('start','end')) and sum((a-d)**2 for a,d in zip(v[x['start']],v[x['end']]))>400][0]
print(up,e(0,108.5),e(0,-1.5),e(1,76))" > n; read U A B C < n
 f(){ o=t-$s/sheet; for x in $2; do set -- "$1" "$2" "$3" "${4:-} --edge $o/$x --side $o/$x=$o/$U"; done; $R feature add t-$s flange --id $1 --angle "90 deg" --length "$3" $4 | python3 -I -c "
import json,sys; a=json.load(sys.stdin); print('$s $1', 'ok' if a['ok'] else a['error']['code']+': '+a['error']['message'][:170])"; }
 f ends "$A $B" "31 mm"; f back "$C" "51 mm"
 $R rebuild t-$s | python3 -I -c "
import json,sys; a=json.load(sys.stdin); print('  rebuild $s', 'ok' if a['ok'] else 'FAILED '+str([f['id'] for p in a['error']['details']['parts'] for f in p['features'] if not f['ok']]))"
done
