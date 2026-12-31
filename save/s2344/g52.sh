. ~/.cargo/env; S=/tmp/s2344; cd /tmp/fix-2352; git rev-parse HEAD
CARGO_BUILD_JOBS=3 cargo build -p ryucad --release > $S/g52-b.log 2>&1 || { echo G52-FAILED; exit 1; }
cp target/release/ryucad $S/ryucad-touch
CARGO_BUILD_JOBS=3 cargo test -p ryukei --release --test lost_cuts --test booleans -- --test-threads=2 2>&1 | grep 'test result'
export W=2 OLD=$S/ryucad-nmain NEW=$S/ryucad-touch RAYON_NUM_THREADS=1
one() { o=$S/m/touch-$1; mkdir -p $o; OUT=$o python3 $S/pronly.py $1 > $o/sum.txt 2>&1; echo "GRID touch $1 exit $?"; }
one side & one plane & wait; one tip &
o=$S/m/touch-far; mkdir -p $o; OUT=$o python3 -I $S/grid_far.py plane > $o/run.log 2>&1; (cd $o && python3 -I /tmp/cone-grids-2344/show.py plane > sum.txt 2>&1); wait; echo G52-DONE
