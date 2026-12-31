# rows.sh <N|M> <target> <worktree>: the 551 rows' spline edges, and the hash and tiny ones marked
. ~/.cargo/env; W=~/s2344-keep/final/want; I=$W/in; v=$1; o=$W/rows-$v; mkdir -p $o; cd $3/crates/ryukei; ls -t $2/release/deps/zz_* >/dev/null
CARGO_TARGET_DIR=$2 nice cargo test --release -p ryukei -j2 --test zz_run --test zz_vmt --test zz_j2aim --test zz_j2l2 --test zz_hash --test zz_tiny --no-run 2>&1 | grep -E "^error|Executable" -A6 | tee $o.build
D=$2/release/deps; b() { sed -n "s|.*(\(.*zz_$1-[0-9a-f]*\))|\1|p" $o.build | tail -1; }
{ for p in 0 1 2 3; do echo "WANT=$I/all J2ALL=1 J2LIST=$I/list JPTS=$I/pts LIST=$I/mt PART=$p PARTS=4 $(b vmt) --nocapture > $o/mt-$p 2>&1"; done
echo "WANT=$I/all J2ALL=1 J2LIST=$I/list LIST=$I/aim SHARD=0 OF=1 $(b j2aim) --nocapture > $o/aim 2>&1"
for s in $(cat $I/box); do echo "WANT=$I/all J2ALL=1 J2LIST=$I/list ONLY=$s BODY=2 PART=0 PARTS=12 LO=50 HI=10000 DNM=1200 $(b j2l2) --nocapture > $o/box-$s 2>&1"; done
for p in 0 1 2; do echo "WANT=/tmp/want501 SET=old PART=$p/6 $(b hash) --nocapture > $o/hash-$p 2>&1"; done
echo "WANT=/tmp/want501 PART=5 N=500 $(b tiny) --nocapture > $o/tiny 2>&1"; } | RAYON_NUM_THREADS=1 xargs -P 3 -d '\n' -I{} nice sh -c '{} || echo "nonzero: {}"'
cat $o/* | grep -c "^WT"; echo ROWS-DONE $v; sleep 2
