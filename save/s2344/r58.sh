# the 58 rows the old rule refused on 0.13 and nobody had rerun: C 0.13's base, D the pick with the narrower rule
S=/tmp/s2344; cd $S; export RAYON_NUM_THREADS=1; rm -rf r58; mkdir r58; T=/tmp/pick-2504/crates/ryustep/tests
echo "1776 6115 7496" > r58/zt; for i in 1776 6115 7496; do for o in Subtract Intersect Unite; do echo "P$i $o"; done; done > r58/ztk
for v in C D; do
for p in graze near steep; do o=$(grep -aoE "^rvl.*RV $p[0-9]+" diff-PQ.txt | grep -oE '[0-9]+$' | sort -un | paste -sd,); echo "CORNER=1 PART=$p FROM=0 TO=3200 SECS=100000 ONLY=$o ./${v}_rv44 --nocapture > r58/rv-$v-$p 2>&1"; done
for f in $(ls $T/corpus/nist_ftc_07_asme1_rd.stp $T/corpus/nist_ftc_10_asme1_rb.stp); do echo "FILE=$f N=30 ./${v}_zz_ord --nocapture > r58/ord-$v-$(basename $f) 2>&1"; done
echo "ONLY=r58/zt J2LIST=r58/ztk ./${v}_zz_j2zt --nocapture > r58/zt-$v 2>&1"; done | xargs -P3 -d '\n' -I{} sh -c '{}'
echo R58-DONE; sleep 2
