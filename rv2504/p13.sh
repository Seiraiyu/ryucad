L=/tmp/rv2504; T=/tmp/rv-2245-target; export CARGO_BUILD_JOBS=3 CARGO_TARGET_DIR=$T; cd /tmp/rv-2269
for x in rv2504 rv2504b rv2504c; do cp $L/$x.rs crates/ryukei/tests/; done; touch crates/ryukei/src/lib.rs
nice -n 5 ~/.cargo/bin/cargo test --release -p ryukei --no-run --test rv2504 --test rv2504b --test rv2504c > $L/b-p13.log 2>&1; echo "P13 build $?"
for x in rv2504:rv rv2504b:rvb rv2504c:rvc; do cp $(grep -oE "$T/release/deps/${x%%:*}-[0-9a-f]+" $L/b-p13.log | tail -1) $L/${x##*:}-p13; done; rm crates/ryukei/tests/rv2504*.rs
export RAYON_NUM_THREADS=1 N=100000 OF=1 SHARD=0; cd $L
ONLY=$L/only1560 FAM=many KIND=sphere ./rvb-p13 --nocapture > o2/p13-1560.log 2>&1; echo "P13 ONE"
for k in sphere cyl cone fru tor; do echo "$k"; done | xargs -P 3 -L 1 sh -c 'FAM=many KIND=$0 SECS=200 nice -n 5 ./rvb-p13 --nocapture > o2/p13-many-$0.log 2>&1'
for f in near grid; do for k in sphere cyl cone fru tor; do echo "$f $k"; done; done | xargs -P 3 -L 1 sh -c 'FAM=$0 KIND=$1 SECS=55 nice -n 5 ./rv-p13 --exact rv2504 --nocapture > o2/p13-$0-$1.log 2>&1'
echo "P13 ENDED"
