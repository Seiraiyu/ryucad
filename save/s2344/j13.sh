S=/tmp/s2344; cd $S/j2; rm -rf v13 w13; mkdir v13 w13; H="PARTS=12 N=6000 LO=50 HI=10000 DNM=1200"
for b in 0 1 2 3; do awk -v b=$b '$1==b{print "L"$2" "$3}' $S/h2diff13.txt | sort -u > v13/keys-$b; done
cut -d' ' -f1,2 $S/h2diff13.txt | sort -u > jobs13
export RAYON_NUM_THREADS=1
xargs -P6 -L1 sh -c 'env '"$H"' J2LIST=v13/keys-$0 BODY=$0 ONLY=$1 timeout 600 '$S'/C_zz_j2l2 --nocapture 2>/dev/null | grep -a "J2 \|L2 " | sed "s/^/b$0 /" > v13/r-$0-$1' < jobs13
grep -aE "J2 L[0-9]+ [SIU] \| (LOOK|RIGHT|[A-Z]+-NOMESH)" v13/r-* | sed 's/^v13.r-\([0-9]\)-\([0-9]*\):.*/\1 \2/' | sort -u > jobs13b; echo again $(wc -l < jobs13b)
xargs -P4 -L1 sh -c 'env CHORD=1e-7 NEARK=0.4 SHOW=1 '"$H"' J2LIST=v13/keys-$0 BODY=$0 ONLY=$1 timeout 900 '$S'/C_zz_j2l2 --nocapture 2>/dev/null | grep -a "J2 \|L2 \|  P " | sed "s/^/b$0 /" > w13/r-$0-$1' < jobs13b
echo J13-DONE; sleep 2
