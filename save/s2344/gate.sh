. ~/.cargo/env
cd /tmp/gate-2344
export CARGO_BUILD_JOBS=5
cargo test -p ryukei -p ryustep -p ryuformats --release --no-run > /tmp/s2344/gbuild.log 2>&1 || { echo "GATE-BUILD FAILED"; exit 1; }
# per-package builds, as each command makes them
cargo test -p ryukei --release --no-run >> /tmp/s2344/gbuild.log 2>&1
cargo test -p ryustep --release --no-run >> /tmp/s2344/gbuild.log 2>&1
echo "gate built"
bash /tmp/s2344/a.sh & bash /tmp/s2344/b.sh & wait
echo "GATE-DONE"
