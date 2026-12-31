S=/tmp/s2344; K=~/s2344-keep; export RAYON_NUM_THREADS=1; cd $S/j2; mkdir -p $K/j179
P=$(pgrep -f '^/tmp/s2344/[CD]_zz_j2aim --nocapture$'); kill -STOP $P; trap 'kill -CONT $P 2>/dev/null' EXIT; echo "paused $P"
printf '%s\n' "C 0" "C 1" "C 2" "C 3" | xargs -P4 -L1 sh -c 'LIST='$K'/s179-$1 J2LIST='$K'/k179 SHARD=0 PART=0 OF=1 PARTS=1 N=100000 '$S'/$0_zz_j2aim --nocapture 2>&1 | grep -a "^J2\|panick" > '$K'/j179/j-$0-$1'
grep -aEh "\| (LOOK|RIGHT|[A-Z]+-NOMESH)" $K/j179/j-* | sed 's/^J2 A\([0-9]*\) .*/\1/' | sort -un > $K/j179/again; echo again $(wc -l < $K/j179/again)
for i in 0 1 2 3; do awk "NR%4==$i" $K/j179/again > $K/j179/ag$i; done
printf '%s\n' 0 1 2 3 | xargs -P4 -L1 sh -c 'CHORD=1e-7 NEARK=0.4 LIST='$K'/j179/ag$0 J2LIST='$K'/k179 SHARD=0 PART=0 OF=1 PARTS=1 N=100000 '$S'/C_zz_j2aim --nocapture 2>&1 | grep -a "^J2\|panick" > '$K'/j179/k-$0'
echo J179-DONE; sleep 3
