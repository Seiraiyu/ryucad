# the 242 layouts whose two kernels ran on different boxes: both again here, so every layout is compared on one box
S=/tmp/s2344; K=~/s2344-keep; export RAYON_NUM_THREADS=1; cd $S/j2; mkdir -p $K/mx; for i in 0 1; do awk "NR%2==$i" $K/mixed > $K/mx/s$i; done
printf '%s\n' "C 0" "C 1" "D 0" "D 1" | xargs -P4 -L1 sh -c 'J2ALL=1 J2LIST=a13/all LIST='$K'/mx/s$1 SHARD=0 PART=0 OF=1 PARTS=1 N=100000 nice '$S'/$0_zz_j2aim --nocapture 2>&1 | grep --line-buffered -a "^H \|panick" > '$K'/mx/$0-$1'
cat $K/mx/C-* | sort > $K/mx/C; cat $K/mx/D-* | sort > $K/mx/D
python3 - <<'P'
import os,re,collections
K=os.path.expanduser('~/s2344-keep/'); L=lambda v:{l[2:].rsplit(' ',l.count(' ')-2)[0] if 0 else ' '.join(l.split()[1:3]):' '.join(l.split()[3:]) for l in open(K+'mx/'+v)}
C,D=L('C'),L('D'); keys=set(open(K+'a13/keys').read().split('\n')); c=collections.Counter()
for k in C:
    a,b=C[k],D[k]; t='same refusal' if a==b=='refused' else 'same' if a==b else 'built->refused' if b=='refused' else 'OTHER'; c[t]+=1
    if (a!=b)!=(k in keys): print('CHANGED VERDICT',k,a,b)
print('rows',len(C),len(D),dict(c),'already among the 308:',sum(k in keys for k in C))
P
echo MIXED-DONE; sleep 3
