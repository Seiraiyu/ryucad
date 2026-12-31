Fixes #2344.

A box cut into a cone's side could leave the cone whole and succeed. A post joined to it was dropped, and an intersection came back empty or as the whole box.

**Cause.** A plane that isn't square to a cone's axis can cut it in a hyperbola or parabola. `ss_exact`'s `Conic::runs` found where that curve enters the region the two faces share by testing 1,024 fixed angles. Near a cone's rim one step of the angle is centimetres along the curve, so a small box's whole stretch could fall between two tests. The pair then answered "no intersection", as a success. For the issue's 2 mm box at 80 mm, the stretch is a tenth of a step.

**Fix.** Samples may still find a curve, but no longer decide that there is none.
- What the samples leave out is proven to be off the region with interval arithmetic. A stretch found there is kept.
- Where neither can be done, or a closed-form curve can't be built, the closed form gives up. The pair is then traced, and refused as `Uncertain` if that fails too. There is no new error code.
- Sections the samples already found keep their bits.

**Guard.** Finding those curves lets cuts through that main refused or got wrong, and the steps after them can join such a cut wrongly by tens of nanometres (#2352). `check` passes such a body.
- When a tool's cut has a curve the samples missed, the faces beside all of that tool's section edges are checked. Faces that cross, or a flat face whose outline crosses itself, are refused as `Uncertain`.
- Booleans without such a curve skip this and keep their bytes.
- Cost with 100 pockets in one cone, all of them checked: 0.51 s on a 0.51 s boolean. With one pocket: 8 ms on 8 ms.

**What a user sees**

| | before | after |
|---|---|---|
| box or extruded cut on a cone | the whole cone, or `operation_no_effect` | the cut |
| box or extruded join | the post dropped, or `operation_no_effect` | the post joined |
| intersect | empty, or the whole box | the right piece |
| section view through a small notch | the cone drawn without the notch | the notch |

**Tests**
- `ryukei/tests/lost_cuts.rs`: ten named cases, each with subtract, intersect and unite, and one seeded test of small boxes on cones, frustums, cylinders, spheres and tori. Volumes are held to an estimate made without the kernel, because `vol(A - B) + vol(A and B) = vol(A)` holds of a cut that was missed altogether. Two more tests hold the guard to cuts it must refuse.
- `boolean/unsampled_tests.rs`: the mark that switches the guard on reaches split and merged edges, and leaves other tools alone. `ss.rs` tests it on the traced route.
- `ss_exact`: 4,000 seeded sections, regions of 0.1 um to 1 cm.
- `ryucad/tests/cone_cuts.rs`: box and extruded cuts and joins, a flat-bottomed hole, a counterbore, and a section view.

**Results against main**

Near touches: 3,564 booleans, the block's lid within 130 nm of the height where its side's plane touches the cone highest. Judged by points that must be in or out of the result.

| | main | f1227e2c9 |
|---|---|---|
| a corner silently dropped | 1,348 | 149 |
| refused | 842 | 642 |
| no fault seen | 1,374 | 2,773 |

- All 149 are dropped on main too (#2351). Nothing that passes this test on main is refused or dropped here.
- 34 more bodies, all unites, are bad on both (faces that cross, or that can't be measured); this test doesn't count them (#2353).

Round-number boxes: 2,448 booleans with the lid at exactly the touching height, judged by volume. Wrong 274 on main, 0 here; right 1,578 and 1,944.

**Totals of "right" judged by volume are upper limits**, here and in the runs below: volume can't see a thin corner left out.

**Refused here, answered on main**
- 123 of the near touches (57 intersects, 59 unites, 7 subtracts). Main's answer dropped a corner in every one.
- 18 round-number cuts (#2356), such as a 2.8 x 0.8 x 2.4 mm block at (77.2, -0.16, 3.6) against a cone r 100 h 30. Main returns the whole block or the bare cone, leaving off a corner about 1 um proud.

**Also refused:** blocks less a cone, and unites, with the block's side 1 um past the plane through the axis (9 of 4,320 in one grid): sound within tolerance, but they mesh only at some chords (#2357).

**Runs on f1227e2c9** (cox-worker-5, release): `lost_cuts` 13 of 13, ryukei's determinism (97, no golden moved), clippy and fmt on ryukei. Fuzzing (boolean, intersect, general, tolerant, self_union) is running: https://github.com/Seiraiyu/ryucad/actions/runs/52601927813

**Runs on ac85f056b, before the guard**
- Seeded cuts (4,500 booleans on cones, frustums, cylinders, spheres and tori): main 3,789 right, 434 wrong, 277 refused; the branch 4,500 right.
- Grids through the `ryucad` binary, boxes against cones, judged by volume: plane 4,320, side 7,200, tip 4,320, far (0.5 to 5 mm) 3,840. Nothing right on main was lost. The 1,168 wrong in the side grid and 616 of the 622 in the plane grid came out right.
- Fuzzing, on 510504930 (the same kernel code), passed: https://github.com/Seiraiyu/ryucad/actions/runs/52581171902

**Still to run, once #2342 is merged in:** the full release-only list, ryucad's determinism, lib and corpus, all the sets above, and fuzzing again. In a second look (#2342) the guard will take every section edge; that rule isn't pushed yet.

🤖 Generated with [Claude Code](https://claude.com/claude-code)
