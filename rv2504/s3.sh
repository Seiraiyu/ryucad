export CARGO_TARGET_DIR=/tmp/rv-2267p-target CARGO_BUILD_JOBS=5; cd /tmp/rv-merge; O=/tmp/rv2504/s3; mkdir -p $O; rm -f $O/*
L="sheet_booleans sheet_boolean_props unite_glyphs unite_props self_union self_union_props tolerant_blends tolerant_blend_props seams retrim global_offsets tangent_crossings thicken boolean_names boolean_corpus fillet_fixes sheet_metal sheet_metal_props delete_faces tweaks blend_edits swept_bodies"
nice -n 5 ~/.cargo/bin/cargo test --release -p ryukei --no-run $(for t in $L; do printf -- "--test %s " $t; done) > $O/build.log 2>&1 || { echo "S33 ENDED build"; exit; }
export CARGO_MANIFEST_DIR=/tmp/rv-merge/crates/ryukei
cd crates/ryukei; for t in $L; do b=$(grep -oE "/tmp/rv-2267p-target/release/deps/$t-[0-9a-f]+" $O/build.log | tail -1); echo "$t $b"; done | xargs -P 5 -L 1 sh -c 'RAYON_NUM_THREADS=1 nice -n 5 $1 --test-threads 1 > /tmp/rv2504/s3/$0.log 2>&1; echo "$0 $?" >> /tmp/rv2504/s3/done'
echo "S33 ENDED $(awk '$2!=0' $O/done | paste -sd' ')"
