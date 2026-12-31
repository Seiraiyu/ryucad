# main (after #2523) on the rows that differ beyond the first 179, once the 100-seed check is done
S=/tmp/s2344; K=~/s2344-keep; export RAYON_NUM_THREADS=1
until grep -q AFTER-DONE $K/after.log; do sleep 10; done; cd $S/j2; mkdir -p $K/m129
grep -vxFf $K/k179 a13/keys > $K/k129; sed 's/^A\([0-9]*\) .*/\1/' $K/k129 | sort -un > $K/seeds129; echo "rows $(wc -l < $K/k129), first 179 all still there: $(grep -cxFf a13/keys $K/k179)"
for i in 0 1 2 3; do awk "NR%4==$i" $K/seeds129 > $K/s129-$i; done
printf '%s\n' 0 1 2 3 | xargs -P4 -L1 sh -c 'LIST='$K'/s129-$0 J2LIST='$K'/k129 SHARD=0 PART=0 OF=1 PARTS=1 N=100000 '$S'/M_zz_j2aim --nocapture 2>&1 | grep --line-buffered -a "^J2\|panick" > '$K'/m129/M-$0'
echo MAIN129-DONE; sleep 3
