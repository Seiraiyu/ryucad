export PATH=$HOME/.cargo/bin:$PATH CARGO_BUILD_JOBS=2 RAYON_NUM_THREADS=1 SECS=55
b(){ cp /tmp/rv2504/rv2504b.rs $2/crates/ryukei/tests/rv2504b.rs; (cd $2; CARGO_TARGET_DIR=$3 cargo test --release -p ryukei --test rv2504b --no-run > /tmp/rv2504/bb-$1.log 2>&1); r=$?; rm $2/crates/ryukei/tests/rv2504b.rs; e=$(grep -oE 'deps/rv2504b-[0-9a-f]+' /tmp/rv2504/bb-$1.log | tail -1); [ $r = 0 ] && cp $3/release/$e /tmp/rv2504/rvb-$1; echo "B4b $1 $r"; }
while pgrep -f 'rv2504/rv-new --exact' >/dev/null; do sleep 2; done
b new /tmp/rv-merge /tmp/rv-2267p-target & b main /tmp/rv-heal13 /tmp/rv2344-target & wait
[ -x /tmp/rv2504/rvb-new ] && [ -x /tmp/rv2504/rvb-main ] && for w in main new; do for f in one many; do for k in sphere cyl cone fru tor; do echo "$w $f $k"; done; done; done | xargs -P 5 -L 1 sh -c 'FAM=$1 KIND=$2 nice -n 5 /tmp/rv2504/rvb-$0 --nocapture > /tmp/rv2504/o/$0-$1-$2.log 2>&1'
echo "B4b ENDED"
