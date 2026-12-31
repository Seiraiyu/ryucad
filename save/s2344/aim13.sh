. /tmp/s2344/env.sh; export CARGO_TARGET_DIR=/tmp/base-2344/target; S=/tmp/s2344
rm -f $S/[CD]_zz_j2aim
for x in "pick-2504 D" "base-013 C"; do set -- $x; touch $S/stampA; sleep 1; cd /tmp/$1; T=crates/ryukei/tests; cp -r $S/j2/j2 $S/j2/zz_j2aim.rs $T/; touch crates/ryukei/src/lib.rs
cargo test -p ryukei --release --test zz_j2aim --no-run -j6 2>&1 | grep '^error' -A9 | head -40
b=$(find $CARGO_TARGET_DIR/release/deps -name "zz_j2aim-*" -newer $S/stampA | grep -v '\.d$' | head -1); [ -n "$b" ] && cp $b $S/$2_zz_j2aim; rm -r $T/j2 $T/zz_j2aim.rs; echo "$1 $(git log -1 --format=%h) dirty:$(git status --short | wc -l)"; done
[ -x $S/C_zz_j2aim ] && [ -x $S/D_zz_j2aim ] || { echo "AIM13-DONE error: a kernel is missing"; sleep 2; exit; }
export RAYON_NUM_THREADS=1; cd $S/j2; rm -rf a13; mkdir a13; for i in 0 1 2 3 4 5; do for v in C D; do echo $v $i; done; done > a13/jobs
xargs -P6 -L1 sh -c 'J2ALL=1 J2LIST=none SHARD=$1 PART=$1 OF=6 PARTS=6 N=15000 '$S'/$0_zz_j2aim --nocapture 2>&1 | grep -a "^H \|panick" > a13/$0-$1' < a13/jobs
python3 - <<'P'
import glob,re,collections
def L(v):
    r={}
    for f in glob.glob(f'a13/{v}-*'):
        for l in open(f,errors='replace'):
            m=re.match(r'H (A\d+ [SIU]) (.*)',l)
            if m: r[m[1]]=m[2].strip()
            elif 'panick' in l: print('PANIC',v,l[:200])
    return r
C,D=L('C'),L('D'); c=collections.Counter(); w=[]
for k in C.keys()&D.keys():
    a,b=C[k],D[k]; t='same refusal' if a==b=='refused' else 'same' if a==b else 'built->refused' if b=='refused' else 'refused->built' if a=='refused' else 'other body'; c[t]+=1
    if a!=b: w.append(k)
print('C',len(C),'D',len(D),dict(c)); w.sort(key=lambda k:(int(k[1:].split()[0]),k))
open('a13/keys','w').write('\n'.join(w)+'\n'); s=sorted({int(k[1:].split()[0]) for k in w}); 
for i in range(6): open(f'a13/seeds{i}','w').write('\n'.join(map(str,s[i::6]))+'\n')
P
for v in C D; do for i in 0 1 2 3 4 5; do echo $v $i; done; done > a13/jobs2
xargs -P6 -L1 sh -c 'LIST=a13/seeds$1 J2LIST=a13/keys SHARD=0 PART=0 OF=1 PARTS=1 N=100000 '$S'/$0_zz_j2aim --nocapture 2>&1 | grep -a "^J2\|panick" > a13/j-$0-$1' < a13/jobs2
grep -aEh "J2 A[0-9]+ [SIU] \| (LOOK|RIGHT|[A-Z]+-NOMESH)" a13/j-* | sed 's/^J2 A\([0-9]*\) .*/\1/' | sort -un > a13/again; echo again $(wc -l < a13/again); for i in 0 1 2; do awk "NR%3==$i" a13/again > a13/ag$i; for v in C D; do echo $v $i; done; done > a13/jobs3
xargs -P4 -L1 sh -c 'CHORD=1e-7 NEARK=0.4 LIST=a13/ag$1 J2LIST=a13/keys SHARD=0 PART=0 OF=1 PARTS=1 N=100000 '$S'/$0_zz_j2aim --nocapture 2>&1 | grep -a "^J2\|panick" > a13/k-$0-$1' < a13/jobs3
echo AIM13-DONE; sleep 2
