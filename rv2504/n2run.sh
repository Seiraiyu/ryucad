export RAYON_NUM_THREADS=1; L=/tmp/rv2504; cd $L; mkdir -p o2
while pgrep -f "rv2535/build.sh" >/dev/null; do sleep 3; done
export SECS=55 N=100000 OF=1 SHARD=0
for f in grid any near; do for k in sphere cyl cone fru tor; do echo "$f $k"; done; done | xargs -P 5 -L 1 sh -c 'FAM=$0 KIND=$1 nice -n 5 ./rv-n2 --exact rv2504 --nocapture > o2/n2-$0-$1.log 2>&1'; echo "N2 one-tool done"
for k in sphere cyl cone fru tor; do echo "n2 one $k 55"; done | xargs -P 5 -L 1 sh -c 'FAM=$1 KIND=$2 SECS=$3 nice -n 5 ./rvb-$0 --nocapture > o2/$0-$1-$2.log 2>&1'
for w in main n2; do for k in sphere cyl cone fru tor; do echo "$w many $k 200"; done; done | xargs -P 5 -L 1 sh -c 'FAM=$1 KIND=$2 SECS=$3 nice -n 5 ./rvb-$0 --nocapture > o2/$0-$1-$2.log 2>&1'; echo "N2 many done"
echo "N2 PROBES ENDED"
mkdir -p s2; rm -f s2/done; cd /tmp/rv-merge/crates/ryukei; export RAYON_NUM_THREADS=2
xargs -P 3 -a $L/n2.list -I{} sh -c 'n=$(basename {} | sed "s/-[0-9a-f]*$//"); nice -n 5 {} --test-threads 2 > /tmp/rv2504/s2/$n.log 2>&1; echo "$n $?" >> /tmp/rv2504/s2/done'
echo "N2 SUITES ENDED $(awk '$2!=0' $L/s2/done | paste -sd' ')"
