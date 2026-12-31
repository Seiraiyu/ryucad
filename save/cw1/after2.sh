# after aim13: 1) 100 finished seeds again against the results saved on cox-worker-5; 2) main before and after #2523 on every row that differs
. /tmp/s2344/env.sh; S=/tmp/s2344; K=~/s2344-keep; export RAYON_NUM_THREADS=1
until grep -q AIM13-DONE $K/aim13.log; do sleep 20; done
grep -q 'AIM13-DONE error' $K/aim13.log && { echo "AFTER error: aim13 failed"; exit 1; }
cd $S/j2
python3 - <<'P'
import re,glob,random,os
K=os.path.expanduser('~/s2344-keep/'); r={}
for v in 'CD':
    r[v]={int(m[1]) for f in glob.glob(K+f'a13-orig/{v}-*') for l in open(f,errors='replace') if (m:=re.match(r'H A(\d+) U ',l))}
s=sorted(random.Random(7).sample(sorted(r['C']&r['D']),100))
for i in range(4): open(K+f'chk{i}','w').write('\n'.join(map(str,s[i::4]))+'\n')
P
printf '%s\n' "C 0" "C 1" "C 2" "C 3" "D 0" "D 1" "D 2" "D 3" | xargs -P4 -L1 sh -c 'J2ALL=1 J2LIST=a13/all LIST='$K'/chk$1 SHARD=0 PART=0 OF=1 PARTS=1 N=100000 '$S'/$0_zz_j2aim --nocapture 2>&1 | grep -a "^H \|panick" > '$K'/chkout-$0-$1'
for v in C D; do cat $K/a13-orig/$v-* | grep -a '^H ' | sort -u > $K/o; cat $K/chkout-$v-* | sort -u > $K/n; echo "CHECK $v rerun $(wc -l < $K/n) differing $(comm -13 $K/o $K/n | wc -l)"; done
echo AFTER-DONE; sleep 3
