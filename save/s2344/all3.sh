# the long list on the pushed head: two kernel halves of 3 threads, then ryucad beside the grids
. ~/.cargo/env; cd /tmp/gate-2344; echo "head $(git rev-parse HEAD) $(git status -s | wc -l) changes"
bash /tmp/s2344/a.sh & bash /tmp/s2344/b.sh & wait
echo KERNEL-DONE
export W=3 NEW=/tmp/s2344/ryucad-guard OLD=/tmp/s2344/ryucad-main
bash /tmp/s2344/rc3.sh &
( for g in side plane tip; do mkdir -p /tmp/s2344/g3-$g; OUT=/tmp/s2344/g3-$g python3 /tmp/s2344/pronly.py $g > /tmp/s2344/g3-$g/sum.txt 2>&1; echo "GRID3 $g exit $?"; done
mkdir -p /tmp/s2344/g3-far; OUT=/tmp/s2344/g3-far python3 -I /tmp/s2344/grid_far.py plane > /tmp/s2344/g3-far/run.log 2>&1; (cd /tmp/s2344/g3-far && python3 -I /tmp/cone-grids-2344/show.py plane > sum.txt 2>&1); echo "GRID3 far" ) & wait
echo ALL3-DONE
