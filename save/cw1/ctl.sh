# the control: the same two checks on rows both kernels build alike; first pass, then the fine mesh where it says LOOK or NOMESH
S=/tmp/s2344; K=~/s2344-keep; export RAYON_NUM_THREADS=1; cd $S/j2; mkdir -p $K/jctl
until grep -q J179-DONE $K/j179.log; do sleep 3; done; sleep 9; Q=$(pgrep -f '^/tmp/s2344/[CD]_zz_j2aim --nocapture$'); kill -STOP $Q; trap 'kill -CONT $Q 2>/dev/null' EXIT; echo paused $Q
printf '%s\n' 0 1 2 3 | xargs -P4 -L1 sh -c 'LIST='$K'/ctl-$0 J2LIST='$K'/ctl SHARD=0 PART=0 OF=1 PARTS=1 N=100000 '$S'/C_zz_j2aim --nocapture 2>&1 | grep --line-buffered -a "^J2\|panick" > '$K'/jctl/j-$0'
grep -aEh "\| (LOOK|[A-Z]+-NOMESH)" $K/jctl/j-* | sed 's/^J2 A\([0-9]*\) .*/\1/' | sort -un > $K/jctl/again; echo again $(wc -l < $K/jctl/again)
for i in 0 1 2 3; do awk "NR%4==$i" $K/jctl/again > $K/jctl/ag$i; done
printf '%s\n' 0 1 2 3 | xargs -P4 -L1 sh -c 'CHORD=1e-7 NEARK=0.4 LIST='$K'/jctl/ag$0 J2LIST='$K'/ctl SHARD=0 PART=0 OF=1 PARTS=1 N=100000 '$S'/C_zz_j2aim --nocapture 2>&1 | grep --line-buffered -a "^J2\|panick" > '$K'/jctl/k-$0'
echo CTL-DONE; sleep 3
