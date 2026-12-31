T=/tmp/rv-2241-target/release/deps; N=/tmp/rv-2241-target/release/$(grep -oE 'deps/frames-[0-9a-f]+' /tmp/rv2595/b1.log | tail -1)
mkdir -p /tmp/rv2545/h2; cp -n /tmp/rv2545/home/.gitconfig /tmp/rv2545/h2/ 2>/dev/null
D(){ c=$1 h=$2; shift 2; timeout 100 docker run --rm --cpuset-cpus $c --network none -u 1000:1000 -e HOME=/tmp/rv2545/$h -e RYUEDA_REQUIRE_GPU=1 -e RYUEDA_TEST_PREBUILT=1 -e RYUCAD_TEST_PREBUILT=1 -e CARGO_MANIFEST_DIR=/tmp/rv-2241/crates/ryueda-app -v /tmp/rv-2241:/tmp/rv-2241 -v /tmp/rv-2241-target:/tmp/rv-2241-target -v /tmp/rv2545:/tmp/rv2545 -w /tmp/rv-2241/crates/ryueda-app ryucad-dev:local "$@" </dev/null; }
for i in 1 2 3 4 5 6; do if [ $((i%2)) = 1 ]; then a=3,4 b=8,9; else a=8,9 b=3,4; fi
 D $a home $T/frames-rvbase rv_hover --nocapture > /tmp/rv2595/pb$i.log 2>&1 & D $b h2 $N rv_hover --nocapture > /tmp/rv2595/pn$i.log 2>&1 & wait; done
echo "PAIR ENDED"
