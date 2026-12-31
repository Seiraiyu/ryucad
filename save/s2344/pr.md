Fixes #2344.

A box cut into a cone's side could leave the cone whole and succeed. A post joined to it was dropped, and an intersection came back empty or as the whole box.

**Cause.** A plane that isn't square to a cone's axis can cut it in a hyperbola or parabola. `ss_exact`'s `Conic::runs` found where that curve enters the region the two faces share by testing 1,024 fixed angles. Near a cone's rim one step of the angle is centimetres along the curve, so a small box's whole stretch could fall between two tests. The pair then answered "no intersection", as a success. For the issue's 2 mm box at 80 mm, the stretch is a tenth of a step.

**Fix.** Samples may still find a curve, but no longer decide that there is none.
- What the samples leave out is proven to be off the region with interval arithmetic. A stretch found there is kept.
- Where neither can be done, or a closed-form curve can't be built, the closed form gives up. The pair is then traced, and refused as `Uncertain` if that fails too. There is no new error code.
- Sections the samples already found keep their bits.

**What a user sees**

| | before | after |
|---|---|---|
| box or extruded cut on a cone | the whole cone, or `operation_no_effect` | the cut |
| box or extruded join | the post dropped, or `operation_no_effect` | the post joined |
| intersect | empty, or the whole box | the right piece |
| section view through a small notch | the cone drawn without the notch | the notch |

**Tests**
- `ryukei/tests/lost_cuts.rs`: ten named cases (both of the issue's repros, the reviewer's lost post, the 20 x 50 mm block 0 to 0.2 mm past the axis plane, and the issue's sizes, distances and turns), each with subtract, intersect and unite. One seeded test puts small boxes on cones, frustums, cylinders, spheres and tori. Each volume is held to an estimate made without the kernel, because `vol(A - B) + vol(A and B) = vol(A)` holds of a cut that was missed altogether. A refusal fails a named case and is skipped in the seeded one. Debug builds run a smaller set.
- `ss_exact`: 4,000 seeded sections, regions of 0.1 µm to 1 cm.
- `ryucad/tests/cone_cuts.rs`: box and extruded cuts and joins, a flat-bottomed hole, a counterbore, and a section view.
- On main all eleven `lost_cuts` tests fail, and three of the four `cone_cuts`. The hole and counterbore test passes on main too.

**Runs** (cox-worker-5, release unless said; the suites run on daf181009, whose kernel code is this head's)
- Kernel suites: 28 of 70 commands passed, none failed so far. They are the ryukei and ryustep suites `full.yml` runs, with the corpora fetched and the `REQUIRE` variables set. ryukei's determinism (97) and ryustep's (1) are among them, so no golden there moved. ryucad's determinism, lib and corpus come after them.
- Seeded cuts, main against this branch (1,500 cases, 4,500 booleans on cones, frustums, cylinders, spheres and tori): main gives 3,789 right, 434 wrong and 277 refused. This branch gives 4,500 right.
- Fuzzing (boolean, intersect, general, tolerant) is running: https://github.com/Seiraiyu/ryucad/actions/runs/52581171902, on 510504930, the same kernel code.
- Grids of boxes against cones through the `ryucad` binary are running. Their totals will be added here.
- Cost: about 2 µs more on an empty plane-cone pair (8 to 10 µs). Other timings were taken on a busy machine and will be repeated.

**Known, not fixed here (#2352).** Both need a box's lid within 60 nm of the height where its side's plane touches the cone highest, and both come from older steps this fix now reaches.
- One unite that main refuses now returns a body that fails the self-intersection check.
- Three layouts that main cuts are refused.

🤖 Generated with [Claude Code](https://claude.com/claude-code)
