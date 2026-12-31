cd /tmp/s2344; rm -rf nr2; mkdir nr2
J=$( for p in "BL N" "QP PN"; do set -- $p; f=$1; v=$2
 split -n r/2 lsph$f nr2/sph$f.; for q in nr2/sph$f.??; do echo "LIST=$q ./${v}_sph --nocapture 2>/dev/null | grep -a ^RES > nr2/o-sph-$v-${q##*.}"; done
 split -n r/3 lrt$f nr2/rt$f.; for q in nr2/rt$f.??; do echo "PART=0 N=40000 LIST=$q ./${v}_rtj --nocapture 2>/dev/null | grep -a ^J > nr2/o-rt-$v-${q##*.}"; done
 echo "PARTS=1 LIST=mt$f ./${v}_mt --nocapture | grep -a ^MT > nr2/o-mt-$v"; done
 for i in 0 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17; do echo "P=$i ./PN_corner --nocapture > nr2/PNcc-$i.log 2>&1"; done
 for i in 0 1 2 3 4 5; do echo "PART=$i N=18000 ./PN_tiny --nocapture 2>&1 | grep -a -o 'T[0-9].*' > nr2/ty-PN-$i.log"; done )
echo "$J" | RAYON_NUM_THREADS=1 xargs -P5 -d '\n' -I{} sh -c '{}'
echo ROWS2-DONE; sleep 3
