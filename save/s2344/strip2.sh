. /tmp/s2344/env.sh; export CARGO_TARGET_DIR=/tmp/fix-2546/target; W=/tmp/base-2344; cp /tmp/fix-2546/crates/ryukei/tests/lost_cuts.rs $W/crates/ryukei/tests/; cp /tmp/fix-2546/crates/ryukei-testkit/src/{lib,right}.rs $W/crates/ryukei-testkit/src/
cd $W; cargo test --release -p ryukei -j3 --test lost_cuts strip 2>&1 | grep -a "^error\|panicked\|^test \|ZZ" -A4 | head -60
git checkout -q crates; rm $W/crates/ryukei-testkit/src/right.rs; git status --short; echo STRIP-DONE; sleep 2
