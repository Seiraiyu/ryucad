S=/tmp/s2344; cd $S/j2; export RAYON_NUM_THREADS=2
while pgrep -f h2j.sh >/dev/null; do sleep 5; done
rm -rf h2w; mkdir h2w; grep -aE "J2 L[0-9]+ [SIU] \| (LOOK|[A-Z]+-NOMESH)|panick" h2v/* | sed 's/^h2v.\([BN]\)-\([0-9]\)-\([0-9]*\):.*/\1 \2 \3/' | sort -u > jobsw; cat jobsw | wc -l
xargs -P3 -L1 sh -c 'env CHORD=1e-7 NEARK=0.4 SHOW=1 PARTS=12 N=6000 LO=50 HI=10000 DNM=1200 J2LIST=h2v/keys-$1 BODY=$1 ONLY=$2 timeout 900 '$S'/$0J_l2 --nocapture 2>/dev/null | grep -a "J2 \|L2 \|  P " | sed "s/^/b$1 /" > h2w/$0-$1-$2' < jobsw
echo H2K-DONE; sleep 2
