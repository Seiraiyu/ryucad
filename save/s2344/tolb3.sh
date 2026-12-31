. /tmp/s2344/env.sh; export CARGO_TARGET_DIR=/tmp/base-2344/target
F=crates/ryukei/tests/tolerant_booleans.rs
cp /tmp/fix-2504/$F /tmp/pick-2504/$F
rm -f /tmp/{base,pick,fix}-2*/crates/ryukei/tests/zz_tolb.rs
cp /tmp/fix-2504/$F /tmp/base-2344/$F
for d in fix-2504 pick-2504 base-2344; do cd /tmp/$d; touch crates/ryukei/src/lib.rs $F; echo "== $d"
 cargo test -j6 -p ryukei --release --test tolerant_booleans --test lost_cuts 2>&1 | grep "test result\|\.\.\. FAILED\|panicked\|^error" -A2
 [ $d = base-2344 ] || { cargo clippy -j6 -p ryukei --test tolerant_booleans --test lost_cuts -- -D warnings 2>&1 | tail -1; cargo fmt --all --check && echo fmt ok; }
done
cd /tmp/base-2344; git checkout -q $F; git status --short; touch crates/ryukei/src/lib.rs; echo TOLB3-DONE
