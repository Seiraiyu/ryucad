# run.sh NAME: every family and kind, five at a time
export RAYON_NUM_THREADS=1 OF=1 SHARD=0 SECS=${SECS:-55} N=${N:-100000}
for f in grid any near; do for k in sphere cyl cone fru tor; do echo "$f $k"; done; done | xargs -P 5 -L 1 sh -c 'FAM=$0 KIND=$1 nice -n 5 /tmp/rv2504/rv-'$1' --exact rv2504 --nocapture > /tmp/rv2504/o/'$1'-$0-$1.log 2>&1'
echo "R04 ENDED $1"
