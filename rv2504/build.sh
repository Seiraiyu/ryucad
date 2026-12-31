# build.sh NAME WORKTREE TARGET
export PATH=$HOME/.cargo/bin:$PATH CARGO_BUILD_JOBS=6 CARGO_TARGET_DIR=$3
cp /tmp/rv2504/rv2504.rs $2/crates/ryukei/tests/rv2504.rs; cd $2; touch crates/ryukei/src/lib.rs; cargo test --release -p ryukei --test rv2504 --no-run > /tmp/rv2504/b-$1.log 2>&1; r=$?; rm $2/crates/ryukei/tests/rv2504.rs
e=$(grep -oE 'deps/rv2504-[0-9a-f]+' /tmp/rv2504/b-$1.log | tail -1); [ $r = 0 ] && cp $3/release/$e /tmp/rv2504/rv-$1; echo "B04 $1 $r"
