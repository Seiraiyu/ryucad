export VALGRIND_LIB=/tmp/s2344/vg/x/usr/libexec/valgrind; V=/tmp/s2344/vg/x/usr/bin/valgrind; export RAYON_NUM_THREADS=1
one() { w=$(mktemp -d /tmp/s2344/spd.XXXX); cp -r /tmp/s2344/speed/$2 $w/p; cd $w/p; RYUCAD_CACHE_DIR=$w/c $V --tool=callgrind --callgrind-out-file=/tmp/s2344/spd-$1-$2-$3.cg /tmp/s2344/speed/$1/ryucad --no-daemon rebuild > $w/log 2>&1; echo "SPD $1 $2 $3 $(grep Collected $w/log)"; grep -v "^==" $w/log | tail -2 | cut -c1-200; }
for k in 1 2; do for p in panel-case grid-case; do for v in old new; do one $v $p $k & done; wait; done; done; echo SPD-DONE
