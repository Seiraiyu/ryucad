. ~/.cargo/env; S=/tmp/s2344; export W=${W:-5} RAYON_NUM_THREADS=1 OLD=$S/ryucad-nmain
while pgrep -f "python3 -I /tmp/s2344/grid_far" >/dev/null; do sleep 5; done
for v in nmain merged; do for g in side plane tip; do o=$S/m/$v-$g; mkdir -p $o; NEW=$S/ryucad-$v OUT=$o python3 $S/pronly.py $g > $o/sum.txt 2>&1; echo "GRID $v $g exit $?"; done; done; echo G-DONE
