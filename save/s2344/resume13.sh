# builds the two 0.13 kernels, each in its OWN target folder, then resumes the aimed layouts and judges them. JOBS: 4 by default
. /tmp/s2344/env.sh; S=/tmp/s2344
for x in "pick-2504 D" "base-013 C"; do set -- $x; export CARGO_TARGET_DIR=$S/t-$2; cd /tmp/$1; T=crates/ryukei/tests; cp -r $S/j2/j2 $S/j2/zz_j2aim.rs $T/
cargo test -p ryukei --release --test zz_j2aim --no-run -j${JOBS:-4} 2>&1 | grep '^error' -A9 | head -40
b=$(ls -t $CARGO_TARGET_DIR/release/deps/zz_j2aim-* | grep -v '\.d$' | head -1); [ -n "$b" ] && cp $b $S/$2_zz_j2aim; rm -r $T/j2 $T/zz_j2aim.rs; echo "$1 $(git log -1 --format=%h) dirty:$(git status --short | wc -l)"; done
[ -x $S/C_zz_j2aim ] && [ -x $S/D_zz_j2aim ] && ! cmp -s $S/C_zz_j2aim $S/D_zz_j2aim || { echo "AIM13-DONE error: a kernel is missing, or both are the same"; exit 1; }
sha256sum $S/[CD]_zz_j2aim; sed -i "s/xargs -P6/xargs -P${JOBS:-4}/" $S/aimres.sh $S/aim13r.sh; bash $S/aimres.sh
