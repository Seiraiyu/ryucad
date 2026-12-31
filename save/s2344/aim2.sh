S=/tmp/s2344; A=$S/aim; export RAYON_NUM_THREADS=1; N=${1:-15000}
while pgrep -f '[L]A_aim --nocapture' >/dev/null; do sleep 3; done; mkdir -p $S/aim2; cd $S/aim2; rm -f *
for i in 0 1 2 3 4; do LOOSE_LOG=$PWD/LA.log$i SHARD=$i OF=5 N=$N $S/LA_aim --nocapture > LA.out$i 2>&1 & done; wait; echo AIM2-LA
grep -h '^#' LA.log* | sed 's/#//;s/ .*//' | sort -nu > list; wc -l list
# every body of the three kernels on those, judged at points; and the new head on the first 1500 unlisted, to check that nothing else moves
seq 0 1499 | grep -vxFf list > rest
for v in LA NA BA; do for i in 0 1; do echo "$v $i list"; done; done > jobs; for i in 0 1; do echo "NA $i rest"; done >> jobs
xargs -P5 -L1 sh -c 'LOOSE_LOG=$PWD/j$0.$2.log$1 LIST=$2 SHARD=$1 OF=2 '$S'/$0_aim --nocapture > $0.$2.out$1 2>&1' < jobs; echo AIM2-DONE; sleep 3
