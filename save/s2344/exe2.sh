. ~/.cargo/env; export CARGO_BUILD_JOBS=2 W=2 NEW=/tmp/s2344/ryucad-pr OLD=/tmp/s2344/ryucad-main
mkdir -p /tmp/s2344/side
for g in plane side tip; do OUT=/tmp/s2344/$g python3 /tmp/s2344/pronly.py $g > /tmp/s2344/$g/sum.txt 2>&1; echo "GRID $g"; done
rm -f /tmp/base-2344/crates/ryukei/tests/zz_count.rs
cd /tmp/base-2344 && cargo build -p ryucad --release > /tmp/s2344/exe-b.log 2>&1 && cp target/release/ryucad /tmp/s2344/ryucad-main || { echo "GRID main build FAILED"; exit 1; }
OUT=/tmp/s2344/far python3 -I /tmp/s2344/grid_far.py plane > /tmp/s2344/far/run.log 2>&1; (cd /tmp/s2344/far && python3 -I /tmp/cone-grids-2344/show.py plane > sum.txt 2>&1); echo "GRID far"
