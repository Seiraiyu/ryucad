Closes #2356: all 18 cuts it lists now build and measure right. Subtracting the same nine blocks stays refused, for a reason of its own (below).

**Cause.** The block's lid is exactly as high as its end's plane touches the cone. So the cone's curve on that end is tangent to the lid's edge: 12 nm off it at the middle of the stretch, 48 nm at its end. A stretch was placed by its middle alone, so it was taken for the edge's and the end was never cut. The cut was then refused.

**Change**, only in a second look, after a first refusal:
- `intersect/face.rs`: a stretch whose middle is on an edge is placed at four more points. It is inside the face where one of them is and none is outside (`leaves_its_edge`).
- `boolean/classify.rs`: where no middle point tells which side a cut-off sliver is on, points near the ends of its arcs do.

**What it leaves refused, as on main.** My first version (6696092bf, never in a PR) lost pockets at cone tips and built four bad bodies. The two steps now keep out of places they can't judge. Of 156 results it newly built among 43,026 seeded poses, 114 are refused again:

| rule | refused again | of those, bad |
|---|---|---|
| a curve ending within a touch's reach (1 um) of the cone's tip | 71 | 3 |
| a group of pieces with an edge that near the tip | 35 | 0 |
| straight rulings | 6 | 0 |
| bodies meeting along an edge known only widely | 2 | 1 |

The two tip rules cost the most, so that is where a later fix can win results back. I checked the other 110 by points, volume where it could be cross-checked, `check` and `check_intersections`, but meshed only some of them.

The four bad bodies. `check` passed all of them:

| pose | operation | what was wrong | what caught it |
|---|---|---|---|
| 3420 | subtract | the cone's face crosses the box's within 0.8 um of the tip | `check_intersections`: `FacesCross` |
| 3420 | intersect | the same | `check_intersections`: `FacesCross` |
| 8008 | unite | a vertex pulled 0.42 um off the line it ends | `check_intersections`: `CannotCheck` |
| 9502 | unite | the cone's face has no region at the tip | only a fine mesh, and point queries (#2483) |

**The nine subtracts.** The cone less each block below is refused. In the second look the refusal is `NonManifold`, at the point where the lid touches the cone; the caller still sees the first look's `Uncertain`. The pocket breaks out of the cone in two slivers that meet at that one point, so the result would touch itself, which is refused by rule. That isn't this issue's cause, and I filed nothing for it. Cone r 100, h 30; mm:

| block | corner |
|---|---|
| 2.8 x 0.8 x 1.5 | (77.2, -0.16, 4.5) |
| 2.8 x 0.8 x 2.4 | (77.2, -0.16, 3.6) |
| 2.8 x 0.8 x 3 | (77.2, -0.16, 3) |
| 2.8 x 0.8 x 3 | (57.2, -0.16, 9) |
| 2.8 x 0.8 x 4.8 | (57.2, -0.16, 7.2) |
| 2.8 x 0.8 x 6 | (57.2, -0.16, 6) |
| 2.8 x 0.8 x 3.75 | (47.2, -0.16, 11.25) |
| 2.8 x 0.8 x 6 | (47.2, -0.16, 9) |
| 2.8 x 0.8 x 7.5 | (47.2, -0.16, 7.5) |

**Results against main** (this branch at ad2cb3e08 against main at 0852dd04d, #2350 included, both run on cox-worker-5; main has since been merged in again and hasn't touched ryukei)

| set | results | refused on main, now built | how the new bodies were checked, besides `check` and `check_intersections` |
|---|---|---|---|
| round-number boxes | 2,448 | 45: 18 intersects, 18 unites, 9 subtracts | volume; meshed at 100, 10 and 2 um |
| near touches | 3,564 | 81: 30 intersects, 30 unites, 21 subtracts | volume, points beside the block's corners; meshed at the same three |
| the reviewer's generator | 4,200 | 77: 31 intersects, 28 unites, 18 subtracts | volume, points beside the block's corners; meshed at the same three |
| seeded poses | 43,026 | 42: 14 of each | 4,000 points each; volume by adding the operations up; meshed at two chords |
| boxes with an edge through the tip | 8,910 | none | |
| boxes 50 nm to about 30 um at a cone's tip | 54,000 | 87: 35 intersects, 29 subtracts, 23 unites | about 3,900 points each; meshed at one chord |

- Nothing main gets right is refused, wrong or changed. In the poses and the tip boxes every other result has the same bytes as main's; with an edge through the tip, the same volume to the last bit; in the first three sets, the same verdict.
- **Not checked by volume:** the 52 tiny subtracts and unites, whose change is lost in the cone's own volume, and the intersects among the poses, which nothing independent was summed for. Both were checked by points. The tiny intersects are within 3% of a coarse sum where that sum has enough points to tell.
- One point of 3,927 is answered wrongly in a tiny unite (T1860). The body is right there: its mesh, at two chords, has the point outside. The point query flips its answer within 2 nm, as in #2416.
- The generator prints 6 intersects as `WRONG`, the same six bodies on both sides. They are right: a finer sum by formula agrees to about one part in a million, where the generator's own is too coarse for slivers that thin.

**One tiny box comes back uncut where main refuses it** (T14501: box 0.415 x 0.411 x 2.536 um, cone r 9.67 mm, h 636.8 mm). What the two share is 17 x 8 nm across, 0.53 um long and at most 3.8 nm deep, below the kernel's 10 nm resolution. Its operations agree both ways round: cone less box is the whole cone and box less cone the whole box, to the last bit of their volumes, and both intersects are empty. The unite is still refused, as on main.

**Not covered:** #2446, whose body still comes back with crossing faces.

**Tests**, both in `lost_cuts.rs`:
- `a_corner_a_micron_out_of_a_flat_cone_is_cut_off`: the issue's 18 cuts, each checked, its corner asked by a point, and the sliver cut off held to a sum by formula within 1%.
- `a_tip_is_not_settled_as_a_corner_beside_an_edge_is`: nine boxes at tips that this change must leave refused or right. The first seven each fail on my first version; the last two came back uncut from the version after it.

**Runs**
- cox-worker-5: clippy clean on ryukei; `release_only` passes.
- cox-worker-5: all 100 of ryukei's release test binaries pass at ad2cb3e08: 2,690 tests, none failed, 5 ignored.
- [Hosted suites](https://github.com/Seiraiyu/ryucad/actions/runs/52802601240), the same kernel code on main 0852dd04d: ryukei, ryustep, ryuformats and ryucad, ryucad's bars and corpus, three pinned Voron assemblies and the OCCT race. All 17 jobs pass: 5,782 tests, none failed, 35 ignored.
- [Fuzzing](https://github.com/Seiraiyu/ryucad/actions/runs/52802604757), ten minutes a target on the same code: boolean, general, intersect, tolerant and self_union, no crash. self_union managed only 16 runs, so it says little.
- **Not yet run:** timing against main, and the pose sets, suites and fuzzing again once #2503 is merged into this branch.

🤖 Generated with [Claude Code](https://claude.com/claude-code)
