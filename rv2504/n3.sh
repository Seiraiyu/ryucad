L=/tmp/rv2504; W=/tmp/rv-heal13; T=/tmp/rv2344-target; export CARGO_BUILD_JOBS=4 CARGO_TARGET_DIR=$T; cd $W
for x in rv2504 rv2504b rv2504c; do cp $L/$x.rs crates/ryukei/tests/; done
nice -n 5 ~/.cargo/bin/cargo test --release -p ryukei --no-run --test rv2504 --test rv2504b --test rv2504c --test lost_cuts > $L/b-n3.log 2>&1; echo "N3 BUILT $?"
for x in rv2504:rv rv2504b:rvb rv2504c:rvc; do cp $(grep -oE "$T/release/deps/${x%%:*}-[0-9a-f]+" $L/b-n3.log | tail -1) $L/${x##*:}-n3; done
rm crates/ryukei/tests/rv2504*.rs
export RAYON_NUM_THREADS=1; cd $L; mkdir -p o3
export N=100000 OF=1 SHARD=0 SECS=75
for f in grid any near; do for k in sphere cyl cone fru tor; do echo "$f $k"; done; done | xargs -P 5 -L 1 sh -c 'FAM=$0 KIND=$1 nice -n 5 ./rv-n3 --exact rv2504 --nocapture > o3/n3-$0-$1.log 2>&1'
for k in sphere cyl cone fru tor; do echo "n3 one $k 75"; done | xargs -P 5 -L 1 sh -c 'FAM=$1 KIND=$2 SECS=$3 nice -n 5 ./rvb-$0 --nocapture > o3/$0-$1-$2.log 2>&1'; echo "N3 single done"
for k in sphere cyl cone fru tor; do echo "n3 many $k 240"; done | xargs -P 5 -L 1 sh -c 'FAM=$1 KIND=$2 SECS=$3 nice -n 5 ./rvb-$0 --nocapture > o3/$0-$1-$2.log 2>&1'
echo "N3 ENDED"
