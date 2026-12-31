. ~/.cargo/env; export CARGO_BUILD_JOBS=2
cd /tmp/gate-2344 && cargo build -p ryucad --release > /tmp/s2344/exe-a.log 2>&1 && cp target/release/ryucad /tmp/s2344/ryucad-pr
rm -f /tmp/base-2344/crates/ryukei/tests/zz_count.rs
cd /tmp/base-2344 && cargo build -p ryucad --release > /tmp/s2344/exe-b.log 2>&1 && cp target/release/ryucad /tmp/s2344/ryucad-main
export W=2 OLD=/tmp/s2344/ryucad-main NEW=/tmp/s2344/ryucad-pr
for g in plane tip; do OUT=/tmp/s2344/$g python3 -I /tmp/cone-grids-2344/grid.py $g > /tmp/s2344/$g/run.log 2>&1; (cd /tmp/s2344/$g && python3 -I /tmp/cone-grids-2344/show.py $g > sum.txt 2>&1); echo "GRID $g"; done
OUT=/tmp/s2344/far python3 -I /tmp/s2344/grid_far.py plane > /tmp/s2344/far/run.log 2>&1; (cd /tmp/s2344/far && python3 -I /tmp/cone-grids-2344/show.py plane > sum.txt 2>&1); echo "GRID far"
