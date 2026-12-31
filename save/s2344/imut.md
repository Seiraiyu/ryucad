Many boolean tests check that the result is valid and meshes, but not that it is the right shape. An empty body has no faults, so `a_shallow_drill_across_a_tolerant_edge` passed for as long as the whole box was lost (#2542, found in #2523). This issue is the full list of such tests, how it was measured, and the plan.

## Measured

On main cbb25adfe, 20 of ryukei's test files, release build: `booleans` `boolean_props` `boolean_names` `boolean_corpus` `tolerant_booleans` `tolerant_boolean_props` `general_booleans` `general_boolean_props` `lost_cuts` `snug_fits` `unite_props` `tangent_unions` `sheet_booleans` `sheet_boolean_props` `blend_booleans` `thin` `fuzz_regressions` `seams` `mirror` `work`. ryukei's other files, and ryucad's and ryustep's tests, are not covered.

Every body the public `boolean` and `boolean_with` return was replaced, first by an empty one, then by the uncut target. 174 of the 238 tests get such a body. 64 of them still pass on at least one swap: 51 on both, 1 on empty only, 12 on uncut only. This shows what the tests would miss, not that any of these bodies is wrong today.

### 45 that a lost cut could hide in

They pass on both swaps unless noted.

- **boolean_props** (1): `necks_and_poles_mesh`
- **booleans** (2): `a_box_cornered_on_a_needles_axis_cuts_a_quarter`, `a_notched_box_against_its_copy_turned_12_degrees` (uncut only)
- **fuzz_regressions** (19): `a_cone_rim_along_a_torus_equator_is_merged_away`, `a_cone_wedge_along_its_seam`, `a_cylinder_minus_a_cone_touching_it`, `a_hemisphere_cut_through_both_poles`, `a_hemisphere_through_one_pole_across_the_seam`, `a_tolerant_boolean_whose_face_lost_its_domain`, `a_tolerant_cone_on_a_torus_whose_face_meshed_with_a_bad_domain`, `a_tolerant_cone_on_a_torus_whose_faces_crossed`, `a_tolerant_intersect_mutant_whose_face_meshed_with_a_bad_domain`, `a_tolerant_intersect_whose_face_meshed_with_a_bad_domain`, `a_tolerant_subtract_whose_torus_band_closed_along_its_own_arcs`, `a_tolerant_vertex_beside_a_pole_meshes`, `a_torus_face_whose_loop_passes_a_vertex_twice`, `a_torus_touched_all_round_by_a_cone`, `a_vertex_in_the_plane_of_another_shells_face` (uncut only), `an_edge_lying_on_a_face_out_of_a_tangent_tip`, `the_same_tip_seen_from_the_other_side`, `the_tolerant_boolean_of_the_third_dispatch_ends`, `tolerant_unions_whose_meshes_opened`
- **mirror** (1): `seeded_sweeps_booleans_and_blends` (uncut only)
- **seams** (4): `a_block_with_a_steep_cone_on_its_top_comes_back` (uncut only), `a_cone_notched_by_a_cone_at_its_apex_comes_back`, `a_cone_planed_to_its_apex_comes_back`, `a_cone_planed_twice_to_its_apex_comes_back`
- **snug_fits** (1): `snug_fits_are_clear_or_touching_under_rounded_poses` (empty only)
- **thin** (2): `a_clean_through_bore_and_a_millimetre_skin_are_not_thin`, `a_tube_a_millimetre_thick_clears_in_one_round`
- **tolerant_booleans** (15): `a_cylinder_flush_and_tangent_to_a_block`, `a_fan_of_edges_at_a_tolerant_corner`, `a_flush_intersect_at_a_micron`, `a_micron_step_leaves_no_sliver`, `a_shallow_drill_across_a_tolerant_edge`, `a_tangency_under_a_tolerant_rim`, `drills_across_tolerant_edges`, `drills_through_the_middle_of_tolerant_bodies`, `every_case_on_a_box_moved_by_the_resolution`, `every_case_on_the_exact_bodies`, `flush_booleans_at_three_hundredths_of_a_millimetre`, `flush_unites_at_a_micron_and_ten`, `pcurves_reach_their_joint_vertices`, `slots_across_tolerant_edges`, `stretches_ending_in_a_tolerant_edges_tube`

The `fuzz_regressions` ones guard crashes and bad meshes, so that is partly by design. The shallow drill is already changed in #2523.

### 19 that are no worry

They ask something else (names, timing, cancelling), or compare two results that the swap changed alike.

- **boolean_names** (5): `a_boolean_follows_no_operand_name`, `a_face_touched_flush_from_outside_keeps_its_name` (uncut only), `a_splits_children_are_in_name_order`, `copies_of_one_tool_get_distinct_names`, `moving_and_resizing_a_tool_renames_nothing`
- **boolean_props** (1): `the_same_on_one_thread_and_many`
- **booleans** (2): `a_piece_at_a_cones_tip_in_one_tool_is_not_asked_of_another` (uncut only), `blocks_sharing_a_slab_turned_in_their_plane_take_a_tilts_work` (uncut only)
- **thin** (1): `thin_gives_the_same_bits_on_one_thread_and_four`
- **tolerant_boolean_props** (1): `tolerant_booleans_match_their_exact_twins`
- **work** (9): `a_boolean_is_bounded`, `a_fold_stops_when_cancelled`, `a_mesh_is_bounded` (uncut only), `a_reference_is_bounded` (uncut only), `healing_is_bounded` (uncut only), `remembering_changes_nothing` (uncut only), `the_check_is_bounded` (uncut only), `the_ruled_pin_twin_is_bounded`, `units_follow_time_across_surfaces`

## Plan

One PR, after #2523 and #2500:

1. In `tolerant_booleans`, the shared helper `sound` checks the volume against the exact body's.
2. Volume checks for the ones listed under `seams`, `booleans`, `boolean_props`, `thin`, `snug_fits` and `mirror`.
3. For `fuzz_regressions`, only where the right volume is known without much work.
4. A test that then fails is a fault on main: report it, don't loosen the check to fit it.

## The swap, to run it again

In `crates/ryukei/src/boolean/mod.rs`, never committed, the body of `boolean_with` becomes:

```rust
let r = crate::work::run(work, |m| boolean_in(key, op, target, tools, m));
match (std::env::var("RYUKEI_MUT").as_deref(), r) {
    (Ok("empty"), Ok((_, j))) => Ok((Body::new(), j)),
    (Ok("uncut"), Ok((_, j))) => Ok((target.clone(), j)),
    (Ok("panic"), Ok(_)) => panic!("MUT"),
    (_, r) => r,
}
```

Build the test binaries once with `cargo test --release --no-run` and put the file back. Then run each binary three times, with `RYUKEI_MUT` set to `panic`, `empty` and `uncut`. A test that fails on `panic` gets a body from the call. If it also passes on `empty` or `uncut`, it is on the list. Build and runs took 17 minutes, three at a time, on a busy 8-core machine. A property test that fails writes a `.proptest-regressions` file: delete it.

What it can't tell: a test that compares two booleans passes because both were swapped, so the list has to be read through. Kernel code that calls `boolean_in` itself (blends, for one) is not swapped.

**ryucad and ryustep.** The same three runs should work with their test binaries, since the switch is an environment variable in the kernel they link, and tests that start the `ryucad` binary pass it on if they keep the environment. Not tried. Two things to settle first: ryucad may reach booleans through other calls (`unite_solids_with` is one), which need the same swap, and its disk cache must be off or empty for each run, or a swapped body could be kept or a right one reused. The simplest form is a patch file and a script, run by hand on a hosted runner now and then, not on every PR. Not to be built yet.

🤖 Generated with [Claude Code](https://claude.com/claude-code)
