Fixes #2344.

A box cut into a cone's side could leave the cone whole and succeed. A post joined to it was dropped, and an intersection came back empty or as the whole box.

**Cause.** A plane that isn't square to a cone's axis can cut it in a hyperbola or parabola. `ss_exact`'s `Conic::runs` found where that curve enters the region the two faces share by testing 1,024 fixed angles. Near a cone's rim one step of the angle is centimetres along the curve, so a small box's whole stretch could fall between two tests. The pair then answered "no intersection", as a success. For the issue's 2 mm box at 80 mm, the stretch is a tenth of a step.

**Fix.** Samples may still find a curve, but no longer decide that there is none.
- What the samples leave out is proven to be off the region with interval arithmetic. A stretch found there is kept.
- Where neither can be done, or a closed-form curve can't be built, the closed form gives up. The pair is then traced, and refused as `Uncertain` if that fails too. There is no new error code.
- Sections the samples already found keep their bits.

**Guard.** Finding those curves lets cuts through that main refused or got wrong, and the steps after them can join such a cut wrongly by tens of nanometres (#2352). `check` passes such a body.
- When a tool's cut has a curve the samples missed, the faces beside all of that tool's section edges are checked. Faces that cross, or a flat face whose outline crosses itself, are refused as `Uncertain`.
- A section can also stay open: the box's sides are cut and its floor isn't, so all of the box was taken for in the cone. A unite then dropped it and an intersect kept all of it, both as sound bodies. Now, along a found curve inside both faces, the pieces on its two sides must differ (one in the other solid, one out), or the boolean is `Uncertain`.
- When a refused boolean is looked at a second time (#2342), both checks take in every section edge.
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
- `ryukei/tests/lost_cuts.rs`: ten named cases, each with subtract, intersect and unite, and one seeded test of small boxes on cones, frustums, cylinders, spheres and tori. Volumes are held to an estimate made without the kernel, because `vol(A - B) + vol(A and B) = vol(A)` holds of a cut that was missed altogether. Three more tests hold the guard to cuts it must refuse, and one to a cut it must not.
- `boolean/unsampled_tests.rs`: the mark that switches the guard on reaches split and merged edges, and leaves other tools alone; a second look's body is checked along its whole section. `ss.rs` tests it on the traced route.
- `ss_exact`: 4,000 seeded sections, regions of 0.1 um to 1 cm.
- `ryucad/tests/cone_cuts.rs`: box and extruded cuts and joins, a flat-bottomed hole, a counterbore, and a section view.

**Results against main**

Near touches: 3,564 booleans, the block's lid within 130 nm of the height where its side's plane touches the cone highest. Judged by points that must be in or out of the result.

| | main | this branch |
|---|---|---|
| a corner silently dropped | 1,348 | 107 |
| refused | 842 | 688 |
| no fault seen | 1,374 | 2,769 |

- All 107 are dropped on main too (#2351). Nothing that passes this test on main is refused or dropped here.
- Some unites with faces that cross, or that can't be measured, are bad on both; this test doesn't count them (#2353).

Aimed near touches: the reviewer's generator, 2,400 booleans with a floor or lid 0 to 1 um off that height. Judged by volume and by corner points together. Before the open-section check, 155 came out wrong; it refuses 116 of them, and 39 are still wrong (#2351).

Round-number boxes: 2,448 booleans with the lid at exactly the touching height, judged by volume. Wrong 274 on main, 0 here; right 1,578 and 1,944.

**Totals of "right" judged by volume are upper limits**, here and in the runs below: volume can't see a thin corner left out.

**Refused here, answered on main**
- 169 of the near touches (80 intersects, 82 unites, 7 subtracts). Main's answer dropped a corner in every one.
- 27 of the aimed near touches (12 intersects, 8 subtracts, 7 unites) that both tests call right on main, all within 0.1 um of touching.
- 18 round-number cuts (#2356), such as a 2.8 x 0.8 x 2.4 mm block at (77.2, -0.16, 3.6) against a cone r 100 h 30. Main returns the whole block or the bare cone, leaving off a corner about 1 um proud.

**Known limits**
- *Pinched faces are refused (#2357).* Blocks less a cone, and unites, where the cone's circle touches a block's edge close to a corner, so a flat face ends in a spike thinner than 0.1 um. In the plane grid, 13 of 4,320: 9 with the touch 1 um from the corner, 4 with it 50 um away (cone r 100 h 30, block 20 x 50 x 29 mm at (60, -0.05, 6)). The bodies are sound within tolerance. The 1 um ones mesh only at some chords. The 50 um one meshed at all ten chords tried, so it was probably usable. Main answered none of them.
- *Some cuts within 0.1 um of touching still lose a thin corner,* as on main (#2351), or are refused.

**Runs on 38809a9a7** (cox-worker-5): `lost_cuts`' new tests, ryukei's boolean and check unit tests, clippy and fmt on ryukei, and the sets above. #2342's own probe (4,138 poses, three operations): none of the 524 cuts #2342 brought back is lost. 13 poses differ from main, which lost a cut in every one: 12 now come out right, and one, where main returns the bare cone, is refused.

**Runs on ac85f056b, before the guard**
- Seeded cuts (4,500 booleans on cones, frustums, cylinders, spheres and tori): main 3,789 right, 434 wrong, 277 refused; the branch 4,500 right.
- Grids through the `ryucad` binary, boxes against cones, judged by volume: plane 4,320, side 7,200, tip 4,320, far (0.5 to 5 mm) 3,840. Nothing right on main was lost. The 1,168 wrong in the side grid and 616 of the 622 in the plane grid came out right.
- Fuzzing, on 510504930 (the same kernel code), passed: https://github.com/Seiraiyu/ryucad/actions/runs/52581171902

**Long run on 38809a9a7**
- The full release-only list: 70 commands, all pass, no golden moved.
- ryucad: determinism 106 of 106; lib 1,844 pass and 1 fails, `the_worktrees_that_hold_the_project`, because that box's git 2.39.5 has no `worktree add --orphan`.
- Fuzzing (boolean, intersect, general, tolerant, self_union) passed: https://github.com/Seiraiyu/ryucad/actions/runs/52612529068
- ryucad's corpus suite, with the pinned files fetched: 8 of 8, no count or manifest moved. Not run: its two tests marked as taking an hour or more (`nist_blend_deletes_under_a_budget`, `slow_pinned_assemblies_build_no_fewer_parts`).
- Grids through the binary, 19,680 cuts, none wrong: side 7,200 (6 refused), plane 4,320 (60), tip 4,320 (132), far 3,840 (20). Nothing right on main is lost.

🤖 Generated with [Claude Code](https://claude.com/claude-code)
