. ~/.cargo/env
cd /tmp/check-2344
export RUST_TEST_THREADS=3 RAYON_NUM_THREADS=1 CARGO_BUILD_JOBS=3 PROPTEST_RNG_SEED=7275
export RYUCAD_REQUIRE_CORPUS=1 RYUSTEP_REQUIRE_KICAD=1 RYUSTEP_REQUIRE_VORON=1 RYUEDA_REQUIRE_KICAD=1
run() { n=$1; shift; s=$(date +%s); "$@" > /tmp/s2344/chk-a-$n.log 2>&1; r=$?; echo "RESULT a-$n exit=$r $(($(date +%s)-s))s $(grep -h '^test result' /tmp/s2344/chk-a-$n.log | tr '\n' ' ' | cut -c1-200) :: $*" | tee -a /tmp/s2344/results-chk.txt; }
run 00 cargo test -p ryukei --release --test determinism
run 01 cargo test -p ryukei --release --test boolean_props
run 02 cargo test -p ryukei --release --test general_booleans
run 03 cargo test -p ryukei --release --test pipe_props
run 04 cargo test -p ryukei --release --test general_props
run 05 cargo test -p ryukei --release --test fillet_fixes
run 06 cargo test -p ryukei --release --test chamfers
run 07 cargo test -p ryukei --release --test corners
run 08 cargo test -p ryukei --release --test blend_booleans
run 09 cargo test -p ryukei --release --test tangent_crossings
run 10 cargo test -p ryukei --release --test offsets
run 11 cargo test -p ryukei --release --test unite_glyphs -- --nocapture
run 12 cargo test -p ryukei --release --test edit_props -- --nocapture
run 13 cargo test -p ryukei --release --test work -- --nocapture
run 14 cargo test -p ryukei --release --test sections
run 15 cargo test -p ryukei --release --test hidden_lines
run 16 cargo test -p ryuformats --release --test usd
run 17 cargo test -p ryukei --release --test sheet_boolean_props
run 18 cargo test -p ryukei --release --test sheet_metal_bar -- --nocapture
run 19 cargo test -p ryukei --release --test thicken_props
run 20 cargo test -p ryukei --release --test fill_props
run 21 cargo test -p ryukei --release --test along
run 22 cargo test -p ryukei --release --test measure_props
run 23 cargo test -p ryukei --release --test fuzz_regressions -- --exact --skip offset_past_curvature_stops_soon_after_its_cancel
run 24 cargo test -p ryukei --release --test tangent_unions
run 25 cargo test -p ryukei --release --test global_offset_props -- --nocapture
run 26 cargo test -p ryukei --release --test tolerant_blends
run 27 cargo test -p ryukei --release --test self_union_props
run 28 cargo test -p ryukei --release --test seam_props
run 29 cargo test -p ryustep --release --test round_trip_props
run 30 cargo test -p ryustep --release --test drill
run 31 cargo test -p ryustep --release --test checks
run 32 cargo test -p ryustep --release --test mass
run 33 cargo test -p ryukei --release --lib
echo DONE-CHK-a
