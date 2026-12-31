# resumes aim13r.sh from a13/: seeds with all three results on a kernel are kept, the rest run, then the judging as before
. /tmp/s2344/env.sh; S=/tmp/s2344; export RAYON_NUM_THREADS=1; cd $S/j2
python3 - <<'P'
import re,glob,collections
for v in 'CD':
    r=collections.defaultdict(dict)
    for f in glob.glob(f'a13/{v}-*'):
        for l in open(f,errors='replace'):
            m=re.match(r'H A(\d+) ([SIU]) (refused|f\d+ [0-9a-f]{16})\n$',l)
            if m: r[int(m[1])][m[2]]=l
    full={k for k,x in r.items() if len(x)==3}; left=[k for k in range(15000) if k not in full]
    for i in range(6): open(f'a13/{v}-{i}','w').write(''.join(''.join(r[k][o] for o in 'SIU') for k in sorted(full) if k%6==i))
    for i in range(6): open(f'a13/left-{v}{i}','w').write('\n'.join(map(str,left[i::6]))+'\n')
    print(v,'done',len(full),'left',len(left))
P
[ "$1" = check ] && exit
xargs -P6 -L1 sh -c 'J2ALL=1 J2LIST=a13/all LIST=a13/left-$0$1 SHARD=0 PART=0 OF=1 PARTS=1 N=100000 '$S'/$0_zz_j2aim --nocapture 2>&1 | grep -a "^H \|panick" > a13/$0-r$1' < a13/jobs
sed -n '/^python3 - <<.P.$/,$p' $S/aim13r.sh > $S/aimjudge.sh; . $S/aimjudge.sh
