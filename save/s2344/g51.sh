. ~/.cargo/env; S=/tmp/s2344; cd /tmp/fix-2351; git rev-parse HEAD
CARGO_BUILD_JOBS=5 cargo build -p ryucad --release > $S/g51-b.log 2>&1 || { echo G51-FAILED; exit 1; }
cp target/release/ryucad $S/ryucad-lost
export W=2 OLD=$S/ryucad-touch NEW=$S/ryucad-lost RAYON_NUM_THREADS=1
one() { o=$S/m/lost-$1; mkdir -p $o; OUT=$o python3 $S/pronly.py $1 > $o/sum.txt 2>&1; echo "GRID lost $1 exit $?"; }
one side & one plane & wait; one tip &
o=$S/m/lost-far; mkdir -p $o; OUT=$o python3 -I $S/grid_far.py plane > $o/run.log 2>&1; (cd $o && python3 -I /tmp/cone-grids-2344/show.py plane > sum.txt 2>&1); wait; echo G51-DONE
