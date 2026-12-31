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
# main: P before #2523, M after
for x in "420a1f36c^ P" "420a1f36c M"; do set -- $x; W=/tmp/main-$2; git -C /tmp/scr-2353 worktree add -q --detach $W $1 || exit 1
export CARGO_TARGET_DIR=$S/t-$2; cd $W; T=crates/ryukei/tests; cp -r $S/j2/j2 $S/j2/zz_j2aim.rs $T/
nice cargo test -p ryukei --release --test zz_j2aim --no-run -j4 2>&1 | grep '^error' -A9 | head -40
b=$(ls -t $CARGO_TARGET_DIR/release/deps/zz_j2aim-* | grep -v '\.d$' | head -1); cp $b $S/$2_zz_j2aim; done
sha256sum $S/[CDPM]_zz_j2aim; [ $(sha256sum $S/[CDPM]_zz_j2aim | cut -c1-64 | sort -u | wc -l) = 4 ] || { echo "AFTER error: kernels missing or the same"; exit 1; }
cd $S/j2; for v in P M; do for i in 0 1 2 3 4 5; do echo $v $i; done; done > $K/jobsM
nice xargs -P4 -L1 sh -c 'LIST=a13/seeds$1 J2LIST=a13/keys SHARD=0 PART=0 OF=1 PARTS=1 N=100000 '$S'/$0_zz_j2aim --nocapture 2>&1 | grep -a "^J2\|panick" > '$K'/m-$0-$1' < $K/jobsM
nice xargs -P4 -L1 sh -c 'J2ALL=1 LIST=a13/seeds$1 J2LIST=a13/keys SHARD=0 PART=0 OF=1 PARTS=1 N=100000 '$S'/$0_zz_j2aim --nocapture 2>&1 | grep -a "^H \|panick" > '$K'/mh-$0-$1' < $K/jobsM
echo AFTER-DONE; sleep 3
