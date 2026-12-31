. /tmp/s2344/env.sh; export CARGO_TARGET_DIR=/tmp/base-2344/target; S=/tmp/s2344
for x in "pick-2504 D" "base-013 C"; do set -- $x; touch $S/stamp58; sleep 1; cd /tmp/$1; T=crates/ryukei/tests; cp -r $S/j2/j2 $S/j2/zz_j2rv.rs $T/; cp -r $S/j2/j2 $S/j2/zz_j2ord.rs crates/ryustep/tests/; touch crates/ryukei/src/lib.rs
cargo test -p ryukei --release --test zz_j2rv --no-run -j3 2>&1 | grep '^error' -A9 | head -40
cargo test -p ryustep --release --test zz_j2ord --no-run -j3 2>&1 | grep '^error' -A9 | head -40
for t in zz_j2rv zz_j2ord; do b=$(find $CARGO_TARGET_DIR/release/deps -name "$t-*" -newer $S/stamp58 | grep -v '\.d$' | head -1); [ -n "$b" ] && cp $b $S/$2_$t; done; rm -r $T/j2 $T/zz_j2rv.rs crates/ryustep/tests/j2 crates/ryustep/tests/zz_j2ord.rs; git status --short; done
cd $S; rm -rf s58; mkdir s58; grep -aE '^(rvl|ord)' diff-PQ.txt | cut -f3 | sed 's/^RV //' > s58/keys; T=/tmp/pick-2504/crates/ryustep/tests; export RAYON_NUM_THREADS=1 J2LIST=$S/s58/keys
for v in C D; do for p in graze near steep; do o=$(grep -aoE "^rvl.*RV $p[0-9]+" diff-PQ.txt | grep -oE '[0-9]+$' | sort -un | paste -sd,); echo "PART=$p FROM=0 TO=3200 SECS=100000 ONLY=$o ./${v}_zz_j2rv --nocapture 2>&1 | grep -a 'J2\|panic' > s58/rv-$v-$p"; done
for f in $T/corpus/nist_ftc_07_asme1_rd.stp $T/corpus/nist_ftc_10_asme1_rb.stp; do echo "CONC=1 FILE=$f N=30 ./${v}_zz_j2ord --nocapture 2>&1 | grep -a 'J2\|panic' > s58/ord-$v-$(basename $f)"; done; done | xargs -P3 -d '\n' -I{} sh -c '{}'
echo S58-DONE; sleep 2
