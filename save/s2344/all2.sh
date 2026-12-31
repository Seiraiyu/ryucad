. ~/.cargo/env
bash /tmp/s2344/gate.sh
cd /tmp/gate-2344
export RUST_TEST_THREADS=6 RAYON_NUM_THREADS=1 CARGO_BUILD_JOBS=6 PROPTEST_RNG_SEED=7275 RYUCAD_REQUIRE_CORPUS=1 PATH=/tmp/s2344/bin:$PATH
(set +e; sed -n '/^run()/,$p' /tmp/s2344/rc.sh > /tmp/s2344/rc2.sh; . /tmp/s2344/rc2.sh)
cp target/release/ryucad /tmp/s2344/ryucad-guard 2>/dev/null; cargo build -p ryucad --release && cp target/release/ryucad /tmp/s2344/ryucad-guard || { echo "GUARD-EXE FAILED"; exit 1; }
export W=4 NEW=/tmp/s2344/ryucad-guard OLD=/tmp/s2344/ryucad-main
for g in side plane tip; do mkdir -p /tmp/s2344/g2-$g; OUT=/tmp/s2344/g2-$g python3 /tmp/s2344/pronly.py $g > /tmp/s2344/g2-$g/sum.txt 2>&1; echo "GRID2 $g"; done
mkdir -p /tmp/s2344/g2-far; OUT=/tmp/s2344/g2-far python3 -I /tmp/s2344/grid_far.py plane > /tmp/s2344/g2-far/run.log 2>&1; (cd /tmp/s2344/g2-far && python3 -I /tmp/cone-grids-2344/show.py plane > sum.txt 2>&1); echo "ALL2-DONE"
