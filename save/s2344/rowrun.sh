# every changed row under the narrower rule: N on main's, PN on 0.13's
cd /tmp/s2344; rm -rf nr; mkdir nr
python3 - <<'P'
import re
for f in('BL','QP'):
    R=[l.rstrip('\n').split('\t') for l in open(f'diff-{f}.txt')]
    open(f'lrt{f}','w').write('\n'.join(sorted({re.match(r'T(\d+)',r[2])[1] for r in R if r[0]=='rt'},key=int))+'\n')
    open(f'lty{f}','w').write('\n'.join(sorted({re.match(r'T(\d+)',r[2])[1] for r in R if r[0]=='ty'},key=int))+'\n')
    open(f'lsph{f}','w').write('\n'.join(r[2] for r in R if r[0]=='sph')+'\n')
    open(f'mt{f}','w').write(' '.join(sorted({re.search(r'MT(\d+)',r[2])[1] for r in R if r[0]=='mt'},key=int)))
P
J=$( for p in "BL N" "QP PN"; do set -- $p; f=$1; v=$2
 split -n r/5 lsph$f nr/sph$f.; for q in nr/sph$f.??; do echo "LIST=$q ./${v}_sph --nocapture 2>/dev/null | grep -a ^RES > nr/o-sph-$v-${q##*.}"; done
 split -n r/4 lrt$f nr/rt$f.; for q in nr/rt$f.??; do echo "PART=0 N=40000 LIST=$q ./${v}_rtj --nocapture 2>/dev/null | grep -a ^J > nr/o-rt-$v-${q##*.}"; done
 for i in 0 1 2 3 4 5 6 7 8 9 10 11; do echo "PART=$i PARTS=12 ./${v}_swallow --nocapture 2>&1 | grep -a -o 'RVC.*' > nr/o-sw-$v-$i"; done
 echo "PARTS=1 LIST=mt$f ./${v}_mt --nocapture | grep -a ^MT > nr/o-mt-$v"
 echo "./${v}_lost_cuts > nr/o-lost-$v 2>&1; ./${v}_tolerant_booleans > nr/o-tol-$v 2>&1"; done )
echo "$J" | RAYON_NUM_THREADS=1 xargs -P5 -d '\n' -I{} sh -c '{}'
echo ROWS-DONE; sleep 3
