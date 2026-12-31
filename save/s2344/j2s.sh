# the rows not settled by the first pass, again with the mended judge
S=/tmp/s2344; cd $S/j2; rm -rf two; mkdir two; export RAYON_NUM_THREADS=1
python3 -I - <<'P'
import re,io,contextlib
src=open('/tmp/s2344/j2t.py').read().split("tot=")[0]; exec(src)
import collections
rows=collections.defaultdict(set)
for (v,k,key),r in R.items():
    if r!='refused' and r.split()[0] not in ('RIGHT','WRONG') : rows[k].add(key)
for x in open(O+'mt.keys').read().split('\n'):
    if x: rows['mt'].add(x)
rows['aim']|={'A4553 S','A4553 I','A14218 U','A14597 U'}
pts=[l.split() for l in open('/tmp/s2344/jpts')]
open(O+'pts','w').write(''.join(f'{k}|{p[1]} {p[2]} {p[3]}\n' for k in rows['mt'] for p in pts if k.startswith('MT'+p[0]+' ')))
for k,v in rows.items():
    v=sorted(v); n=5
    for i in range(n):
        if v[i::n]: open(f'{O}two/{k}.k.{i}','w').write('\n'.join(v[i::n])+'\n')
    print(k,len(v))
P
for v in BJ NJ; do for f in $(cd two; ls | grep '\.k\.'); do echo $v $f; done; done > jobs2
sed 's/^xargs/&/;/^xargs/!d' $S/j2r.sh | sed 's#out/#two/#g;s/< jobs$/< jobs2/' > two.sh; J2PTS=pts bash two.sh; echo TWO-DONE; sleep 2
