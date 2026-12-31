. ~/.cargo/env
cd /tmp/check-2344
export RUST_TEST_THREADS=3 RAYON_NUM_THREADS=1 CARGO_BUILD_JOBS=3 PROPTEST_RNG_SEED=7275
export RYUCAD_REQUIRE_CORPUS=1 RYUSTEP_REQUIRE_KICAD=1 RYUSTEP_REQUIRE_VORON=1 RYUEDA_REQUIRE_KICAD=1
run() { n=$1; shift; s=$(date +%s); "$@" > /tmp/s2344/chk-b-$n.log 2>&1; r=$?; echo "RESULT b-$n exit=$r $(($(date +%s)-s))s $(grep -h '^test result' /tmp/s2344/chk-b-$n.log | tr '\n' ' ' | cut -c1-200) :: $*" | tee -a /tmp/s2344/results-chk.txt; }
run 00 cargo test -p ryustep --release --test determinism
run 01 cargo test -p ryukei --release --test lost_cuts
run 02 cargo test -p ryustep --release --test mesh_corpus -- --nocapture
run 03 cargo test -p ryukei --release --test booleans
run 04 cargo test -p ryukei --release --test general_boolean_props
run 05 cargo test -p ryukei --release --test mesh_props
run 06 cargo test -p ryukei --release --test blends
run 07 cargo test -p ryukei --release --test fillet_fixes placed_rims_are_alike -- --ignored --nocapture
run 08 cargo test -p ryukei --release --test blend_props
run 09 cargo test -p ryukei --release --test corner_props
run 10 cargo test -p ryukei --release --test spline_blends
run 11 cargo test -p ryukei --release --test spline_offsets
run 12 cargo test -p ryukei --release --test drafts
run 13 cargo test -p ryukei --release --test tweak_props -- --nocapture
run 14 cargo test -p ryukei --release --test key_props -- --nocapture
run 15 cargo test -p ryukei --release --test silhouettes
run 16 cargo test -p ryukei --release --test projection_props -- --nocapture
run 17 cargo test -p ryukei --release --test heal_props
run 18 cargo test -p ryukei --release --test sheet_props
run 19 cargo test -p ryukei --release --test sheet_metal_props
run 20 cargo test -p ryukei --release --test sheet_metal
run 21 cargo test -p ryukei --release --test sheet_blend_props
run 22 cargo test -p ryukei --release --test mirror
run 23 cargo test -p ryukei --release --test loft
run 24 cargo test -p ryukei --release --test extent_props
run 25 cargo test -p ryukei --release --test snug_fits
run 26 cargo test -p ryukei --release --test tolerant_boolean_props
run 27 cargo test -p ryukei --release --test fold_offset_props -- --nocapture
run 28 cargo test -p ryukei --release --test tolerant_blend_props
run 29 cargo test -p ryukei --release --test global_offsets
run 30 cargo test -p ryukei --release --test mesh_regressions
run 31 cargo test -p ryustep --release --test write
run 32 cargo test -p ryustep --release --test defeature -- --nocapture
run 33 cargo test -p ryustep --release --test reference
run 34 cargo test -p ryustep --release --test cancel
run 35 cargo test -p ryukei --release --no-fail-fast --test mesh_regressions --test sewing --test loop_order --test check_certificates --test seams --test retrim
echo DONE-CHK-b
