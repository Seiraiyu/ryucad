## The local re-trim (decided in ryukei phase 13)

The design is document 399 in the Coxswain planning project `ryucad-ryukei`; this is its plan 13.A (phase 1).

- **API.** `tweak::Topology { Keep, Change }` on `MoveSpec`, `OffsetFacesSpec`, `ReplaceSpec` and `DraftSpec`. `Keep` is phase 9's engine, bit for bit. `Change` runs it first, and its result stands wherever it builds; where it refuses `EdgeVanishes`, `VertexSplits`, `FaceCollapses`, `SelfIntersecting`, `Unsupported { LoneVertex }`, or `Uncertain` at one of the input's vertices (the fixed engine's three-face form of a vertex splitting, `tweak::vertices`: a block's wall drafted past 1.05 rad carried its closing line to 1.6 along itself and found the vertex at 1.604), the re-trim (`tweak::retrim`) builds the result, and its refusal is the answer. Every other refusal (`TangencyBroken`, any other `Uncertain`, a spec's faults, a stop) is the fixed engine's. New refusals: `GapNotHealed { face }`, `HealAmbiguous { face }`, `RegionTooSmall { face }` (`TweakError` stays `Copy`).
- **The region.** The changed faces and every face sharing a vertex with one, grown at pinches until the frontier (edges between it and the faces outside) is rings.
- **The working body.** The faces outside as they are, and each region face as a sheet face of its own (`sheet::from_surface`) on its surface over a parameter box covering the region box: the region's faces' box grown by how far a changed face's vertex moves (an offset's distance, a rigid motion's or a foot's displacement), periodic directions whole, NURBS, extrusions and revolutions carried past their domains (`carried_by`), pipes, sweeps, offsets and bent surfaces not. One sheet through `layout::build_sheet`, every face its original's name.
- **The table.** `repair::resolve` over the pairs of working faces whose boxes meet, and each working face with the outside faces it shares a frontier edge with (which imprints the edge). Outside faces are never cut: one a working face crosses comes back whole.
- **Seeds.** Every piece of an outside face. Then design 399's rule 3: each region face with no frontier edge is seeded by its one piece whose inner point, taken back to the old surface, lies inside the old face (none where it has no such piece, or several). A moved face's seed says it survives, which a face moved out of the body doesn't (a groove's end wall offset past the plate's side): so the walk runs with every rule-3 seed, then, where that closes nothing, with the unchanged faces' alone. A region with no outside face (it is the whole body) takes one seed instead: its least-named face's one such piece, as plan 13.A wrote it for any shell no outside face seeds.
- **The frontier walk.** From the seeds, each edge a kept piece uses must be used by exactly one other kept piece the other way (edges the input had first, an edge whose partner may yet be reached deferred while anything else is forced). Where a partner isn't forced the walk searches its choices: the face's own piece across the edge first (a working surface cuts its neighbours along lines where, in the result, the neighbour runs on: a plate's side across a groove floor's plane), then pieces of other faces the other way, then, only where no closure keeps every piece as it is, the same way kept reversed (a boss slid over its plate's edge stands on the plate's top plane reversed under its overhang). At most `CHOICES` (4,096) tries: one closure is the answer, two or more `Ambiguous`, none the first failure (`Open`; `Clipped`: a kept piece on a working face's side).
- **The ladder.** A walk that fails or a result that self-intersects retries: the box doubled, then the region grown by a ring, twice, stopping once the region is every face (a departure from design 399's single retry: a wall drafted past its neighbour and a groove run through need the neighbour in the region). The last refusal stands; a stop answers at once.
- **Names.** Booleans' names for pieces, cuts and merges under the tweak's key; a new edge between faces that met in exactly one edge before and one now takes that edge's name, a new vertex where exactly one old vertex's faces meet its name; every other new edge is `EditRole::Edge` (role code 18) from its faces' names sorted (an ordinal where they collide), every other new vertex `EditRole::Vertex` from its edges'. The journal is `Modified` only for what changed, the fixed engine's rule: a face moved or whose boundary edges differ, an edge whose curve or ends moved, a vertex that moved; so a box's top raised through the re-trim journals what the fixed engine does. Scaffolding (working faces' sides) never reaches the journal; the input's entities that don't come back are `Deleted`.
- **Not built.** Sheets and region faces with laminar edges are refused (`NotASolid`, `LaminarFace`; 13.B's). Golden sections are 13.D's.
- **Testing.** Unit tests per module (`tweak::retrim::{region, working, body, walk, seeds, names}`, hand-built walks: a face running on across a cut, a closure without reversed pieces preferred, the search bounded), `tweak::retrim::tests` (a raised top's names and journal against the fixed engine's, an offset's reach, only an `Uncertain` at a vertex re-trims); `tests/retrim.rs` (a wall drafted past its neighbour as a wedge, a groove run through splitting its top, a pyramid's apex split against booleans, a boss slid over its plate's edge, phase 9's cases the same bits under `Change`, a broken tangency still refused, one thread and eight); `tests/work.rs`' `re_trims_are_bounded` (a 10 × 6 × 4 mm box's wall drafted 1.3 rad: 9,961 units, the same on every machine; on cox-worker-2, an AMD Ryzen 7 9700X shared with another session, a debug build). No golden moved.

## Delete faces (decided in ryukei phase 13)

The design is document 399 in the Coxswain planning project `ryucad-ryukei`; this is its plan 13.B (phase 2).

- **API.** `tweak::delete_faces(key, &body, &DeleteSpec { faces, heal })` (and `delete_faces_with` under `Work`) takes faces out and heals each gap: `Heal::Auto` (a cap where one closes the set, else growth), `Cap` or `Grow`. `tweak::feature_faces(&body, seed)` gives a hole's, boss's or pocket's faces. Refusals are `TweakError`'s: `CapNotOnFace`, `GrowWouldCap`, `NoFeature` (new), `GapNotHealed` (a set nothing surrounds, every face, or growth reaching the region's side at its largest: a slab's side), and the re-trim's; a sheet set that needs growth is `NotASolid`.
- **Sets.** Deleted faces in sets joined across shared edges (`tweak::delete::sets`), each with its boundary edges and its host loops: loops of surviving faces the set uses all round.
- **Holes.** A host loop is a hole when its fins' pcurves, 16 samples a fin unwrapped by periods, come back to their start, its signed area says it runs clockwise about the face's normal (an area within a part in 10¹² of its box's decides nothing: not a hole), it doesn't reach a cone's apex row, and its face keeps a loop or is a sphere or torus (`delete::hole`). A set is capped when every boundary edge lies on such a loop. A rim across two coplanar faces, a loop round a pole and a boss's top go to growth.
- **The cap** (`delete::cap`). The body laid out again (`sheet::copy_where`, then the layout as a solid, each piece in the region its faces were in, or `build_sheet`) without the sets' faces and their hosts' holes: nothing is constructed, and every surviving face, edge and vertex keeps its geometry bit for bit; checked by `check` and by `check_pairs_in` over pairs with a capped face near the gap. A cavity's region that comes apart is `Uncertain`. It doesn't go through the re-trim, which would give the same body but re-imprint every other loop of the host (decided on plan 13.B, question 327: a departure from design 399, which made the cap the re-trim's own answer).
- **Growth** (`delete::grow`). The re-trim with `Changes::deleted`: deleted faces are in the region but have no working face, and the deleted faces' box diagonal joins the reach. With faces deleted, a face whose pieces include one alone that uses no clipped side seeds the walk with it (a growing face's inner points lie in the strip it grew by): a rounded box's 20 blend faces, which leave no face outside the region, grow back to the box. Caps run first; the sets left grow one at a time, in order of each set's least name, each on what the sets before it left (ryukei phase 16; 13.B grew them in one re-trim).
- **Journal.** A cap: hosts `Modified`, deleted faces and the edges and vertices that went `Deleted`. Growth: the re-trim's, each deleted face and each of its edges that went `Replaced` by the new edges between faces round its set (a fillet and its rails by the sharp edge), else `Deleted`.
- **Measured.** On bc2 (cox-worker-3: Intel Core Ultra 5 250K Plus, debug build, 4 rayon threads): a fillet grown back in about 10 ms, a through hole capped in about 5 ms, a rounded box's 20 blends in about 11 ms; `tests/delete_faces.rs` in 1.3 s on cox-worker-4 (AMD Opteron 6380, debug, 4 rayon threads, shared at a load of about 7); `tests/work.rs`' `deleting_faces_is_bounded`: cap 4 units, grow 705 units (the same on every machine).
- **Testing.** Unit tests in `tweak::delete::tests` (holes and hosts, the cap bit for bit, the fillet's journal, the boss's feature, refusals) and `tweak::retrim::tests` (growth, the seed rule, the slab); `tests/delete_faces.rs` (holes, a counterbore with its fillet, a boss with its foot fillet, a pocket, an edge's fillet and chamfer, a rounded box, a step, refusals, names, one thread and eight); `tests/work.rs`' `deleting_faces_is_bounded`. No golden moved; golden sections, the property test and fuzzing are 13.D's.
- **Limits.** Growth on a sheet; a cap of a rim over split coplanar faces (it grows instead, through the re-trim's coincident working faces); a cap of a region with cavities that comes apart.

## Blend recognition and edits (decided in ryukei phase 13)

The design is document 399 in the Coxswain planning project `ryucad-ryukei`; this is its plan 13.C (phases 3 and 4).

- **API.** `tweak::recognise_blends(&body, &RecogniseOptions { tolerance })` (and `_with` under `Work`) gives a `Recognition`: `blends`, each `Recognised { faces, kind, supports, chain }` by least face name, and `corners`, each `Corner { face, blends }` (a departure from design 399's `Vec<Recognised>`: corners join blends, so they are listed apart). `delete_blends(key, &body, &DeleteBlends { max_size, faces, options })`, `resize_blends(key, &body, &[(face, kind)])` (and `_with`), and `blends: Blends` (`Keep`, phase 9's, or `Rebuild`) on `MoveSpec`, `OffsetFacesSpec`, `ReplaceSpec` and `DraftSpec`. Refusals: `TweakError::NotABlend { face }`, `BlendLost { face, reason: BlendLoss }` (the blend's own refusal in a word: its edge names belong to a body the caller never had), `BadTolerance` (outside `[LINEAR_RESOLUTION, TOLERANCE_CAP]`). The default tolerance is 10 µm.
- **Fillets.** A face on a cylinder, a torus, a pipe, or a NURBS certified within the tolerance of a cylinder or torus (`tweak::blends::fit`: the centres of its larger curvature at a 3 × 3 grid give the candidate, `coincide::within_implicit` certifies every patch), whose rails, the edges not running across its spine, *roll on* exactly two faces: the stretch of spine under each rail lies on its support's offset by the radius, one way or the other, as one stretch `intersect::curve_surface` certifies whole. That is the design's rule (the spine at distance `r` from both supports along their normals), certified exactly; enclosing both faces' normals along an edge and asking their cross product to vanish could not certify a torus's or a sphere's rails (each normal's enclosure is as wide as the stretch turns, so it never narrows enough), and stayed for chamfers' chains. A face turning a half turn or more between its supports (a slot's end) is no fillet.
- **Chamfers.** A plane or cone face (a flat spline as its plane, `blend::spine::twin`) whose edges to two faces are each set back a constant distance from where those faces' surfaces meet, in closed form: two planes in a line, a plane square to a cylinder's or cone's axis in a circle; a spline edge counts when every control point lies within the reach of one line parallel to the meeting (the hull holds the curve). Of the pairs that read so the one setting back the least share of its supports' width wins (a mitred chamfer's end neighbours read as supports too, set back farther), under `CHAMFER_SHARE` (0.4); two pairs alike read nothing. A two-distance chamfer is `Distances`; `DistanceAngle` comes back as its distances. A chamfer standing on a chamfer is left out, the narrower kept. Ruled-spline chamfers between curved rails, and chamfers on spline cones, aren't recognised.
- **Corners and chains.** A sphere face every edge of which runs into a fillet of its radius whose spine passes through its centre is a ball corner. Faces on one surface with the same supports and size are one blend; fillets of one size across an edge that is a section of both their canals, and chamfers of one size across a tangent edge, are one chain.
- **Deleting.** The blends picked (by size and by face), closed over their chains and the corners they reach (so a rounded box's fillets go together), deleted by 13.B's growth.
- **Making again.** The blends deleted by growth, the step (a resize's nothing, a tweak's tweak) made on the sharp body, and each blend made again by one `blend::blend` call on the edges between its supports. Where it refuses `Overflow` at one of its supports, a cap-closed feature on that support whose loop lies nearest the overflowing edge (a hole) is capped, the blends made on the capped body, and the feature cut back: its plug is the lump of the capped body the sheet of its faces divides off (`boolean::divide`), subtracted; an addition (a boss) is the lump of the body the sheet of the capped host divides off, united. Up to 8 features.
- **Names.** A blend made again takes its old faces' names from its own journal (the faces `Replaced` the edges it was made on: one new for one old, else paired by coincident surfaces); a feature recut takes its faces' names through the booleans' `Placed` and `Split` events where one live face remains; then every other new face takes the name of the one old face with the same named neighbours, round by round, and edges and vertices the names of the old ones with the same faces round them. The journal is the net of the steps: their splits, merges and replacements whose names either body holds, `Modified` for what a step touched, `Deleted` and `Created` for what went and came. A rounded box resized whole, a fillet or a chamfer resized, and a top raised past its fillet keep every name.
- **Which blends a tweak rebuilds.** Only where the tweak refuses one of `TangencyBroken`, `EdgeVanishes`, `VertexSplits`, `FaceCollapses`, `SelfIntersecting`, `GapNotHealed`, `HealAmbiguous` or `RegionTooSmall`: the blends standing on a changed face or on a face next to one, or holding or standing on the faces round the entity the refusal names; never when the tweak names a blend's face itself. Otherwise the tweak's own result or refusal stands, bit for bit.
- **Work.** Recognition charges a unit a face and its curve searches; deleting and making again charge as growth, blends and booleans do.
- **Testing.** Unit tests in `tweak::blends::tests`; `tests/blend_recognition.rs` (a rounded box's 12 fillets and 8 corners, a chamfered box's 12 mitred chamfers, a boss's concave foot, a hole's two-distance rim, spline forms, near-blends and plain bodies left out, refusals, one thread and eight); `tests/blend_edits.rs` (against exact volumes: blends under a size deleted, a named blend deleted, a fillet, a chamfer and a whole rounded box resized with every name kept, a top raised and a side offset past their fillet rebuilt, a hole moved into a fillet's strip, a tweak naming a blend face left alone); `tests/work.rs`' `recognising_and_editing_blends_is_bounded`. No golden moved; the `blend_recognition` golden section, the property test, the corpus and fuzzing are 13.D's.
- **Limits.** Resizing one edge of a rounded box with ball corners makes rolled corners the blend refuses (`BlendLost`, `Uncertain`). A hole moved through the support's side as well is the re-trim's own refusal. Ruled-spline chamfers aren't blends here.

## Hardening and references (decided in ryukei phase 13)

The design is document 399 in the Coxswain planning project `ryucad-ryukei`; this is its plan 13.D (phase 5).

- **Cases from bytes.** `ryukei_testkit::edit_bytes` makes direct edits from bytes:
  - a body as `tweak_bytes` makes it;
  - faces or a feature deleted (`Heal::Auto`, `Cap` or `Grow`);
  - a tweak with `Topology::Change`, half the time with `Blends::Rebuild`;
  - blends deleted (those under a fraction of the body's size, or one by face);
  - one blend resized: to its own size, half or one and a half.

  Blend edits take blended bodies. `run` recognises blends and finds features under the case's `Work`.
- **Property test.** `tests/edit_props.rs` (release only, its own full.yml step) runs 128 seeds. Every result must:
  - check clean;
  - mesh;
  - hold mass's bound;
  - account in its journal for every face;
  - give the same bits on one thread and eight.

  A resize to its own size must give back every name, and every refusal must be typed. On cox-worker-4 (AMD Opteron 6380, release, load 5 to 7), 2026-11-10:
  - 39 built, 38 refused, and seed 76 past the 120 s deadline, in about 317 s;
  - by kind:

    | Kind | Built | Refused |
    |---|---|---|
    | delete | 4 | 9 |
    | delete feature | 0 | 6 |
    | delete blends | 9 | 9 |
    | resize | 9 | 5 |
    | move | 5 | 1 |
    | offset | 6 | 2 |
    | replace | 5 | 3 |
    | draft | 1 | 3 |

  `KNOWN_SLOW` was seed 76 (#659); ryukei phase 16 emptied it. Seeded blends are recognised back: 55 judged and 5 ruled chamfers counted, in 66 s. Not read back: 32 and 92, by design (`CHAMFER_SHARE`); 39, 100 and 102 (#660) are read back since phase 16.
- **The fixes found.**
  - **A capped rim's chamfer** (`recognise::chamfer`): a support every edge of which the chamfer bounds (a disc capping a rim) has share 0. Its width had been read from its one vertex, which lies on the rail, so the chamfer was never read. No golden moved.
  - **A cancel that didn't land:**
    - What was unmetered: the local re-trim's ladder and its working sheets, whose sides were fitted on a free meter.
    - What changed: the re-trim polls before each rung and working face, and fits its working sheets' sides on its own meter (`sheet::from_surface_in`; `from_surface` is unchanged).
    - What it cured: NIST FTC 10's blends, cancelled at 20 s, answered after 1,037 s while planning. The `edit` fuzz target's first find, cancelled at 30 s, answered at 40 to 43 s on cox-worker-4 (release, one rayon thread), and under instrumentation ran past libFuzzer's 600 s. Both now answer at the cancel.
    - Its tests: `fuzz_regressions.rs`' `a_cancel_stops_an_edits_working_sheets` and ryustep's `a_cancel_stops_deleting_ftc_10s_blends`.
    - No golden or work unit moved in the existing suites.
- **Fuzzing.** The `edit` target is in fuzz.yml (6 GiB, a 600 s timeout). On cox-worker-4 (load 8 to 27, other sessions):
  - before the cancel fix: a three-minute smoke made 787 runs with no find, and the first hour stopped at 43 minutes on the timeout above;
  - after it: 2,097 runs over the hour, a corpus of 824, peak RSS 2,951 MB, and no crash, timeout or running out of memory. The old timeout's input became a slow unit, cancelled at the deadline.

  Uncancelled, that input still refuses `Uncertain` after about 200 s in release (#647).
- **Goldens.** `retrim`, `delete_faces` and `blend_recognition` are new; every other section is unmoved.
- **The committed corpus** (ryustep's `tests/defeature.rs`, release only; cox-worker-4, load 9 to 18, 440 s): 0 defeatured, 8 refused, 3 past the 120 s deadline, 16 with no blend under 2 mm. The refusals:
  - CTC 01, 03 and 05 `Uncertain` (#650);
  - FTC 06 and 09 `HealAmbiguous` (#651);
  - FTC 07 and 10 past the deadline (#652);
  - FTC 08 `Uncertain` (#653);
  - CTC 04 past the deadline (#654).

  A rounded box written to STEP in millimetres and healed back is defeatured to the box.
- **The pinned corpus** (`pinned_bodies_defeature`, then in `ryukei-bench`, since phase 16 in ryustep's `defeature.rs`; by hand in the devcontainer; cox-worker-4, load 5 to 11): `pinned corpus: 0 defeatured, 19 refused, 9 past the deadline, 5 with no blend under 2 mm, in 1360.4 s`. The refusals are the committed corpus's kinds in other editions (comments on #650 to #654), and six fitting none of them (#658):
  - FTC 06's and STC 06's AP242 editions `Uncertain`;
  - FTC 11's and STC 09's `HealAmbiguous`;
  - STC 10 `Uncertain`;
  - OCCT's `linkrods.step` past the deadline.

  Two departures from the plan's test:
  - Each delete is cancelled at 120 s, as `defeature.rs`'s are. Uncancelled, FTC 07, FTC 10 and STC 07 took 17 to 24 minutes each to refuse `ExtensionUnsupported`.
  - Only blends under 2 mm count. Bodies whose blends were all larger had been counted as defeatured.

  One narrowing of "checks clean": a `CannotCheck` pair the body already had before the delete, by its faces' names, may stay. That uncertainty is the import's (CTC 02's AP242 edition, #264). A crossing, an overlap, or a pair that could be checked before still fails.
- **References.** `ryukei-bench`'s `defeaturing` test (devcontainer, `--features occt`) runs `BRepAlgoAPI_Defeaturing` through the shim (`Solid::defeature`, on one thread, without history). Five cases are held to their closed forms: a through hole, a boss, an edge's fillet, its chamfer and a rounded box's every blend. ryukei and OCCT agree on each; OCCT's volumes and times are printed.
- **The bar.** OCCT ran past an hour on the 1,000-hole plate, so it is timed on 100 holes, a lower bound for 1,000; that is a departure from design 399's like-for-like race. Three runs on cox-worker-4 (AMD Opteron 6380, devcontainer, OCCT 7.8.1, release, one test thread, `RYUKEI_BARS=1`), 2026-11-10:

  | Run | Load | ryukei, 1,000 holes, one thread | OCCT, 100 holes | Ratio |
  |---|---|---|---|---|
  | 1 | 9.0 → 6.9 | 0.226 s | 73.2 s | 0.0031 |
  | 2 | 6.9 → 6.4 | 0.218 s | 67.0 s | 0.0033 |
  | 3 | 6.4 → 9.2 | 0.224 s | 68.9 s | 0.0033 |

  OCCT's volume agrees in every run.

## Blend deletes on the corpus (decided in ryukei phase 16)

The design is document 444 in the Coxswain planning project `ryucad-ryukei`; this is its plan 16.C. Question 425's bar: every committed body with blends under 2 mm defeatured and checked clean within 120 s on one thread.

- **Full rounds.** A face between supports whose own normals, at the middles of a rail each side, turn more than π − `FULL_ROUND` is no fillet (`recognise::fillet`). The 1.41 mm round top of a rib 0.635 mm thick in NIST CTC 03 to FTC 09 is one: one wall lies 4.7 µm inside the round's tangent, so its arc runs 0.08 rad past a half turn, which `acos` of the face's own normals folds back below it. Its walls face apart and never meet, so growth couldn't close it.
- **One working face for a surface's faces** (`retrim::absorbed`). Region faces left as they are that share an edge with another such face on the same surface, the same way round, take the least-named one's working face; the journal merges them into it (`Merged`, the child that least name). FTC 09's hole walls, each two half cylinders carried a whole turn, gave coinciding working faces and closed two ways.
- **Growth one set at a time** (above, under Delete faces). Separate gaps' choices multiplied in one walk: CTC 01's three fillets each grew alone in 0.7 s and together passed `CHOICES`. Grown one after another, a delete of two far-apart sets gives the bits deleting one and then the other does.
- **The re-trim's check.** Only pairs with a face the re-trim made (`check_pairs_in`): the faces outside the region come back as they were. One whole check of CTC 04's result spends 4,790,266 units; a fillet's delete now spends 42,584. Fewer units moved ryucad's rebuild golden (`deletes`, `topology_tweaks`, `blend_edits`), whose edit reports record what they spent; with that left out, the hashes are main's.
- **Ambiguous walks** name the first piece two closures differ on, or the seed past `CHOICES`; they had named the first seed, an unrelated outside face. `CHOICES` stays 4,096.
- **The carry cap** (`retrim::working`). A carried bounded surface goes at most its domain's own length past each end: FTC 07's NURBS was carried from a few units to v ∈ [−37, 20], its working sheets fitted for 102 s. #647's case answers in 3.5 s (26.7 s before).
- **Pairs met with slack** (`WorkBody::pairs`). Working faces' boxes are grown by each face's tolerance before they are overlapped, as `face_face` grows them: FTC 08's pocket wall is tangent to its corner cylinder and lies 3e-17 m outside the cylinder's box, so the pair was never met and the cylinder ran on to its clipped side.
- **A delete's periodic faces carried less than a turn** (`working::delete_turn`). In a delete (no face moved or given a new surface), a kept periodic face is carried over its own pcurves' span and a sixteenth each way, not a whole period, when every edge it shares with a deleted face runs that whole span (so it never has to grow round its axis across one); a face standing for others on its surface keeps the whole turn. Carried whole, FTC 08's eight quarter-turn corner cylinders put their back three quarters across the pocket and the walk passed `CHOICES`.
- **`Scope::Rung`.** Each rung of the ladder runs under its own cap, `1 << 24`: 16 times the largest rung that builds (1,009,883 units, FTC 08's pocket floor, a 33-face region at rung 0, in a pinned edition), rounded up to a power of two, measured with `work-stats` over `retrim`, `delete_faces`, `blend_edits`, `tweaks`, `drafts`, `edit_props`, `work`, `fuzz_regressions`, `tweak_props` and ryustep's `defeature` with the pinned bodies (cox-worker-2, AMD Ryzen 7 9700X, 2026-11-11). The cap binds each task of a parallel map, not a rung's sum: a rung of many uncertain pairs still spends up to the cap on each.
- **The direct-edit fixes.**
  - An inside-out re-trim is `FaceCollapses`, never a panic (#704): `repair::resolve` leaves an inside-out result to its caller in debug builds too, the re-trim refuses it, a self-union refuses it `Topology(Inconsistent)`, and a global offset keeps its debug assertion.
  - A delete whose region is the whole body seeds every face it keeps by rule 3, not one face alone (#692: a drilled plate's side deleted closed from the hole's wall alone, its plug). `measure::mass` already reads each face's sense: #692's "+282.7 mm³" was that plug, the right way out.
  - `check_intersections` decides a curved solid's orientation (#692): once no faces cross, overlap or go unchecked, one `winding_off` ray just outside a face of each solid region with a face `check` can't sum; not zero is `NotOutward`. It lives there, not in `check`, since an offset's envelope, which `check` must pass, self-intersects and winds −1 round most of its faces. No unit is charged; CTC 04's check took 3.97 to 3.99 s before and after (one thread). The re-trim refuses a curved result inside out `FaceCollapses`.
  - A kept straight edge whose vertex would move past its other end is `EdgeVanishes`, not `Uncertain` (#687), so `Blends::Rebuild` rebuilds there.
  - A face the table split whose pieces all merge back into one face takes its name again (#691): the groove's plate keeps its four sides' and its bottom's names. It moved the determinism golden's `retrim` section, nothing else.
  - A chamfer's support is as wide as points along its edges reach (#660): seeds 39, 100 and 102 are read back.
- **Measured** (cox-worker-2, AMD Ryzen 7 9700X, 8 cores, shared with other sessions; one thread a delete, release).
  - The committed corpus (`defeature.rs`' `imported_bodies_lose_their_small_blends`, `RYUKEI_BARS=1`, load 1.9 before and 1.7 after, 200 s for the file):

    | Body | Result |
    |---|---|
    | CTC 01 #0 | 3 blends, 139 → 136 faces, 0.43 s |
    | CTC 03 #0 | 3 blends, 139 → 136, 0.26 s |
    | CTC 04 #0 | 3 blends, 517 → 514, 4.35 s |
    | CTC 05 #0 and #2 | 3 blends, 208 → 205, 13.3 s |
    | FTC 06 #0 | 3 blends, 144 → 141, 0.48 s |
    | FTC 07 #0 | 87 blends, refused `Uncertain` in 85 s (`KNOWN_REFUSED`, #652) |
    | FTC 08 #0 | 33 blends, 270 → 237, 2.98 s |
    | FTC 09 #0 and #1 | 11 blends, 158 → 143, 0.49 s |
    | FTC 10 #0 | 86 blends, refused `Uncertain` in 65 s (`KNOWN_REFUSED`, #652) |

  - The pinned corpus (`pinned_bodies_defeature`, tightening on): `pinned corpus: 17 defeatured, 9 refused, 2 past the deadline, 5 with no blend under 2 mm, in 642.3 s` (load 3.2 before, 4.6 after, beside other builds). Defeatured: CTC 01, 03, 04 and 05, FTC 06, 08 and 09 in their AP203 editions, CTC 01 and 03 to 05 with PMI, and the AP242 CTC 05, FTC 06, FTC 08, STC 06, STC 08 and STC 09 (0.14 to 5.4 s). Refused: FTC 07 and 10, and STC 07 and 10, their AP242 twins (`Uncertain`, 30 to 97 s; FTC 07's AP242 edition past the deadline: #652's tangent seams); CTC 02 in two editions (`Uncertain`, 2.9 and 67 s); FTC 09's AP242 edition (`Uncertain`, 1.1 s); FTC 11's AP242 edition (`GapNotHealed`, 0.8 s); OCCT's `linkrods.step` past the deadline (#658 holds each).
  - #647's bytes refuse `Uncertain` in 3.5 s (3,489,400 units); `edit_props`' seed 76 refuses `RegionTooSmall` in 24.0 s; `edit_props` builds 40 of 78 edits, none past the deadline.
- **Limits.**
  - FTC 07 and FTC 10 (#652): see Plane stops and the bars (phase 19.B).
  - A hole whose wall is two half cylinders can't have its rim filleted or chamfered (`blend` refuses `Topology(Inconsistent)`, #723).
- **Testing.** `blend_recognition.rs`' `a_ribs_full_round_is_no_fillet`; `delete_faces.rs`' `far_apart_sets_grow_as_one_after_another` and `deleting_a_drilled_plates_side_is_refused`; `retrim.rs`' `an_offset_past_the_opposite_side_collapses` and the groove's names; `drafts.rs`' `a_wall_drafted_past_its_neighbour_keeping_topology_loses_an_edge`; `fuzz_regressions.rs`' `the_edit_targets_first_find_answers`; unit tests in `tweak::retrim::{walk, working, body}`, `work` and `check`; ryustep's `defeature.rs`: `ftc_09s_split_holes_lose_their_countersinks`, `a_delete_checks_only_its_own_pairs`, `ftc_08s_pocket_floor_loses_its_fillets`, `ftc_07s_and_ftc_10s_blends_are_deleted` (ignored, #652), the committed corpus's bar with `KNOWN_REFUSED`, and `pinned_bodies_defeature` (ignored until the corpus is fetched).

## Known seams (decided in ryukei phase 18)

The design is document 551 in the Coxswain planning project `ryucad-ryukei`; this is its plan 18.C (#652, #658).

- **The case.** Two kept region faces tangent along an edge of the input have working faces that, carried past the edge, meet tangentially along its curve. No trace can certify a crossing there.
- **The rule** (`intersect::known`, `WorkBody::seams`, `table::build_seamed`).
  - **What is recorded.** The re-trim records each input edge whose two faces are kept, unchanged working faces (`still`) tangent along it (`classify::tangent` is `Ok(true)`). Each seam carries both fins' pcurves, moved by whole periods into the working faces' boxes (`retrim::body::seam_for`).
  - **The order.** The table first traces such a pair under `SEAM_TRACE_FIRST` (`1 << 16`) units, so a pair that settles there settles as before. Failing that, it meets the pair along its seams (`known_seam`). Failing that, it traces the pair whole.
  - **Running on.** A seam is run on along its own curve where both pcurves are lines in the parameter plane: a line over the faces' shared box, a circle or an ellipse a whole period.
  - **What it needs.** It is certified within `SEAM_SLACK` (10) edge tolerances of both surfaces through its pcurves (`pcurve_certified`). It is taken only where one face keeps off the other's surface outside the tangent strip `sqrt(2 × size × 100 tol)` (`beside::face_beside_rails`, the check's ladder `1 << 9`, `1 << 12`, `CELLS`).
  - **Placing.** The branch is then cut and placed as a traced one is (`face::placed`, split out of `face_face_over`). Nothing else is traced: a trace over the region less the strip would end short of the seam, and its boxes would hold points the strip doesn't certify.
  - Booleans, self-unions and global offsets don't change (`repair::resolve` passes no seams; `boolean::table::build_capped` takes `None`).
- **Withheld:**
  - pcurves other than lines past the edge's own interval;
  - a seam not certified within ten tolerances;
  - faces neither of which keeps off the other beside the seam. A pipe-like round's straight run carried past the circle where it meets its corner torus enters the tube on the bend's inner side and leaves it on the outer, so the two cross along curves from the circle. FTC 07's torus pair is that case, committed as a NIST cut.
- **What it doesn't reach: FTC 07 and FTC 10** (#652's census, Task 1). Design 551's premise, two kept region faces tangent along an edge with line pcurves, describes none of their failing pairs.
  - In FTC 07, four of seven failing pairs have one face outside the region, across a frontier edge (the torus pairs are tangent and cross past the seam).
  - Every pair against a NURBS face is tangent only partly along its edge (`classify::tangent` refuses `PartlySmooth`), with NURBS pcurves.
  - With all of them set aside, a non-tangent plane/plane pair at the frontier refuses behind them in both bodies.
  - So `KNOWN_REFUSED` keeps both, and question 820's carry-stop trial was skipped with the coxswain's agreement: settling FTC 07's torus pairs would leave its five partly smooth pairs, and FTC 10's four are all partly smooth. Frontier and partly smooth seams are ryukei 19's.
  - Plan 19.A holds frontier and partly smooth seams and stops runs at their iso seams (below).
- **The pinned editions** (#658, Tasks 11–13): `17 defeatured, 9 refused, 2 past the deadline, 5 with no blend under 2 mm`, 16.C's tally exactly. `PINNED_DEFEATURED` asserts that those 17 stay defeatured. Design 551 expected #652's AP242 twins there, but they don't build. The causes still standing:
  - **Frontier and partly smooth seams:** STC 07, STC 10, FTC 07 and FTC 10 in their AP242 editions, CTC 02 in both AP203 editions, and linkrods. CTC 02 with PMI is a single frontier seam, a closed ellipse tangent all along; with that one pair set aside, the delete builds.
  - Ryukei phase 19 holds these seams. Where each edition stands now is under Plane stops and the bars (phase 19.B).
  - **FTC 09 AP242:** the split of a cone face that runs down to its own apex fails (`split::split`, a pole).
  - **FTC 11 AP242:** the walk is ambiguous in the delete's second re-trim, then `Clipped` (`GapNotHealed`).
  - **linkrods:** every one of its eight chains runs past 150 s. A rung's cap bounds each parallel task of its table (`Meter::par_map` gives each the room left), not their sum, and chain 6's rung spent 84.4M units under `RUNG`'s 16.8M.
- **What moved.** Golden section `known_seams` was added: a block's rounded vertical edge, the top edges' tangent chain filleted, and the small fillets deleted. Its delete records two seams of sixteen pairs. The meeting's bits are pinned in the crate (`known::tests::known_seams_hash`). No other ryukei or ryucad golden line moved, and checks and deletes ran the same on main and the branch (none more than 5% apart).
- **Measured** (cox-worker-2, AMD Ryzen 7 9700X, one thread, 2026-11-14, load 0.7–3.5; branch `ea1dcb8a` against main `0d7ec782`):

  | Bar | Result |
  |---|---|
  | Check, MSOP-8-1EP (#303) | 45.1 s, 8,215,098 units. Unmet (30 s); the test holds 60 s |
  | Check, no undecided pinned pair (#264) | CTC 02 AP242 #1341's `cannot_check` pair stays. Unmet |
  | Check, the thread (#698) | ryucad's sweep 14.5 s, ryukei's twin 6.4 s, no `CannotCheck`. Met |
  | No check or delete slower | identical results; largest move −5%. Met |
  | Self-union, molex (#585) | `PiecesTouch` beside the split span in 9.2 s (main 9.1 s, the same refusal). Unmet |
  | PCBA interference (#436) | 0 unchecked of 1,214, byte for byte with main; interference 95.3 s (main 92.6 s, four threads). Met |
  | Blend deletes, committed (#652) | FTC 07 refused in 85.1 s, FTC 10 in 50.9 s (`KNOWN_REFUSED`). Unmet → ryukei 19 |
  | Blend deletes, pinned (#658) | 17 / 9 / 2 / 5 in 666 s; FTC 07 AP242 and linkrods past the deadline. Unmet |

  step-hunt over `committed` and `nist` (four jobs, `--stages ref`): 90 cases, no slow or timeout finding (the slowest stage 3.31 s), and the two known failures, as in 18.B's run. Fuzzing (`edit`, `boolean`, `self_union`, 30 min each under ASan, cox-worker-4 at load 15–19): no crash, timeout or OOM, nothing in the re-trim or `known`.
- **Testing.**
  - Unit tests: `intersect::known`'s (a plane tangent to a cylinder met along the line to the faces' ends; turned 0.3 rad, and 10 µm into the tube, withheld; a cylinder carried past its torus seam withheld), `known_seams_hash`, `beside::rails_tests`, `face::swap_tests`, `retrim::body`'s `kept_faces_tangent_along_a_round_record_their_seams`, and `flat`'s `a_middle_flat_span_is_never_split`.
  - The NIST cut: `retrim::tests::ftc_07s_seam_pair_crossing_past_its_seam_is_withheld` (`nist_ftc_07_seam_input.body` and `nist_ftc_07_seam_work.body`).
  - ryustep's `defeature.rs`: `ftc_07s_and_ftc_10s_blends_are_deleted` (ignored: frontier and partly smooth seams), `KNOWN_REFUSED`, and `pinned_bodies_defeature` with `PINNED_DEFEATURED`.

## Held seams and iso stops (decided in ryukei phase 19.A)

Design 642, plan 19.A (#652, #658).

- **Held seams.** `tweak::retrim::held` records each input edge that meets all of these:
  - it has two fins, both with pcurves;
  - its two faces both stay (outside the region, or `still`), and at least one of them is a working face;
  - `classify::tangent` calls it tangent all along (`Ok(true)`) or in places (`PartlySmooth`).

  Each held seam has a kind. It is *frontier* when one face is outside, *fixed* when every face round both ends stays (a closed edge's one vertex is its end), and *running* otherwise. An absorbed face counts as not staying. `WorkBody::seams` builds the table's `Seams` from the held seams, outside faces included, and `seam_for` no longer judges tangency.
- **Met along the edge.**
  - A frontier or fixed seam is the edge itself, never run on, whatever its curve and pcurves (`SeamKind`, `known::run_on`). A running seam keeps 18.C's rule.
  - `known_seam` certifies first by keep-off (18.C's), then by the section plane. The section plane needs the seams on one planar curve (`beside::section_plane`) and each face on its own side of that plane outside the strip (`face_beside_rails`, and `beside::opposite_sides`, which the check now shares). A face carried past the seam crosses the plane, so the second certificate holds only for faces that end at it.
- **Refitted pcurves** (a departure from design 642's "the input's own pcurves"). `pcurve_certified` takes only lines and polynomial splines. Where a seam's pcurve is a conic (CTC 02's `Ellipse2` on its NURBS face) or a rational spline (FTC 07's partly smooth ellipse), `known::refit` fits one to the seam's curve on that surface (`fit_pcurve_within`, certified) and moves it by whole periods to where the edge's own pcurve lies.
  - The refit is asked for the edge's own tolerance, not `SEAM_SLACK`, which still bounds what is accepted. The fit reports at least what it is asked for, so asked for the slack, the seam took ten times its tolerance, and a delete's next re-trim ten times that (CTC 02: `ToleranceTooLarge`, 6.9e-4 m).
  - No new tolerance rule, and no golden moved.
- **Iso stops.** `held::iso_stops` ends a working face's rect half a strip past a held seam with fixed ends. The margin is half of `known::seam_strip`, from the input faces' box and the edge's tolerance, so no more than what `known_seam` takes. A stop applies only where all of these hold:
  - the seam's pcurve on the face is iso (`held::iso`: a `Line2` along a parameter, or a `Nurbs2` whose control points share that coordinate bit for bit);
  - the pcurve lies at the end of the face's own box;
  - every fin running along that end is such a seam;
  - the direction isn't a whole period.

  The margin in parameters is the model-space margin divided by `first_bound`'s bound on `|P_u|` or `|P_v|`.
- **The retry with stops.** A rung is built as before. Where it refuses `Uncertain` at a pair with held seams (`Rung::Held`), `settle` builds it again with stops, under its own `Scope::Rung` cap. The stopped build's answer stands, except where its walk fails or nothing stops (`Rung::Walked`, `Rung::Unstopped`). Then the first build's `Uncertain` stands, since building it again would only repeat it. Stops never come from the first build, so bodies that built before keep their bits. `retrim_with(…, Stops::Never, …)` is the tests' re-trim without stops.
- **Census II** (#652, #658; on main's code with failing pairs skipped):
  - **FTC 07:** seven pairs.
    - Pairs 1 and 2: an outside cylinder against a NURBS run, frontier, `PartlySmooth`, both pcurves iso.
    - Pairs 3 and 4: an outside torus against a cylinder run, frontier, `Ok(true)`.
    - Pair 5: NURBS/plane, running, `PartlySmooth`; the plane is one-signed over the NURBS face (keep-off).
    - Pairs 6 and 7: NURBS/cylinder ellipses, running, `PartlySmooth`, rational pcurves, both faces on both sides of the plane.
  - **FTC 10:** four running `PartlySmooth` pairs: two sphere/NURBS (keep-off) and two cylinder/NURBS along splines (no section plane).
  - **The pinned editions:** CTC 02 with PMI has one frontier ellipse (keep-off). CTC 02's geometry-only edition and STC 07 have tangent `Uncertain` pairs, which aren't held. FTC 07 AP242 has 41 held pairs and 178 failing pairs that share no edge. Linkrods has 14 held pairs, 3 of them partly smooth splines with no plane.
- **What 19.A settles.** FTC 07's pairs 1 and 2 and FTC 10's sphere pairs are held and met, so the deletes refuse later and faster. FTC 07 went from 85.2 s to 42.5 s, and FTC 10 from 51.0 s to 15.5 s. FTC 07's AP242 edition, past the deadline on main, now refuses in 30 s. The bent-rod twin builds through its stop.
- **What it doesn't settle** (19.B):
  - **FTC 07's torus pairs 3 and 4.** The run is a whole turn: its own pcurves span 2π, so `delete_turn` leaves it whole, and its seam with the torus is a quarter of its end circle. Stopped past the seam, the rest of its rim crosses the plane outside the seam's strip. The cut test `ftc_07s_seam_pair_is_met_once_its_run_stops` is ignored with that cause.
  - **FTC 07's NURBS/cylinder pairs 6 and 7**, which need plane stops.
  - **FTC 10's next refusal** at `a289199e…`, a pair only reached now.
  - **CTC 02 with PMI.** Its ellipse is met, but a later re-trim of the same delete refuses at a cylinder/cylinder pair with no seam. Census II couldn't see it, since it skipped the ellipse pair as apart. So it stays out of `PINNED_DEFEATURED`, and Decision 12 didn't hold.
  - **CTC 02's geometry-only edition**, whose bends' `tangent` is `Uncertain`, so they aren't held.
- **Testing.**
  - **Unit tests** cover kinds (`run_on` keeps a frontier or fixed seam's interval), iso pcurves, the section plane, iso stops and the fallback (`settle`). The section plane's test stops its cylinder 0.05 mm past the seam, because faces that both end exactly on a closed seam leave `placed` only a contact.
  - **The bent-rod twin** (`ryukei_testkit::held_seams`, and `testing::bent_rod` in the crate, pinned together by `ROD_DUMP_HASH`). Without stops its rim's delete refuses `Uncertain`; with them it builds, check-clean, within 0.2% of Pappus. `tests/work.rs` bounds the stopped delete at 9,871,280 units, the same on one thread and on eight.
  - **NIST cuts:** CTC 02's closed frontier ellipse, FTC 07's partly smooth ellipse (a running seam), and FTC 07's torus/cylinder pair stopped (ignored, above).
  - **Goldens.** Section `held_seams` was added. No other ryukei or ryucad section moved.
  - **Measured** on cox-worker-2, one thread, load 1–2, branch `3def2acf` against main `de314a93`.
    - Committed deletes: none slower, same results.
    - Pinned: main 17 defeatured / 9 refused / 2 past the deadline / 5 with no blend in 629.6 s; the branch 17 / 10 / 1 / 5 in 421.0 s. The only slower body is CTC 02 with PMI (2.9 to 15.8 s), which refuses further along.
    - `edit_props` built 78 edits on the branch and on main, with the same refusals.
    - Fuzzing: the `edit` target ran 30 minutes on cox-worker-4 (Docker, 8 GB) with no crash, timeout or OOM: 5,217 runs, at about 2.9 a second, and a corpus of 654.

## Plane stops and the bars (decided in ryukei phase 19.B)

Design 642, plan 19.B (#652, #658).

- **Box-apart parts.** On a pair met in a stopped build (`Seam::stopped`, set by `WorkBody::seams`), the section plane leaves out each part of a face whose certified box lies apart from every one of the other face's boxes (`beside::face_beside_rails_near`). Those boxes are `beside::face_boxes`: the surface's certified box (`Sheet::jet_box_in`) over each part of a 16 × 16 grid of the face's parameter box, leaving out parts certified outside the face, each grown by the pair's tolerance. Such a part can't meet the other face.
  - FTC 07's torus/run pair needed the grid. The stopped run crosses the seam's plane along its whole end circle, while the seam is a quarter of it. The torus face's one box (`face_box`) holds the whole circle; its grid boxes don't.
  - Keep-off and unstopped builds are unchanged.
- **Plane stops.** `held::stop_plane` is the seam's plane (`section_plane`) where both input faces are certified on opposite sides of it outside the strip (twice `margin`), moved the margin towards the other face. `held::plane_cut` divides the working face's rect sheet by a plane sheet over the region box (`boolean::divide_in`) and keeps the one face behind it (`Working::cut`, used by `work_body`). Every edge of the cut sheet is clipped and scaffolding. `plane_stops` applies a face's stop planes in edge order, and only where no iso stop moved the face's rect at all: per face, where plan 19.B's Decision 3 said per seam, the more conservative of the two.
  - At the resolution the strip round a seam is narrow (3 mm on a 5 m tube for a 1e-8 seam), and a seam whose pcurve the division fitted can't be told apart from it there. So plane stops certify on seams with a file's tolerance, not on exact ones (`held.rs`' oblique pair takes 1e-6).
- **Running seams** take plane stops too (question 916, option 0: `RUNNING_PLANE_STOPS`). A stop that cuts off what the result needs leaves a kept piece on its clipped cut, the walk fails, and `settle` keeps the first answer. Iso stops stay fixed-ends only.
- **Uncertain bends are held** (question 917, option 0: `held_tangent` also takes `classify::tangent`'s `Uncertain`). Neither certificate assumes tangency. A transversal edge (`Ok(false)`) still isn't held. Pairs that settle under `SEAM_TRACE_FIRST` settle as before.
- **Census III** (main `469e857d`, one thread, with failing pairs skipped) and a trace of the real flow on the branch (nothing skipped), both on #652 and #658:
  - **FTC 07's runs are quarter cylinders, not whole turns.** Their pcurves straddle the period's seam (sides at u = 5.51 and 0.78). `working::own_span`'s plain min/max reads them as a whole period, so `delete_turn` carries them a whole turn. 19.A's section above calls them whole turns; it was this reading.
  - The plane/plane frontier pair census I saw was an artefact of its skipped pairs (Task 10).
  - FTC 07's NURBS/cylinder pairs fail against cylinders they share no edge with, so they have no ellipse seam (plan 19.B's Task 7, deferred).
- **What stopped FTC 07, FTC 10 and CTC 02 next** (recorded under question 882; see Limits below):
  - **FTC 07:** rung 0 refuses `Held` at the torus/run pair. The stopped build meets both torus seams, but its walk refuses `Ambiguous` at the other run: carried a whole turn and stopped past its quarter-arc seams, the run's strip past them joins the rest of the turn. Two experiments (not committed) got further. `own_span` as a circular hull, with iso values compared modulo the period, left the stopped walk `RegionTooSmall`: the run's tangent outside plane isn't carried at rung 0. Then a stopped build whose walk fails climbing the ladder instead of answering with the first `Uncertain` reached rung 2, which refuses at a cone and a cylinder carried about 0.5 m that cross nearly tangent with no shared edge.
  - **FTC 10:** rung 2 refuses at torus `a289199e` / cylinder `24401201`. The working cylinder, carried about 0.25 m, continues the torus's tube straight on and is tangent to it along a minor circle inside the torus face (equal radii, no shared edge).
  - **CTC 02 with PMI (#295):** rung 3 refuses at two cylinders with axes 2° apart, each carried about 0.9 m, crossing nearly tangent far from both input faces (no shared edge).
- **Bars** (cox-worker-2, AMD Ryzen 7 9700X, one thread, release, 2026-11-15 01:40–01:57 UTC, load 1.9–2.9; branch `80a5081f` against main `66d87d0c`):

  | Bar | Result |
  |---|---|
  | Blend deletes, committed (#652) | FTC 07 refused `Uncertain` in 22.7 s (main 42.5 s), FTC 10 in 15.5 s (main 15.5 s). `KNOWN_REFUSED` stays and `ftc_07s_and_ftc_10s_blends_are_deleted` stays ignored. Unmet: carried near-tangent pairs with no shared edge (question 882) |
  | Blend deletes, pinned (#658) | `18 defeatured, 8 refused, 2 past the deadline, 5 with no blend under 2 mm, in 389.9 s` (main 17 / 10 / 1 / 5 in 421.0 s). CTC 02's geometry-only edition (#20754) builds in 3.2 s (main refused it in 64.3 s) and joins `PINNED_DEFEATURED`; the 17 stay. FTC 07 AP242, STC 10, CTC 02 with PMI and linkrods are as on main. Partly met |
  | No delete slower | Every committed body within 1% of main. Of the pinned, only STC 07 #11020 moved: refused in 71.5 s on main, past the deadline (120 s) on the branch; with no deadline it refuses `Uncertain` in 165 s (below, Limits). It didn't build on main either |
  | Goldens | Every ryukei, ryucad, ryusketch, ryumate and ryustep section unmoved. Met |
  | Property suites | `edit_props`, `blend_props`, `boolean_props`, `heal_props`, `tolerant_boolean_props` and `general_props` pass. `edit_props` gives main's 78 outcomes exactly (40 built). Met |
  | Fuzzing | `edit`, 30 minutes under ASan on cox-worker-4 (Docker, 8 GB, at `80a5081f`, load 13–47 beside another fuzz run): 3,212 runs at about 1.8 a second, corpus 1 → 679 files, no crash, timeout or OOM. Met |

- **Testing.**
  - Unit tests: `beside::rails_tests::a_part_apart_from_the_other_face_has_no_side`; `held`'s `a_stop_plane_lies_the_margin_past_the_seam_towards_the_other_face`, `a_running_seam_has_a_stop_plane_and_a_face_paired_with_itself_none`, `a_plane_cut_keeps_the_working_face_behind_its_stop`, `plane_stops_cut_a_face_whose_seam_lies_on_no_iso_line`, `an_uncertain_bend_is_held_and_a_transversal_edge_is_not` and `stc_07s_uncertain_bend_is_held`; `retrim::tests`' `an_iso_stopped_run_takes_no_plane_stop` (the bent rod's delete pinned by `BENT_ROD_DELETED_HASH`) and `a_body_that_builds_is_the_same_with_stops_allowed` (its first build settles, so it takes no plane stop).
  - NIST cuts: `ftc_07s_seam_pair_is_met_once_its_run_stops` (now run in release builds) and `nist_stc_07_bend_input.body` (census III's plane/NURBS pair `f9366bce`/`c68684aa`).
  - ryustep's `defeature.rs`: `KNOWN_REFUSED` (FTC 07 and FTC 10), `ftc_07s_and_ftc_10s_blends_are_deleted` (ignored with the recorded cause) and `PINNED_DEFEATURED` (18).
- **Limits** (question 882's rule; bars unmet):
  - **Carried near-tangent pairs with no shared edge** (FTC 07 at rung 2, FTC 10, CTC 02 with PMI; #652, #658). Working faces carried far along their own straight directions (0.25 to 0.9 m) meet each other nearly tangent, away from any input edge, so no held seam and no certificate applies. A later stage needs a rule bounding how far a working face is carried, or one certifying such pairs apart near the input faces.
  - **Straddling periodic faces** (FTC 07): settled in phase 20.A (below).
  - **A stopped build's failed walk answers with the first `Uncertain`**: settled in phase 20.A (below).
  - **STC 07 #11020: a rung's cap bounds each parallel pair, not their sum**: settled in phase 20.A (below); STC 07 now refuses inside the deadline.

## Ordered sums and the narrowed build (decided in ryukei phase 20.A)

Design 669, plan 20.A (#652, #658).

- **Census IV** (on #652 and #658; cox-worker-2, one thread, near boxes by design 669's rule as drafted, never committed). On main: FTC 07 rd refuses at rung 0 at torus `297daf90` / cylinder `0b3042ff` (OVERLAP, one shared edge); FTC 10 rb at rung 2 at torus `a289199e` / cylinder `24401201` (**OVERLAP**, no shared edge); CTC 02 with PMI at rung 3 at cylinders `a9b6e499` / `8031cb1f` (**APART**); STC 10 at rung 2 at torus `e550357e` / cylinder `872b2691` (OVERLAP); FTC 07 AP242 at rung 0 at NURBS `783471c2` / cylinder `91346e59` (OVERLAP). On the branch: FTC 07 rd climbs narrowed to rung 2 and refuses at cylinder `18dae4b7` / NURBS `33b57350` (OVERLAP, no shared edge; not the cone/cylinder 19.B expected); FTC 10's and STC 10's narrowed retries refuse at a face paired with itself (a plane, a sphere); FTC 07 AP242's at cylinder `79b561f3` / cone `178d3260` (OVERLAP). Question 931's trigger fires: FTC 10's torus/cylinder near boxes overlap. Every near box there is nearly the rung's box, because it grows by the global `reach` (the diagonal of every deleted face, about 0.18 m on FTC 10). Cuts of FTC 07's pairs were kept for 20.B.
- **A rung's cap bounds its sum.** `Meter::par_map`'s ordered sum (see `kernel-work.md`) gives a rung's table, classification and split at most `RUNG` between them; every rung build of the census stays within `RUNG` plus a charge. STC 07 #11020: past the deadline on main (rung 2's first build 38.0M units, 96.5 s) and refused `Uncertain` in 105.6 s on the branch (16.78M in 41.5 s, then the narrowed retry's 16.78M in 58 s). linkrods #11: past the deadline on both (first build 26.0M in 117 s on main; 16.78M in 64.5 s on the branch, then the narrowed retry of its held NURBS pair, 11.3M in 52 s). One NURBS/torus pair costs about 4 µs a unit there, which the sum doesn't bound.
- **The narrowed build.** `Narrow` and `settle` replace 19's `Stops`: a rung whose first build refuses `Uncertain` at any table pair (`Rung::Uncertain`, held or not) is built again narrowed (`Build::Retry`) under its own `Scope::Rung` cap, unless no narrowing changes a working face (`Rung::Unchanged`). Its answer stands, except that a failed walk or a `Next` climbs (question 936), and every later rung is then built narrowed only (`Build::Only`; `climb`). The narrowings: period-aware turns and 19's iso and plane stops; 20.B adds near boxes. First builds are as before, bit for bit.
- **Period-aware turns.** `working::own_hull` reads a face's span in a periodic direction round the circle: each fin's span moved by whole periods to start within a period of the plain span's start, then the largest gap between them left out. Where that is no shorter than `own_span`'s min/max it is that, bit for bit. `delete_turn(…, circular)` uses it in narrowed builds only (question 929). FTC 07's run, whose pcurves straddle the period's seam (sides at u = 5.5065 and 0.7767), reads as [−0.7767, 0.7767], just under a quarter, not a whole turn.
- **Iso stops modulo the period.** Where a face straddles, `iso_stops` moves the seam's iso coordinate and each fin's by whole periods (none, one down or one up) to lie nearest the hull, then compares within the stop's margin as 19.A does (question 937). Where nothing straddles it is 19.A's to the bit.
- **Bars** (cox-worker-2, AMD Ryzen 7 9700X, release, 2026-11-15; branch `6abb8a5e` against main `22f60a8e`; one thread for the deletes, load 0.8 to 3.4 at their starts):

  | Bar | Result |
  |---|---|
  | Ordered sum | `work`'s tests on 1, 2 and 8 threads; `tests/work.rs`'s figures match main's |
  | STC 07 and linkrods | STC 07 refused in 105.6 s (met); linkrods past the deadline, 122 s (unmet, above) |
  | No delete slower | Committed: 7 defeatured, 2 refused on both, defeatured bodies within 5%. Pinned: main 18 defeatured, 8 refused, 2 past the deadline, 391 s; branch 18, 9, 1, 464 s. No body that defeatures moved; the refusals take about twice as long (FTC 07 rd 22.8 to 42.0 s, FTC 10 rb 15.6 to 31.8 s, STC 10 12.5 to 26.7 s) after their narrowed retries |
  | Goldens | every section unmoved |
  | Property suites | `edit_props` 40 built and 38 refused on both; `blend_props`, `boolean_props`, `general_props`, `heal_props`, `tolerant_boolean_props` pass |
  | Fuzzing | `edit` (ASan, cox-worker-4, Docker, 8 GB, 2 jobs), 30 min: 2,875 runs (about 1.6 a second), corpus 1 to 750 entries, no crash, timeout or OOM |

- **Testing.** `work`'s `tasks_share_what_is_left_of_a_cap_in_order`, `a_capped_map_answers_as_its_tasks_in_order_on_any_thread_count`, `a_rungs_pairs_spend_its_cap_between_them` and (with `work-stats`) `a_capped_map_past_its_room_is_noted`; `working`'s `a_straddling_quarter_reads_as_a_quarter_round_the_circle` and `a_face_that_doesnt_straddle_reads_as_before`; `held`'s `an_iso_stop_reads_a_straddling_face_modulo_the_period`; `retrim::tests`' `a_narrowed_rung_answers_unless_it_narrows_nothing`, `a_narrowed_ladder_climbs_and_stays_narrowed`, `a_retry_that_narrows_nothing_is_never_built` and `ftc_07s_run_is_a_quarter_round_the_circle`. `BENT_ROD_DELETED_HASH` and every golden unmoved.
- **Left for 20.B:** near boxes (tighter than the drafted rule's global `reach`), the twin and the `near_boxes` golden; what stops FTC 07 rd (rung 2, cylinder/NURBS with no shared edge), FTC 10 and STC 10 (a narrowed face paired with itself) and CTC 02 with PMI (rung 3, cylinders apart); `KNOWN_REFUSED`; linkrods' per-unit cost.

## Near boxes and the bars (decided in ryukei phase 20.B)

Design 669, plan 20.B (#652, #658).

- **Near boxes by the faces touched.** A narrowed build carries each working face over its near box only (`tweak::retrim::near`): its own box joined with the boxes of the changed faces it touches (shares a vertex with, or is), grown by those faces' reach alone (`retrim::reach_of`, `reach` over a subset: over every face it is `reach`, bit for bit), doubled at rung 1, inside the rung's box. A face touching no change keeps its own box and ten resolutions. Plane stops still divide within the rung's box. First builds are as before, bit for bit.
- **Not per gap (a departure from the plan's Decision 1, question 946).** The plan grew a near box by the reach of the gaps it touched (changed faces joined where they share a vertex). But `delete_faces_in` grows each edge-connected set of deleted faces in its own re-trim, so a delete's changed faces are always one gap and its reach is the body's: the near box was the rung's box. The coxswain chose the touched faces' reach (2026-11-15). Growing a face also by its kept neighbours' reach was tried for FTC 07 and only moved its clipped walk to the next face of the ring; it isn't in.
- **The twin** (`ryukei_testkit::near_boxes`): two holes drilled from a bar's ends, 2° apart, their axes 0.1 mm less than the radii's sum apart at the middle; both floors filleted and joined by a 3 mm channel, so the fillets and the channel are one set (reach 0.743 m). On main the delete refuses `Uncertain` (the carried walls cross at the middle; walls only touching there trace clean); on the branch each wall touches only its own fillet and the delete builds. 63,743 units, the same on one thread and eight; the `near_boxes` golden.
- **The tube contact** (see `kernel-intersections.md`): tried once a trace fails, and never inside a re-trim rung's first build (`Meter::first_build`, inherited by `par_map`'s tasks). A departure from the plan's Decision 2: tried in first builds it settled 19.A's bent rod (a cylinder continuing a torus) there, whose first build refuses today and whose narrowed retry builds it, and moved `held_seams`. Gated, nothing that builds moves; the bent rod's narrowed retry spends 4 more units on it (9,871,284), its result the same.
- **Overlapping stretches run together.** `boolean::table::together` also relates two carriers lying along each other over part of each (an end of each on the other, apart, their middle on both), so they share vertices and their pieces are one edge. Left unrelated, FTC 10's and STC 10's retries crossed a plane where two faces tangent along a line meet it, and the plane's split couldn't order the two stretches lying on each other (`Uncertain` at the plane paired with itself). Every golden is unmoved.
- **Census V** (cox-worker-2, 2026-11-15, branch `3b4b721e` with hooks never committed, one thread, load 1 to 2). Near boxes part the pairs the plan aimed at: FTC 07 rd's census-IV pair (cylinder `18dae4b7` / NURBS `33b57350`), FTC 10's and STC 10's torus/cylinder pairs at rung 2 (`a289199e`/`24401201`, `e550357e`/`872b2691`), FTC 07 AP242's rung-0 NURBS/cylinder (`783471c2`/`91346e59`) and CTC 02 with PMI's rung-3 cylinders (`a9b6e499`/`8031cb1f`); each has a committed cut that fails with the rung's box. "CTC 02 with PMI #295" is `AP203 with PMI/nist_ctc_02_asme1_ap203.stp`; the AP242 edition's #1341 builds but doesn't check clean, on main as on the branch.
- **What stops each body now** (recorded unmet; design 669's cases a plan can't settle):
  - FTC 10 rb: rungs 0 and 1 (first builds) and rung 2's narrowed retry walk `HealAmbiguous` at sphere `d0eb13c5`, a kept 1 mm ball slit by the curve where a carried 0.27 m NURBS face (`a497893e`) meets it, the curve ending inside the ball; the seeds keep a piece of each, three uses of one edge. A walk and seed rule, not a near box.
  - STC 10 #3044: rung 2's narrowed retry, past the plane, can't group two sphere faces holding a lone pole vertex (`split::group`, `f188a714`, `df1863ee`).
  - FTC 07 rd: rungs 0 and 1 narrowed walk clipped at cylinder `7ae04fcd`'s angular sides (20.A's turn, as in census IV); rung 2 clipped at faces of the grown ring touching no change (NURBS `4290b75c`), which a near box leaves at their own box; rung 3 refuses at torus `14131c92` / plane `9d1d527c`, both touching no change, overlapping.
  - FTC 07 AP242 #13541: the retry refuses at cylinder `79b561f3` / cone `178d3260`, overlapping with no shared edge, as in census IV.
  - CTC 02 with PMI #295: past its cylinders, the retry refuses at plane `74fca8b1` / NURBS `b150cb1a`, both touching no change, overlapping.
- **Bars** (cox-worker-2, AMD Ryzen 7 9700X, release, 2026-11-15; branch `86be98c8` and its successors against main `51555f3c`; one thread for the deletes, load 0.8 to 1.9 at their starts):

  | Bar | Result |
  |---|---|
  | Blend deletes, committed | 7 defeatured; FTC 07 refused `Uncertain` in 63.5 s, FTC 10 `HealAmbiguous` in 45.1 s, both inside 120 s; `KNOWN_REFUSED` and the ignored test kept with the recorded causes (unmet) |
  | Blend deletes, pinned | main and branch 18 defeatured, 9 refused, 1 past the deadline (470 s, 518 s); FTC 07 AP242, STC 10 and CTC 02 with PMI refuse at their next pairs (unmet, above); STC 07 refused in 106.6 s; linkrods past the deadline, 122 s (unmet, 20.A) |
  | No delete slower | no body that defeatures on main refused or slower: the short ones that read 1.25 to 1.42 times in the pinned run timed equal alternately, three runs each; the refusals take longer (FTC 07 rd 42.6 to 61.9 s, FTC 10 rb 32.4 to 45.0 s, FTC 07 AP242 36.4 to 50.3 s) |
  | Ordered sum | `work`'s tests on 1, 2 and 8 threads; `tests/work.rs` matches main but the bent rod's stopped delete, 4 units more (the tube contact in its narrowed retry, the result the same); the twin 63,743 units |
  | Goldens | every section of ryukei, ryucad, ryusketch, ryumate and ryustep unmoved; `near_boxes` new |
  | Property suites | `edit_props` 40 built and 38 refused, seed for seed as main; `blend_props`, `boolean_props`, `heal_props`, `tolerant_boolean_props`, `general_props`, `intersect_props`, `general_booleans`, `booleans`, `blends`, `retrim` pass |
  | Fuzzing | `edit` (cox-worker-4, Docker, 8 GB, 2 jobs), 30 min: 3,105 runs, corpus 790 entries, no crash, timeout or OOM |

- **Testing.** `near`'s `reach_of_every_face_is_the_bodys_reach`, `a_face_at_one_end_of_a_long_set_is_carried_past_that_end_only`, `a_face_beside_a_deleted_corner_is_carried_past_it_not_across_the_body`, `a_face_touching_no_gap_keeps_its_own_box` and `rung_one_doubles_a_near_box_inside_its_doubled_box`; `working`'s `a_cylinder_over_its_near_box_is_no_longer_than_the_box`; `retrim::tests`' `ftc_07s_carried_pair_is_apart_over_near_boxes`, `ftc_10s_tube_pair_is_apart_over_near_boxes`, `stc_10s_tube_pair_is_apart_over_near_boxes` and `ctc_02s_carried_cylinders_are_apart_over_near_boxes` (cuts `nist_*_near_*.body`); `ss_exact`'s `a_cylinder_continuing_a_torus_tube_has_a_closed_form` and `a_tube_contact_is_found_once_the_trace_fails`; `table`'s `stretches_overlapping_end_over_end_run_together`; `tests/retrim.rs`' `the_twin_is_drilled_and_filleted` and `the_twins_carried_pair_is_never_met`; `tests/work.rs`' `the_near_boxes_twin_is_bounded`; the `near_boxes` golden.
- **Limits** (bars unmet, #652 and #658 to a later stage): the five causes above; faces of a grown ring touching no change get no room in a near box; linkrods' per-unit cost (20.A).

## Pinned faces (decided in ryukei phase 21.A)

Design 683, plan 21.A (#652, #658).

- **Pinned faces.** In a narrowed build, a region face left as it is (`still`) that touches no change (`near::touched` empty) and stands for no other is pinned (`near::pinned`). It is built as its input face: the working body is built over the region less its pins (`Region::without`), so `work_body` copies each with the outside faces, keeping its input edges with them and with other pins, and `WorkBody::pinning` marks the copies. `WorkBody::pairs` meets each pin with every working face whose box meets its box, never with another pin or an outside face (question 982). `outside_seeds` leaves pins out; `face_seeds` takes each by rule 3, and a working face's edge with a pin doesn't count as frontier for its seeding. A pin counts as narrowing, so a retry that pins is built. First builds pin nothing (`near::pins`), though a `Retry` or `Only` build that succeeds today may now pin; that bodies keep their bits is shown by the evidence, not by the rule: every golden section unmoved (`near_boxes` and `held_seams` included) and the 18 pinned editions defeatured on both bit for bit the same. The tests force pins through `attempt_with`.
- **Pins never pinch.** A pin round a vertex where the region less the pins would pinch stays working, until none does (`region::pinches`, which `region::closed` now goes through, unchanged): the working body is a sheet, whose boundary can't touch itself at a vertex.
- **A wrong pin refuses.** A pin that must grow leaves a working face's piece with no partner, and the walk fails; the rung climbs. Never a wrong body (`a_pin_that_must_grow_fails_its_walk`).
- **Census VI** (cox-worker-2, 2026-11-16, main `843b1654` with hooks never committed, one thread, load 0.35):

  | Body | Rung | Faces | still / touched | Shared edges | Verdict |
  |---|---|---|---|---|---|
  | FTC 07 rd | 2 (Only) clip | NURBS `4290b75c` | still, none | – | pinnable |
  | FTC 07 rd | 3 (Only) `Uncertain` | torus `14131c92` / plane `9d1d527c` | both still, none | **none** (not the tangent shared edge design 683 expected) | pinnable |
  | CTC 02 with PMI #295 | 3 (Retry) `Uncertain` | plane `74fca8b1` (working) / NURBS `b150cb1a` (**outside** the 126-face region) | still, none / – | `d7f2245b`, tangent, held | pinnable: the plane alone, since a pin is never met with an outside face |

  Earlier rungs (FTC 07's `7ae04fcd` clips, CTC 02's `06252748` walks) touch the change and are not pinnable. The pairs' cuts are `tests/data/nist_{ftc_07,ctc_02}_pinned_{input,work}.body`.
- **The twin** (`ryukei_testkit::pinned_faces`): a block 0.2 × 0.1 × 0.05 with its +x top edge rounded 0.01 and a blind slot 0.02 × 0.02 along x, ending 0.02 short of the round; the slot's far end deleted (`Heal::Grow`) runs it out through the round and the +x side. Rungs 0 to 2 fail their walks, and rung 3's first build is `Uncertain` at the round (a cylinder, sharing held tangent edges). On main the narrowed retry refuses as well. On the branch it pins seven faces and builds, checking clean at the run-out volume; 112,546 units on one thread and eight; the `pinned_faces` golden.
- **What stops each body now** (recorded unmet, design 683's cases a plan can't settle; both moved to ryukei 22, "Working faces against pins and near-box limits"):
  - FTC 07 rd: rung 2's narrowed build pins 40-odd faces (`4290b75c` and `9d1d527c` among them), so the ring clip and rung 3's pair are gone. It now refuses `Uncertain` at rung 2, in 31 s (main 62 s), where a carried NURBS face touching a change (`33b57350`, change `374dbdc2`) meets a pinned thin plane (`f19ffa9e`, 0.15 mm tall) with no edge between them: a working face growing into a pin (ryukei 22). Letting a narrowed `Uncertain` at a pin's pair climb (tried, never committed) meets the same pair at rung 3.
  - CTC 02 with PMI #295: rung 3's narrowed retry pins 100-odd faces, `74fca8b1` among them, so its pair is never met. The walk then clips working plane `1294043e`, which touches the change, at its near box: `GapNotHealed` in 11 s (main `Uncertain` in 27 s). That is a near-box limit, not a pin's (ryukei 22).
- **Bars** (cox-worker-2, AMD Ryzen 7 9700X, release, 2026-11-16; branch `613cdbea` and its successor against main `843b1654`; one thread for the deletes, load 0.6 to 5 at their starts):

  | Bar | Result |
  |---|---|
  | Blend deletes, committed | 7 defeatured on both; FTC 07 rd refused `Uncertain` in 31.2 s (main 62.3 s) and FTC 10 `HealAmbiguous` in 26.4 s (main 45.7 s), both inside 120 s; FTC 07 stays in `KNOWN_REFUSED` with its next cause (unmet) |
  | Blend deletes, pinned | branch 18 defeatured, 9 refused, 1 past the deadline in 383 s; main 18, 8, 2 in 528 s. CTC 02 with PMI not in `PINNED_DEFEATURED` (unmet, above). STC 07 #11020 now refuses in 63.7 s (main past the deadline); linkrods past it on both (123 s, 122 s) |
  | No delete slower | the 18 bodies defeatured on both are bit for bit the same (FNV of `dump_unnamed`); none slower by more than 3% (the largest, CTC 05 AP203: 2.71 s against 2.64 s), most faster from a quieter start; every refusal as fast or faster |
  | Ordered sum | `work::` unit tests on 1, 2 and 8 threads pass; every figure of `tests/work.rs` is main's to the unit; the twin 112,546 units |
  | Goldens | every section of ryukei, ryucad, ryusketch, ryumate and ryustep unmoved; `pinned_faces` new |
  | Property suites | `edit_props` 40 built and 38 refused, seed for seed as main; `blend_props`, `boolean_props`, `general_props`, `heal_props`, `tolerant_boolean_props`, `intersect_props`, `retrim`, `blends` and `booleans` pass |
  | Fuzzing | `edit`, `boolean` and `tweak` through the repo's `fuzz.yml` (CI run 43902003233, 10 minutes each on GitHub's runners, as the workflow sets them; cox-worker-2 has no Docker for the plan's 30 minutes): no crash, timeout or OOM |

- **Testing.** `region`'s `a_region_without_its_pins_has_its_frontier_round_them`; `near`'s `ring_faces_touching_no_change_are_pinned` and `first_builds_pin_nothing`; `body`'s `pinned_faces_are_copied_whole_and_met_only_by_working_faces`; `retrim::tests`' `a_raised_blocks_bottom_is_pinned_and_it_builds_the_taller_box`, `a_pin_that_must_grow_fails_its_walk`, `ftc_07s_untouched_pair_is_pinned` and `ctc_02s_untouched_pair_is_pinned` (cuts `nist_*_pinned_*.body`; FTC 07's pair shares no input edge, CTC 02's keeps its one); `tests/retrim.rs`' `the_pinned_twin_is_rounded_and_slotted` and `the_pinned_twins_slot_runs_out`; `tests/work.rs`' `the_pinned_faces_twin_is_bounded`; the `pinned_faces` golden.
- **Limits** (bars unmet, #652 and #658 to ryukei 22, "Working faces against pins and near-box limits"): a working face touching a change that grows into a pin it shares no edge with (FTC 07 rd: working NURBS `33b57350` growing into pin `f19ffa9e`); a working face touching the change clipped at its near box in a pinned retry (CTC 02 with PMI: `1294043e` clipped at its near box in the pinned retry). Left for 21.B to 21.D: FTC 07 AP242's cylinder/cone, FTC 10's slit, STC 10's poles.

## Certified misses (decided in ryukei phase 21.B)

Design 683, plan 21.B (#658).

- **The certified miss.** Sometimes every trace of two faces fails `Uncertain` in `intersect::face::face_face_over`: the first trace, then `faces_apart`, `along_rims`, the carried surfaces and the region grown by a hair. If the faces share no edge and no vertex, `keeps_off` then tries `beside::face_keeps_off` for each face against the other's surface, under the check's ladder (`1 << 9`, `1 << 12`, `CELLS`). A face keeps off when it takes one sign over every part not certified outside it, or when every part is certified apart from a surface with no implicit form. Then the faces don't meet, and the pair is apart. Otherwise the pair refuses `Uncertain` as before. `face_keeps_off` is `face_beside` with no rails, no vertices and a strip of 0, and it stops once both signs turn up. Parts beyond a plane stop or a near box lie outside the face's loops, so `outside` leaves them out. No tolerance rule is involved: the certificate is an exact sign over certified enclosures.
- **Where, and a departure from design 683.** Design 683 put the certificate in `ss::meet`, which sees only surfaces. The certificate needs the faces, so it sits at `face_face_over`'s last refusal, after the tube contact has failed inside `ss::meet`. A shared vertex also rules it out (`sharing`), which narrows design 683's "no shared edge": the vertex lies on both surfaces.
- **The gate.** `may_miss` keeps the certificate out of every re-trim rung's first build (`Meter::in_first_build`, the tube contact's gate), so every first build keeps its answer. Outside re-trims, it is tried wherever a trace fails at such a pair, booleans and the check included (question 1021).
- **Census VI** (cox-worker-2, 2026-11-16, main `b17e2c98`, one thread, load 0.2). FTC 07 AP242 #13541 stops where 20.B left it: rung 0's narrowed retry refuses `Uncertain` at working cylinder `79b561f3` (r 1.524 mm, axis +z) and working cone `178d3260` (r 12.7 mm, 1°, axis −y), which share no edge or vertex. It refuses in 36.1 s. The axes are perpendicular, 11.2 mm apart, so the pin grazes the bore's wall. On 1024² samples the least gaps are 3.1e-9 m (cylinder to cone) and 3.4e-7 m, against tolerances of 1e-8, and each face takes both signs in the other's implicit form. `face_keeps_off` certifies that each face crosses the other's surface (`Ok([true, true])`) at every limit, in 12 and 51 units, so no certified miss holds. The cut is `tests/data/nist_ftc_07_ap242_miss_work.body`.
- **What stops each body now:** FTC 07 AP242 #13541 stops at the same pair in 36.2 s (unmet, below). FTC 07 rd is unchanged at 21.A's rung-2 pair (31.3 s, as on main). The certificate is tried there and on the bent rod's torus/cylinder pair (`tests/work.rs`'s stopped delete: +6 units, not certified, the same body).
- **Bars** (cox-worker-2, AMD Ryzen 7 9700X, release, 2026-11-16; branch `99cce278` against main `b17e2c98`; one thread for the deletes; load 1.2 to 2.1 at their starts):

  | Bar | Result |
  |---|---|
  | Blend deletes, committed | 7 defeatured and 2 refused (FTC 07 rd 31.3 s, FTC 10 rb 26.5 s) on both, inside 120 s; `KNOWN_REFUSED` unchanged |
  | Blend deletes, pinned | 18 defeatured, 9 refused and 1 past the deadline on both (361.8 s branch, 361.3 s main). FTC 07 AP242 isn't in `PINNED_DEFEATURED` (unmet, below) |
  | No delete slower | every outcome is the same, and the 7 and 18 bodies defeatured are bit for bit main's (FNV of `dump_unnamed`). The committed bodies' times sum to 67.8 s against 67.9 s, the pinned to 353.6 s against 353.2 s. The one body reading over 10% slower (FTC 06 AP242 #2155, 0.43 s against 0.38 s) deletes in 0.200 s on both, three times each, alternately |
  | Ordered sum | `work::` passes on 1, 2 and 8 threads. Every `tests/work.rs` figure is main's but `delete (stopped)`: 9,871,290 units against 9,871,284 (the torus/cylinder pair above) |
  | Goldens | every section of ryukei, ryucad, ryusketch, ryumate and ryustep unmoved; no new section |
  | Property suites | `edit_props` 40 built and 38 refused, seed for seed as main; `blend_props`, `boolean_props`, `general_props`, `heal_props`, `tolerant_boolean_props`, `intersect_props`, `retrim`, `blends`, `booleans` and ryustep's `checks` pass |
  | Fuzzing | `edit`, `boolean`, `tweak`, `intersect` and `general` through the repo's `fuzz.yml` (CI run 43939007606, 10 minutes each on GitHub's runners): no crash, timeout or OOM. `boolean`'s first attempt lost its runner during Build, before fuzzing, and its rerun is green |

- **Testing.** `face`'s `a_cone_kept_off_a_cylinder_keeps_off_it`, `a_cone_crossing_a_cylinder_doesnt_keep_off_it`, `a_cone_kept_off_a_cylinder_is_a_certified_miss`, `a_miss_is_tried_only_for_faces_sharing_nothing_outside_first_builds`, `ftc_07_ap242s_cylinder_and_cone_still_refuse` and `ftc_07_ap242s_pair_is_the_same_both_ways_and_inside_a_rungs_cap` (cut `nist_ftc_07_ap242_miss_work.body`, 4,311 units in a rung).
- **Limits** (unmet, moved to **ryukei 22**): FTC 07 AP242 #13541's cylinder `79b561f3` and cone `178d3260` cross nearly tangent inside both near boxes. Each is certified to cross the other's surface, so no keep-off certificate holds, and the pair needs an exact cylinder/cone intersection (#658). Left for 21.C and 21.D: FTC 10's slit and STC 10's poles.

## Slits and seeds (decided in ryukei phase 21.C)

Design 683, plan 21.C (#652).

- **The seed retry.** After every seed set of a re-trim's walk fails (`Open`, `Ambiguous` or `Clipped`), the walk runs once more on the first set from which a seed yields. A seed yields when rule 3's shortcut alone chose it (a deleting face's one unclipped piece, `FaceSeeds::shortcut`), it uses an edge its set over-uses on its own (more than twice in all, or the same way twice: `seeds::conflicts`), and its inner point doesn't lie inside its old face (`seeds::yielded`, `walk_again`; question 983). The retry's answer stands only if the walk closes or the meter halts it; otherwise the first try's failure is reported, as before. One more walk at most per build, charged to the meter. It runs in every build (question 1027): nothing moved, so it needed no gate.
- **Why it holds.** A seed only says where the walk starts, and the walk still demands one closure. A yielded seed's piece is kept only if that closure reaches it.
- **Census VI** (cox-worker-2, 2026-11-16, main `82beef3e` with Tasks 1–3 and census hooks that were never committed, one thread, load 3.2). FTC 10 rb's walk fails the same way in rungs 0 and 1 (first builds, 999 pieces), rung 2's narrowed retry (676) and rung 3 (752). The over-used edge is the **held seam** between the kept 1 mm ball `d0eb13c5` and carried NURBS `a497893e` (they share an input edge); the second ball `b627be14` is the same. Each ball's one piece is its whole working sphere, bounded only by that seam run both ways: a slit. The NURBS's quad between the balls (bounded by the two seams and its curves with grown faces `58b94c89` and `1eeb9647`) uses the seam a third time. So the slit ends where those grown faces meet the NURBS; their pairs with the ball are intersected but leave no curve on it. The ball's seed came by the shortcut but **holds its old face**, and the quad's came by rule 3 proper: **nothing yields**. The cut is `tests/data/nist_ftc_10_slit.arr` (rung 2's narrowed retry, the walk's arrangement as text).
- **What stops each body now:** FTC 10 rb is unchanged, `HealAmbiguous` at `d0eb13c5` in 26.6 s (unmet, below). FTC 07 rd is unchanged at 21.A's rung-2 pair (31.1 s; ryukei 22).
- **Bars** (cox-worker-2, AMD Ryzen 7 9700X, release, 2026-11-16 and 17; branch `52bdfc28` against main `82beef3e`; one thread for the deletes; load 1.1 to 3.3 at their starts):

  | Bar | Result |
  |---|---|
  | Blend deletes, committed | 7 defeatured and 2 refused on both, inside 120 s (FTC 07 rd 31.1 s against 32.2 s, FTC 10 rb 26.6 s against 26.5 s); `KNOWN_REFUSED` unchanged |
  | Blend deletes, pinned | 18 defeatured, 9 refused and 1 past the deadline on both, with the same outcome and face counts body for body, three times each, alternately; `PINNED_DEFEATURED` unchanged |
  | No delete slower | each body's best of three on the branch is 0.96 to 1.01 times main's. A first branch run under another project's load (15 to 20) read four bodies 10 to 32% slower; the retimes at load under 4 put them at 0.99 to 1.01 |
  | Unmoved | a scratch hook (never committed) showed the retry never changes an answer in the goldens, `tests/work.rs`, `retrim`, `blends`, `booleans`, `delete_faces`, `edit_props`, the `tweak` unit tests or `defeature`. Where nothing yields it runs no walk and charges nothing |
  | Goldens | every section of ryukei, ryucad, ryusketch, ryumate and ryustep unmoved |
  | Work figures | `tests/work.rs` main's (all 25 pass); it and `work::` pass on 1, 2 and 8 threads |
  | Property suites | `edit_props` 40 built and 38 refused, as main; `blend_props` (45 built, 3 overflowed), `boolean_props`, `general_props`, `heal_props`, `tolerant_boolean_props`, `intersect_props` and ryustep's `checks` pass |
  | Fuzzing | `edit`, `tweak` and `boolean` through the repo's `fuzz.yml` (CI run 44000017356, 10 minutes each on GitHub's runners): no crash, timeout or OOM. `tweak`'s first attempt lost its runner during Build, before fuzzing, and its rerun passed |

- **The certified miss's arm** (#935's review). No pair in the committed or pinned deletes, or in `retrim`, `blends`, `booleans`, `delete_faces`, `edit_props` and ryukei's unit tests, reaches `face_face_over`'s certified-miss arm. The end-to-end test waits for a real pair (ryukei 22's cylinder/cone work is the likely source); the unit test's doc comment says so.
- **FTC 10's cancel test** (#939). `a_cancel_stops_deleting_ftc_10s_blends` ran on rayon's global pool, and in Windows' release suites its cancelled delete waited 5.08 s for chunks queued behind another test's whole check (4.8 M units). It now runs on a pool of its own. Cancelled at every second from 1 to 25 s, on 1 and on 4 threads, the delete answers within 0.16 s.
- **Testing.** `seeds`' `a_slit_with_a_third_use_is_in_conflict_and_alone_isnt`, `two_seeds_using_an_edge_the_same_way_are_in_conflict`, `a_slits_shortcut_seed_yields_and_the_walk_closes_without_it`, `a_set_with_no_conflict_is_never_walked_again`, `seeds_holding_their_old_faces_never_yield`, `a_walk_again_that_fails_answers_nothing`, `the_first_try_that_yields_is_the_one_walked_again`, `a_deleting_faces_one_unclipped_piece_is_a_shortcut_seed`, and `ftc_10s_slit_fails_every_seed_set` and `ftc_10s_slit_has_no_seed_to_yield` (on the cut `nist_ftc_10_slit.arr`); `retrim::tests`' `a_failed_walk_with_nothing_to_yield_fails_as_before`.
- **Limits** (unmet, moved to **ryukei 22**, "a kept ball bounded only by a held seam"): FTC 10 rb. A kept ball whose own edges went with the deleted rounds, and whose grown neighbours meet it only at points, is its whole working sphere slit by its held seam; the carried face across the seam uses it a third time, and neither seed is the shortcut's to yield. Left for 21.D: STC 10's poles.

## Poles and slits in the split, and the bars (decided in ryukei phase 21.D)

Design 683, plan 21.D (#658).

- **Pole rows.** `split::Node::Pole` names the collapsed row of the domain it is (`row`: a sphere's poles are the two ends of `v`, a cone's apex is its one row, and a spline's or swept surface's collapsed row is `[k, e]`). Two vertices at one row are at one pole, as `node` decides a pole (within its reach of the row's point). No new tolerance.
- **Lone poles placed by their cycles.** `pole_piece` runs where the point `group` places a lone vertex at a pole by lies in no piece (`place` gives `None`). It puts the vertex in the piece of the one cycle passing that pole (a cycle with a dart arriving at a vertex on its row, where `carry` runs along the pole's line). Where no cycle passes, it uses the piece holding a point just inside the face's side, on the free parameter's line through the middle of the span the face's own cycles cover (`middle`). Where two or more pass, or that point can't be placed, the answer is `None` as before. It also takes a lone pole the region outside every outer boundary would take while exactly one cycle of the face passes it (question 1042): that cycle's piece has the pole on its boundary. Today's placement moved into `just_inside` unchanged, and no golden or work figure moved.
- **Slits grouped as slits.** A cycle holding both darts of every arc it uses (`is_slit`: an arc inside the face walked both ways, or a tree of them) bounds nothing on the surface. Two things made `group` refuse such a face. A slit that turns back at a pole lifts round the pole's whole line, as a winding cycle (STC 10's balls). On a plane, a slit's area rounds to a few times 1e-27 and positive, so it read as an outer boundary with no area (`tiny outer`). Where `group` refuses in both orders, `split` now groups again, near order first, with every slit placed as a hole (no winding, no area). The decision is read from the cycle's darts and runs only where `split` refused, so every face split before splits the same. This departs from design 683, which planned only the pole rule: census VI found that rule had nothing to place in STC 10 (question 1043: the pole rule lands on its unit tests).
- **Census VI** (cox-worker-2, 2026-11-16, branch `b652000e` (main `d0a46b6b` with Tasks 1–2) and census hooks that were never committed, one thread, load 2.1). STC 10 #3044 refuses at rung 2's narrowed retry, at sphere `f188a714` paired with itself, and `df1863ee` refuses too (balls of 1 mm, 13.9 mm apart). Each face has its own loop, a circle winding round `u`. Each also has a slit: face 235's arc, ending at a tolerant vertex (82 µm) 143 µm from the pole, inside `node`'s reach. And each has a lone vertex that is a touch on the ball's equator (`Node::Point`), not a pole. `group` refused at `band_of` placing that vertex (277) and at `bands` (283): case B3, not a pole case. The cut is `tests/data/nist_stc_10_pole_work.body`, `nist_stc_10_pole_input.body` and `nist_stc_10_pole_pairs.txt` (the spheres, the held seams as input edges with their working faces, and every pair). The refusal needs both the seams and every pair (`build_seamed`).
- **What stops each body now:** STC 10 #3044's balls split, and it now stops at its re-trim's walk: `Clipped` at working plane `a7b86e65` (z = 75 mm) in rung 2's narrowed retry and at rung 3, ending `GapNotHealed` in 20.0 s (16.2 s on main, where it stopped earlier). Unmet, and moved to ryukei 22. FTC 07 rd, FTC 10 rb, FTC 07 AP242 #13541 and CTC 02 with PMI #295 are where 21.A to 21.C left them (ryukei 22).
- **The bar's poses decided exactly.** In ryucad's `the_pcbas_undecided_kinds_are_decided_on_meshes`, five of the twelve poses of the 50 µm bar sunk into a box were `Uncertain` in the exact boolean, from a box face's slit refused as `tiny outer`. The slit rule decides all five `Clear`, as the bar's untilted poses always were exactly; main's mesh answer called them `Touching`. The test now asserts that no pose of any kind is left `Uncertain`.
- **Phase 21's bars** (cox-worker-2, AMD Ryzen 7 9700X, release, 2026-11-17; branch `109f896f` (code as `41eb14aa`) against main `d0a46b6b` and the pre-phase `79990a5c`, run one after another; one thread for the deletes; load 1.2 to 3.9 at their starts):

  | Bar | Result |
  |---|---|
  | Blend deletes, committed | 7 defeatured and 2 refused on all three, inside 120 s: FTC 07 rd 63.4 s pre-phase, 31.2 s main, 31.1 s branch; FTC 10 rb 45.7, 26.4 and 26.4 s, at their recorded causes (ryukei 22). `KNOWN_REFUSED` unchanged; `ftc_07s_and_ftc_10s_blends_are_deleted` still ignored with ryukei 22's causes (unmet) |
  | Blend deletes, pinned | 18 defeatured, 9 refused and 1 past the deadline on all three; the 18 results' `dump_unnamed` hashes are identical on all three. Refusals, pre-phase → branch: STC 07 108.0 → 54.5 s, FTC 10 AP242 40.4 → 26.3 s, CTC 02 with PMI 26.8 → 10.6 s, STC 10 25.4 → 20.0 s (16.2 on main); FTC 07 AP242 #13541 37.4 → 35.6 s; FTC 09 AP242 #6016 2.5 → 3.4 s (`Uncertain` pre-phase, `GapNotHealed` since 21.A, as on main); linkrods 122 s past the deadline on all three. STC 10 #3044 and CTC 02 with PMI #295 recorded unmet (ryukei 22) |
  | No delete slower | the defeatured bodies sum 25.7 s pre-phase, 24.5 s main and 24.3 s branch (pinned), and 11.0, 11.5 and 11.1 s (committed). Every defeatured body is within 10% of main and of the pre-phase but CTC 01 rd (0.23 s against 0.17 s pre-phase); retimed three times alternately it reads 0.16 to 0.18 s on all three |
  | Goldens | every section of ryukei, ryucad, ryusketch, ryumate and ryustep unmoved; `pinned_faces` (21.A) present |
  | Work figures | `tests/work.rs` main's (all 25 pass); it and `work::` pass on 1, 2 and 8 threads |
  | Property suites | `edit_props` 40 built and 38 refused, as main, operation by operation; `blend_props`, `general_props`, `heal_props`, `tolerant_boolean_props`, `intersect_props`, `retrim`, `blends`, `booleans`, `delete_faces` and ryustep's `checks` pass. `boolean_props`' `set_identities_hold` found a random torus case with `RefinementStalled`, the same on main (#838; seed not committed) |
  | Fuzzing | `edit`, `boolean` and `tweak` through the repo's `fuzz.yml`, three runs one after another (CI runs 44026416255, 44031103108 and 44038526709, 10 minutes each target per run, 30 minutes each on GitHub's runners): no crash, timeout or OOM. Run 1's `boolean` and run 2's `edit` lost their runners during Build, before fuzzing, and were rerun green |

- **What phase 21 settled, and what moved to ryukei 22.** Each of 21.A's pins, 21.B's certified miss, 21.C's seed retry and 21.D's poles and slits landed with every bar held. No body that refused before the phase defeatures after it. The phase's refusals now come up to about twice as fast (STC 07, FTC 07 rd, FTC 10 rb, CTC 02 with PMI), each at a named cause. STC 10's balls split, and the bar's poses are decided exactly. Unmet and moved to ryukei 22:
  - FTC 07 rd: a working face growing into a pin it shares no edge with.
  - CTC 02 with PMI #295: a working plane clipped at its near box in a pinned retry.
  - FTC 07 AP242 #13541: a cylinder and cone needing an exact intersection.
  - FTC 10 rb: a kept ball bounded only by a held seam.
  - STC 10 #3044: a working plane clipped in the narrowed retry.
- **Testing.** `split`'s `poles_know_their_rows`, `cycles_passing_a_pole_arrive_at_it`, `the_middle_of_spans_is_their_hulls` and `stc_10s_balls_split_with_slits_to_their_poles` (the cut, release only). The split's other tests are unchanged. ryucad's `the_pcbas_undecided_kinds_are_decided_on_meshes` now expects no pose left `Uncertain`. No unit test drives `pole_piece` itself: no committed or pinned body, and no primitive arrangement this plan found, has a lone vertex at a pole that `place` can't place.
- **Limits** (unmet, moved to ryukei 22): STC 10 #3044, its walk `Clipped` at working plane `a7b86e65` in the narrowed retry and at rung 3, and the four above. #941's review note (no test drives `attempt_with` through a seed retry that closes) is left to ryukei 22: 21.D doesn't touch that path.

## Room for clipped faces (decided in ryukei phase 22.A)

Design 724, plan 22.A (#658).

- **Adjusted builds.** After a narrowed build (`Retry` or `Only`) whose walk fails `Clipped`, the rung is built again with room (`near::room`). Room goes to the working, non-fixed faces among the clipped piece's face and the faces whose clipped sides that piece reached, and to every working face sharing a vertex with one of them in the input. Each near box is doubled once more about its middle, inside the rung's box (`near::adjusted`, `Adjust::Room(k)`). Each adjusted build runs under its own `Scope::Rung` cap and may ask again, at most `ADJUSTS` (3) a rung (`adjusting`). The first that builds and checks clean answers. A cancel or halt answers at once. Otherwise the rung's first narrowed answer stands, so refusals keep their names and a failed walk climbs as before. An ask where no named near box would grow asks nothing. First builds are never adjusted, and an empty `Adjusts` is today's narrowed build, bit for bit. Pinned and outside faces never get room. `ADJUSTS` is a work bound, not a tolerance.
- **Departure 1: the clipped side's owner gets room.** Plan 728's Decision 3 gave room to the face the walk names. In NIST STC 10 #3044 that face (plane `a7b86e65`, z = 75 mm) wasn't the one clipped. Its piece reached the clipped side of coplanar plane `ccab7076`, which shares no vertex with it (census VII). The ask now also covers the faces whose clipped sides the piece reached (`ask_room`'s `owners`). Agreed with the coxswain.
- **Departure 2: an adjusted build that drops a face left as it is doesn't answer.** Room only adds sheet, but uneven room can admit a wrong closure. On a slot open through the block's side (the twin), the first adjusted build gave the top and walls room and not the floor. The floor's piece holding its old interior reached its own clipped side and got no seed, and the walk closed round it. The walls ran down to the bottom, and the delete answered two shells, volume 0.000798 for 0.000918, **checking clean**. So an adjusted build whose journal deletes a working face that is `still` (left as it is) is treated as clipped at those faces: it asks room for them and doesn't answer. The next build gives the floor room and runs the slot out. First and unadjusted builds are untouched. `room_never_drops_the_slots_floor` pins the case, asserting the shell count and the volume. Agreed with the coxswain.
- **Why it holds.** Room only adds sheet. The walk still demands one closure with no clipped side, the pairs the larger sheets make must settle, the result's check runs as on every re-trim, and an adjusted build must keep every face left as it is.
- **Census VII** (cox-worker-2, 2026-11-17, main `db5bd32d`; #658):
  - CTC 02 with PMI #295 ends `GapNotHealed` in 10.6 s. Its rung-3 retry (121 pins) is clipped at working plane `1294043e`'s own side. Its near box is x [-0.1723, -0.1474], z [-0.0329, -0.0123] (m), and the clip points lie outside it on x and z. Its working neighbours `96ab74ee` and `ad25abb3` touch the deleted cylinder `62964132`, and eight pinned neighbours bound it. Verdict: ROOM.
  - STC 10 #3044 ends `GapNotHealed` in 20.1 s. It is clipped at rungs 2 (Retry) and 3 (Only), at `ccab7076`'s side (near box from x = 0.0995, clip at x = 0.0937). Verdict: ROOM for `ccab7076`.
  - The cuts are `nist_ctc_02_room.*` and `nist_stc_10_room.*`.
- **The twin** (`ryukei_testkit::near_room`): `pinned_faces`' rounded block with its slot open through the -x side (`START` -0.01), ending `SHORT` = 0.05 before the round, with the end deleted.
  - Main refuses `GapNotHealed`.
  - Here, rung 3's `Only` build is clipped at the top `745cc0f2`, which touches the end. Room for the top and walls drops the floor (the guard), and room for the floor runs the slot out: 12 faces, the run-out volume, one shell.
  - It spends 138,161 units on one thread and eight. It has its own `near_room` golden.
  - Plan 728's shape, the slot starting inside the block, never clips. For every `SHORT` from 0.04 to 0.08, and with the slot deeper or starting later, the walls run past its start plane and the narrowed walk is `HealAmbiguous` there first.
  - `pinned_faces` now builds through `slotted_to` and `far_end_at`, its bits unchanged.
- **What stops each body now** (#658, moved to ryukei 23):
  - **CTC 02 with PMI #295**: `GapNotHealed` in 11.9 s. Room(1) still clips at `1294043e`. At Room(2) the walk is `HealAmbiguous` at pinned cylinder `e153cd0e`, a neighbour that should cut it: a wrong pin.
  - **STC 10 #3044**: `GapNotHealed` in 27.6 s. Room(1) for seven faces (with `ccab7076`) at rungs 2 and 3 makes the walk `HealAmbiguous` at `e098ee50`, a 2.5 mm cylinder outside the region, where rungs 0 and 1 are ambiguous too.
- **Bars** (cox-worker-2, AMD Ryzen 7 9700X, release, 2026-11-17; branch `e268af62` against main `fc187e5c`; one thread for the deletes, load 0.2 to 1 at their starts):

  | Bar | Result |
  |---|---|
  | Blend deletes, committed | 7 defeatured, as on main, bit for bit (`dump_unnamed` hashes); FTC 07 rd refused `Uncertain` at pin `f19ffa9e` (22.B) in 55.6 s (main 31.1 s); FTC 10 rb `HealAmbiguous` (22.C) in 26.6 s (main 26.4 s). Met |
  | Blend deletes, pinned | the 18 stay, bit for bit; CTC 02 with PMI and STC 10 recorded unmet (above); 9 refused and linkrods past the deadline, as on main. Met for the 18; the two bodies unmet |
  | No delete slower | no body that builds on main is refused or slower by more than 10%; every refusal inside 120 s. Met. Refusals now spend their adjusted builds first: FTC 07 rd 31.1 to 55.4 s, FTC 09 e1 #6016 3.4 to 9.9 s, FTC 10 e2 #17967 26.5 to 37.2 s, STC 10 20.0 to 27.6 s, CTC 02 with PMI 10.7 to 11.9 s; pinned corpus 364.9 to 414.1 s |
  | Goldens | every section of the five determinism suites unmoved; `near_room` new. Met |
  | Work figures | `tests/work.rs` main's to the unit (all 26 pass, the twin's new) and `work::` pass on 1, 2 and 8 threads; the twin 138,161 units on one and eight. Met |
  | Property suites | `edit_props` built and refused as main, seed for seed; `blend_props`, `boolean_props`, `general_props`, `heal_props`, `tolerant_boolean_props`, `intersect_props`, `retrim`, `blends`, `booleans`, `delete_faces` and ryustep's `checks` pass. Met |
  | Fuzzing | `edit`, `boolean`, `tweak` and `intersect` through the repo's `fuzz.yml`, three runs dispatched together (CI runs 44189324682, 44189337753 and 44189351240, 10 minutes each target per run, 30 minutes each on GitHub's runners): no crash, timeout or OOM. Runs 1 and 3's `edit` lost their runners during Build, before fuzzing (as main's nightly 44009681612 did for `tweak`, `euler` and `eda`), and were rerun green. Met |

- **Testing.** `near`'s `room_doubles_a_near_box_inside_the_rungs_box`, `room_goes_to_the_clipped_face_and_its_working_neighbours` and `no_room_where_every_near_box_is_the_rungs_box`; `retrim::tests`' `adjusted_builds_answer_only_when_they_build`, `only_a_narrowed_clip_at_a_carried_face_asks_room`, `a_clipped_face_given_room_runs_the_slot_out`, `room_never_drops_the_slots_floor`, `ctc_02s_plane_is_given_room` and `stc_10s_coplanar_plane_is_given_room` (cuts `nist_*_room.{body,txt}`); `tests/retrim.rs`' `the_near_room_twin_is_rounded_and_slotted` and `the_near_room_twins_slot_runs_out`; `tests/work.rs`' `the_near_room_twin_is_bounded`; the `near_room` golden.
- **Limits** (unmet, moved to ryukei 23): CTC 02 with PMI #295 (a wrong pin, `e153cd0e`); STC 10 #3044 (ambiguous at outside cylinder `e098ee50` once given room). Refusals that clip spend up to `ADJUSTS` adjusted builds a narrowed rung before refusing (FTC 07 rd nearly doubles). Left for 22.B to 22.D: FTC 07 rd's working face growing into a pin, FTC 10 rb's slit ball, FTC 07 AP242's cylinder and cone.

## Faces kept off pins (decided in ryukei phase 22.B)

Design 724, plan 22.B (#652).

- **Kept-off builds.** A narrowed build can refuse `Uncertain` at a table pair made of a working face and a pinned face whose input faces share no vertex and no edge (`ask_off_pin`). When it does, the rung is built again with the working face's near box cut back on one side (`off_pin`, `near::kept_off`, `cut_short`, `Adjust::Off`, the cut box stored as bits so `Adjust` stays `Copy` and `Eq`).
  - **How far.** The cut ends the sheet short of the pin's box by two amounts. One is the pair's tolerance: each face's `max_tolerance`, which is how `WorkBody::pairs` grows boxes. The other is the sheet's own overshoot past its near box on that side, read from the build that failed (question 1116).
  - **Which side.** Of the six sides, the one that removes the least length along its own axis (x low first on a tie). The cut must leave the face's own box and its changes' boxes inside (`near::own_box`, the near box before its reach). If no side does, nothing is asked.
  - **Budget.** Kept-off builds share 22.A's `adjusting` loop and its `ADJUSTS` (3) with room, each under its own `Scope::Rung` cap. A second cut tightens the first.
  - **The ladder's budget is unchanged.** Question 1117's shared budget wasn't needed: every refusal stayed inside 120 s on one thread (the slowest were STC 07 #11020 at 55 s and FTC 07 rd at 56 s). Linkrods #11 is past the deadline on main and the branch alike.
- **One way only.** `room` gives nothing where a face it names is kept off a pin, and `kept_off` gives nothing where the face has room. Either ends the adjustments, and the rung's first narrowed answer stands.
- **Why it holds.** A cut only takes sheet away. Where the result needs that sheet, a kept piece reaches the clipped side and the walk fails. The result is a refusal, never a wrong body (`a_cut_that_takes_what_the_result_needs_fails_its_walk`). First builds are never adjusted.
- **Census VII** (cox-worker-2, 2026-11-17, main `d5a84862`; #652):
  - FTC 07 rd's rung-2 narrowed build refuses at working NURBS `33b57350` (touching change `374dbdc2`) and pinned plane `f19ffa9e`. Plan 892 expected them to share nothing. They share a **vertex** (no edge).
  - The pin's box (x −0.1395…−0.1080, y −0.1141…−0.1056, z 0.06968…0.06982 m) meets the NURBS' own box (x −0.1411…−0.1380, y −0.1057…−0.1011, z 0.06829…0.07179) on every axis. So none of the six sides is valid: **INSIDE**.
  - Across the committed and the whole pinned corpus on main, that is the only narrowed `Uncertain` at a working face and a pin. So no body in either corpus takes a kept-off build, and every answer, golden and work figure is main's.
  - The cut is `nist_ftc_07_pin.{body,txt}`.
- **The dropped-face guard** (22.A's review) refuses an adjusted build whose journal deletes a working face left as it is. It applies to kept-off builds too. It may hide wins, where a right answer drops such a face. It stays. Census VII counted it firing 0 times, in FTC 07 rd, STC 10 #3044, and the whole committed and pinned corpus.
- **The clip owners** (22.A's review) are pinned on a real walk with `two_strips`: a block whose top is two coplanar strips sharing no vertex, its slot deleted. Rung 0's narrowed build clips one strip at the other's clipped side, and only the owners name the other strip in the ask. The test fails with the owners taken out.
- **What stops FTC 07 rd now:** the same pair, in 56 s (main 56 s). The pair shares a vertex, so `ask_off_pin` asks nothing, and it is INSIDE, so no box cut could part it. Recorded unmet on #652 and moved to ryukei 23.
- **Bars** (cox-worker-2, AMD Ryzen 7 9700X, release, 2026-11-17; branch `26efb098` against main `d5a84862`; one thread for the deletes, load 1.0 to 3.1 at their starts):

  | Bar | Result |
  |---|---|
  | Blend deletes, committed | 7 defeatured, as on main; FTC 07 rd refused `Uncertain` at pin `f19ffa9e` in 55.6 s (main 55.7 s; unmet, ryukei 23); FTC 10 rb `HealAmbiguous` (22.C) in 26.4 s (main 26.5 s). Met for the 7 |
  | Blend deletes, pinned | the 18 stay; 9 refused and linkrods past the deadline (122.0 s), as on main, every answer the same. Met |
  | No delete slower | no body that builds on main is refused or slower by more than 10% (every body within 7%, noise at a tenth of a second); every refusal inside 120 s; pinned corpus 415.7 s against main's 415.3 s. Met |
  | Goldens | every section of the five determinism suites unmoved. Met |
  | Work figures | `tests/work.rs` main's to the unit (26 pass); `work::` passes on 1, 2 and 8 threads. Met |
  | Property suites | `edit_props` built 40 of 78 and refused 38, as main, seed for seed; `blend_props`, `boolean_props`, `general_props`, `heal_props`, `tolerant_boolean_props`, `intersect_props`, `retrim`, `blends`, `booleans`, `delete_faces`, `tweak::retrim` and ryustep's `checks` pass. Met |
  | Fuzzing | `edit`, `boolean`, `tweak` and `intersect` through `fuzz.yml`, three runs (44218611485, 44218614632 and 44218617713; 30 minutes each target on GitHub's runners): no crash, timeout or OOM. Met |

- **Testing.** `near`'s `a_near_box_is_its_own_box_grown_by_its_reach`, `a_near_box_is_cut_short_of_a_pin_on_the_side_losing_least`, `a_cut_takes_the_sheets_overshoot_and_never_what_the_face_keeps`, `a_face_kept_off_a_pin_is_cut_and_a_second_pin_tightens_it` and `a_face_is_adjusted_one_way_only`; `retrim::tests`' `only_a_narrowed_uncertain_at_a_pin_it_shares_nothing_with_asks_a_cut`, `a_pins_cut_is_its_near_box_as_adjusted_cut_short_of_it` (`off_pin` on a real working body: the cut's boxes and gap, nothing left to cut once cut, and the rung building), `a_cut_takes_what_the_result_needs_fails_its_walk`, `ftc_07s_nurbs_reaches_its_pin`, `ftc_07s_nurbs_cannot_be_kept_off_its_pin` (cut `nist_ftc_07_pin.{body,txt}`) and `a_clips_owners_name_the_face_whose_side_was_reached`.
- **Limits** (unmet, moved to ryukei 23): FTC 07 rd, where working NURBS `33b57350` meets pin `f19ffa9e`, which touches it at a vertex, the pin's box meeting the NURBS' own box on every axis. A near box cut can't part faces that share a vertex. Whatever settles it must keep the NURBS off the pin some other way, for example by trimming its sheet at the shared vertex rather than its box. No body in the corpus takes a kept-off build yet, so the mechanism is covered by its unit tests only. The dropped-face guard may hide wins (above). Refusals at a pin they share nothing with would spend up to `ADJUSTS` kept-off builds a narrowed rung before refusing. Left for 22.C and 22.D: FTC 10 rb's slit ball, FTC 07 AP242's cylinder and cone.

## Slit seeds and test debts (decided in ryukei phase 22.C)

Design 724, plan 22.C (#652, #941, #948).

- **Slit seeds yield.** In the seed retry (21.C), a shortcut seed in conflict also yields where its piece is a slit piece: it uses every edge it uses exactly once each way round (`seeds::is_slit`, read from its arcs alone). Such a piece is its face's whole working sheet, so holding its old face says nothing about it (`yielded`; question 1053). A slit piece is never asked `holds_old`. A slit piece with no conflict, or seeded by rule 3 proper, never yields. `walk_again` and its call site are 21.C's: it runs only after every seed set failed, and its answer stands only if the walk closes or halts. A kept face the one closure doesn't reach is `Deleted`.
- **Why it holds.** A seed only says where the walk starts. The walk still demands one closure, and the result's check runs as on every re-trim.
- **Where it fires** (a hook in `yielded`, never committed): across `retrim`, `blends`, `booleans`, `delete_faces`, `edit_props`, `work`, `determinism`, `tweak` and ryustep's `defeature`, a slit seed that holds its old face yields only in the twin (below, where the walk then closes) and in FTC 10 rb (where it doesn't). No other answer moved.
- **Census VII** (cox-worker-2, 2026-11-18, main `6ea38b48`; #652). FTC 10 rb's two kept balls, `d0eb13c5` and `b627be14`, are shortcut seeds, slit pieces and hold their old faces at every rung (NURBS `a497893e` is rule 3's). With them dropped, the walk still fails at every rung:
  - rungs 0 and 1 (first builds): `Ambiguous` at pin `25482096`;
  - rung 2 (narrowed retry, 21.C's cut): past `CHOICES`, and with no cap no closure at all, its first failure `Ambiguous` at pin `4e6572af`;
  - rung 3: `Clipped` at `51c4bf10`.
- **What stops FTC 10 rb now** (unmet, moved to ryukei 23): two halves of one plane grow over the same gap. Plane faces `51c4bf10` and `3a1d8efe` (y = 23 mm, the same `Plane`, both `Forward`) lie either side of the blends deleted between the balls, so each grows over the same gap and their working faces' pieces coincide arc for arc (the cut's pieces 598–602 and 645–649). Every arc there has two partners, and the walk can't close. `absorbed` merges only same-surface faces that share an edge, and these share none. Merging same-surface faces bordering one group of deleted faces was tried and not kept: the walk still failed at every rung, partly because working face `006f1f95` runs both ways along the arcs that cut pins `4e6572af` and `1144cdb9` in two (FTC 07 rd's kind of contact). FTC 10 rb refuses `HealAmbiguous` at `d0eb13c5` in 26.5 s, and `KNOWN_REFUSED` still lists it.
- **The twin** (`ryukei_testkit::slit_seeds`): a block 0.1 × 0.08 × 0.06 m whose corner (−x, −y, +z) is rounded 0.01 m in three fillets meeting in a ball. The fillets along x and y are deleted with `Heal::Grow`, and the one along z and the ball are kept. Main refuses `HealAmbiguous` at the ball. Here the ball's slit seed yields in `attempt_with`'s seed retry, the walk closes, the kept fillet runs out to the corner and the ball is `Deleted`: 7 faces, one shell, the run-out volume. It takes 569,404 units on one thread and eight, and has its own `slit_seeds` golden. With the slit clause taken out it refuses as main does (M1 below). This pays #941 through the public `delete_faces`, so question 1127's fallback (driving `attempt_with` directly) wasn't needed.
  - Chosen by a search over the 8 corners, 3 kept fillets, 2 blocks and 3 radii. Of the 126 deletes run, 35 refused `HealAmbiguous` on main and 14 answers moved, all refusals to builds. This was the first where main's refusal named the ball and the branch built 7 faces.
  - The 127th delete (a 0.06 m cube's corner at r 0.002 m, keeping the fillet along x) panics in `region_box` ("a region holds a face"), on main too (#979).
- **Poles tested** (#948). `split`'s tests build turned sectors with `revolve`, add a lone vertex at the apex or pole to the face's table nodes, and split the face, with nothing stubbed:
  - `a_lone_apex_goes_to_the_one_cycle_passing_it` (a cone's quarter);
  - `a_lone_apex_no_cycle_passes_goes_to_the_middle_of_their_span` (a cone's quarter stopping 5e-7 below its apex);
  - `two_cycles_passing_a_lone_apex_place_it_nowhere` (a surface of revolution's half, cut along a meridian);
  - `a_lone_pole_the_rest_would_take_goes_to_the_cycle_passing_it` (Step 3b, a ball's octant).

  The two-cycle case can't be built on a cone. At a cone's apex the darts' parameter-plane directions all run along v, so `slots` can't order the face's two boundary rulings and refuses any arc ending there. A surface of revolution (a turned quadratic NURBS meeting the axis) has a pole `split` orders along the pole's line, and no closed genus, so its lone vertex reaches `pole_piece`.
- **Mutations.** Each of these makes a test fail:
  - M1 `(is_slit || !holds_old)` → `!holds_old`; M2 `r == 1 && f == 1` → `r == f`; M3 no `!uses.is_empty()`; M4 no shortcut test in `yielded`;
  - M5 `pole_piece`'s one passing cycle → `None`; M6 its two-or-more arm → fall through; M7 `middle(&own)` → the first span's start;
  - M9 Step 3b's `owner[*c]` → `k`.

  Two survive and are equivalent on these inputs. M8 (no boundary-dart filter in `pole_piece`) survives because a hole on a face bounded in its free parameter lies inside the boundary's span. M10 (`passing_pole` reads darts' starts) survives because a closed cycle leaves every vertex it arrives at.
- **The public-body search** (#948) found none. A cone's quarter and half, a ball's octant, and a turned NURBS's quarter and half were each touched at the apex or pole by a block's corner (three placements), a sphere (on and off the axis) and a second cone apex to apex (two turns), and each united, subtracted and intersected: 105 booleans. Unites refuse `NonManifold` at the apex, and subtracts and intersects leave no lone vertex at the pole. Across `booleans`, `blends`, `retrim`, `delete_faces`, `general_props`, `general_booleans`, `tolerant_booleans` and the lib tests, `pole_piece` is reached only for lone vertices that aren't at a pole, and Step 3b never. The hand-built tests stand.
- **Bars** (cox-worker-2, AMD Ryzen 7 9700X, release, 2026-11-18; branch `e8b6f9f7` against main `6ea38b48`; one thread for the deletes, load 1.0 to 3.4 at their starts):

  | Bar | Result |
  |---|---|
  | Blend deletes, committed | 7 defeatured, as on main; FTC 10 rb's cause recorded (above), `HealAmbiguous` at `d0eb13c5` in 26.5 s (main 27.1 s); FTC 07 rd `Uncertain` at pin `f19ffa9e` in 55.9 s (main 60.0 s). Met but for FTC 10 rb (unmet, ryukei 23) |
  | Blend deletes, pinned | the 18 stay; every answer main's; linkrods #11 past the deadline on both (122.1 s). Met |
  | No delete slower | no body that builds on main is refused or slower by more than 10%. FTC 06 AP242 #2155 read +18% once (0.38 s against 0.45 s) and 0.200 s on both, three times alternately. Every refusal inside 120 s; pinned corpus 418.9 s against main's 415.0 s. Met |
  | Goldens | the five determinism suites pass, `slit_seeds` the one new line. Met |
  | Work figures | `tests/work.rs` main's to the unit, the twin new (569,404 units); `work::` passes on 1, 2 and 8 threads. Met |
  | Property suites | `edit_props` built 40 of 78 and refused 38, as main, seed for seed; `blend_props`, `boolean_props`, `general_props`, `heal_props`, `tolerant_boolean_props`, `intersect_props`, `retrim`, `blends`, `booleans`, `delete_faces`, `tweak::retrim`, `split` and ryustep's `checks` pass. Met |
  | Fuzzing | `edit`, `boolean`, `tweak` and `intersect` through `fuzz.yml`, three runs (44246178220, 44246180764 and 44246183691; 26 to 33 minutes a target on GitHub's runners): no crash, timeout or OOM. Met |

- **Testing.**
  - `seeds`: `a_piece_using_each_of_its_edges_once_each_way_is_a_slit`, `a_slit_shortcut_seed_yields_though_it_holds_its_old_face`, `a_slit_piece_with_no_conflict_or_by_rule_3_proper_never_yields`, `a_slit_piece_is_never_asked_whether_it_holds_its_old_face`, `a_slit_seed_yields_with_the_weak_seeds_of_its_set`, and `ftc_10s_slit_ball_yields`, which replaces 21.C's `ftc_10s_slit_has_no_seed_to_yield`.
  - `tests/retrim.rs`: `the_slit_seeds_twin_is_a_rounded_corner` and `the_slit_seeds_twins_ball_is_deleted`. `tests/work.rs`: `the_slit_seeds_twin_is_bounded`. The `slit_seeds` golden.
  - `split`: `turned_sectors_reach_their_apex_and_pole` and the four pole tests above.
- **Limits** (unmet, moved to ryukei 23):
  - FTC 10 rb: two halves of one plane grown over the same gap, and a working face along the arcs that cut its pins (above).
  - Carried from 22.A and 22.B: CTC 02 with PMI #295, STC 10 #3044, FTC 07 rd.
  - `pole_piece`'s arms and Step 3b are reached by hand-built tables only, and a cone's apex can't hold an arc ending at it.
  - Left for 22.D: FTC 07 AP242's cylinder and cone.

## Ruled quadrics, the bars and the verdict (decided in ryukei phase 22.D)

Design 724, plan 22.D (#652, #658).

- **The closed form** (see `kernel-intersections.md`): a cylinder against a cone, or a cylinder of another radius or on a skew axis, through the cylinder's rulings (`ss_exact::ruled`). A pinch and a near miss within the resolution refuse `Uncertain`, as before (question 1153). Not one of `exact`'s pairs: every pair that traces and fits keeps its result, and it is never tried in a re-trim rung's first build (question 1054).
- **Where it is tried: a departure.** Design 724 put it after a failed trace, beside the tube contact. On FTC 07 AP242's cut the trace certifies three chains and the fit of them fails `Uncertain`, and no input fails the trace itself: the suites, and 3,000 seeded grazing cylinder/cone and cylinder/cylinder pairs, none of which failed its trace while 7 failed their fit. So `ss::meet` tries the form only once a trace's fit has failed, and a failed trace refuses as before. The trace-fail call site, reached by nothing, was removed (no untested paths, 22.B's and 22.C's lesson).
- **Where it fires** (a hook, never committed): `booleans`, `blends`, `retrim`, `delete_faces`, `general_booleans`, `tolerant_booleans`, `blend_booleans`, `intersect_props`, `boolean_props`, `edit_props`, and ryustep's `checks` and `defeature`: never. The lib (1,419 tests then): 3 tries, 3 answers, all on FTC 07 AP242's cut. With this plan's later tests (1,422 now): 8 answers (the cut's two face tests, 3; the seeded grazes, 5) and one refusal (the pinch), and a torus/plane pair in `tweak::retrim` that `ruled` declines at once. Every suite passes.
- **Census VII** (cox-worker-2, 2026-11-18, main `8d3807dd`; #658). FTC 07 AP242's cut (`nist_ftc_07_ap242_miss_work.body`): cylinder `79b561f3` (r 1.524 mm) against cone `178d3260` (r 12.7 mm, 1°). The trace certifies three chains, and their fit refuses. `Δ` has no root and is certified positive all round: every ruling of the pin crosses the cone, in two curves round the pin of 78 Hermite spans each. The face meet is two stretches and no contact, in 18,749 units. `ftc_07_ap242s_cylinder_and_cone_meet_in_closed_form` replaces 21.B's `…_still_refuse`; in a first build the pair still refuses and the form is never tried.
- **FTC 07 AP242 #13541**, rerun once (the owner's decision: no hunt): refused `Uncertain` at `784aeb19` in 36.0 s (35.6 s before). Its old pair meets in closed form; the form was tried 16 times, all at a failed fit. The other 12 are the pattern's three other pins, the same 1.524 mm cylinders against the same 12.7 mm, 1° cones at x = ±107.95 mm, z = ±82.55 mm. Each gives `Δ` one unsure root at θ ≈ −0.7767 and `N` none: `Δ ≥ 0` touching zero, one ruling tangent to the cone while every other crosses it, a pinch, which the form refuses (question 1153). Moved to ryukei 23. SolidWorks also refuses FTC 07 AP242 as one operation and won't delete `79b561f3`.
- **The twin** (`ryukei_testkit::ruled_pin`): a 40 × 40 × 30 mm block bored along z by a 1° frustum, and a pin of radius 1.524 mm along x at 15 mm, its axis 11.2 mm from the bore's, whose outer ruling sinks `BITE` (3.1e-9 m) or `CROSSING` (0.1 mm) into the wall. The search, over bites from 1e-9 to 1e-4 m, heights 10 to 22 mm, and the pin's inner ruling grazing from the block side (63 cases), found no shape main refused: a cylinder and cone cut by a boolean trace and fit every time, so the form never fires there. Both bites build and check clean, and 2,000 seeded points fall where the solids say. The `ruled_pin` golden (`4744568f54f5c51a`) and work figure (22,661 units) pin the graze's answer. The real path is driven by FTC 07 AP242's cut and by `a_graze_whose_fit_fails_meets_in_closed_form` (three of the seeded grazes, through `surface_surface`).
- **Mutations.** Each of these makes a test fail:
  - M1′, the fit arm's `!m.in_first_build()` removed (the FTC cut test, and in debug builds `a_graze_whose_fit_fails_meets_in_closed_form`, which meets each graze in a first build too); M2, the form tried before the trace in `exact` (`a_pair_that_traces_never_tries_the_ruled_form`); M3, `Δ = B² + AC` (the sampled tests and more);
  - M4, the other nappe kept (`the_cones_other_nappe_is_left_out`); M5a, no near check where `Δ` has no root (`a_near_miss_within_the_resolution_is_never_nothing`); M5b, no near count per stretch (`a_stretch_where_the_rulings_miss_holds_two_roots_of_n`);
  - M6, no touch (`an_outside_graze_is_a_touch`); M7, the seams unchecked (both seam tests); M8, an uncertain `A` taken as positive (`an_axis_along_a_ruling_is_not_this_forms`, through `charts` directly: a 45° cone's ruling makes `A` 5.6e-17, and without the check the curves blow past the span cap, so `ruled` alone still said `None`);
  - M9, a pinch taken as a touch (`an_inside_graze_is_a_pinch_and_refused`); M10, the apex never on the cylinder (`the_cones_other_nappe_is_left_out`, through `apex_off`: a curve through the apex gives `Δ` a double root there, refused later anyway); M11, the loop's end tangent's sign (five tests); M12, the larger cylinder ruled (`skew_cylinders_of_unequal_radii`: the branches must run round the smaller one, angle for parameter); M13, no call at a failed fit (the FTC cut tests, the seeded grazes and the pinch); M14, the fit arm's refusal turned into an empty meeting (`a_pinch_whose_fit_fails_still_refuses`).

  M1′, M12, M13 and M14 are caught in debug builds too, which CI's nextest runs. The twin catches none of them, since the form never fires on it.
- **The verdict** (owner, 2026-11-18: "go for SW parity and call it good"). Phase 22 ends with these unmet, each moved to ryukei 23, "SolidWorks parity on blend deletes":
  - CTC 02 with PMI #295: a wrong pin (`1294043e` runs past pinned cylinder `e153cd0e`; 22.A). SolidWorks deletes it in one operation (0.30 s), so ryukei 23 takes it first.
  - STC 10 #3044: ambiguous at outside cylinder `e098ee50` (22.A).
  - FTC 07 rd: a pin touching the working face at a vertex (22.B).
  - FTC 10 rb: two halves of one plane grown over the same gap (22.C).
  - FTC 07 AP242 #13541: pinches at the pattern's three other pins (above).

  A SolidWorks 2026 comparison on the same five deletes (Delete Face → Delete and Patch, seiraiyu1, 2026-11-18; initiative 519) refuses FTC 07 rd, FTC 10 rb, STC 10 and FTC 07 AP242 as one operation (0.1 to 2 s each), and won't delete FTC 07 AP242's `79b561f3`, the cylinder ryukei stopped on. Feature by feature it deletes 75 of 101 (FTC 07 rd), 90 of 94 (FTC 10 rb), 104 of 108 (STC 10) and 68 of 101 (FTC 07 AP242), every partial result valid. ryukei 23 continues blend-delete work against that: CTC 02 with PMI, per-feature partial deletes with valid solids, and refusals that fail fast with their cause. Cases SolidWorks also refuses as one operation are out of its scope.
- **Bars** (cox-worker-2, AMD Ryzen 7 9700X, release, 2026-11-18; branch `2b08edda` against main `8d3807dd` and before phase 22 `8b438986`; one thread for the deletes; one-minute load 2.6 to 3.9 at their starts, the box shared):

  | Bar | Result |
  |---|---|
  | Blend deletes, committed | 7 defeatured on all three; FTC 07 rd `Uncertain` at pin `f19ffa9e` (31.7 s before phase 22, 63.1 s main, 56.2 s branch) and FTC 10 rb `HealAmbiguous` at `d0eb13c5` (26.5, 26.9, 26.6 s). Not met: unmet, ryukei 23 |
  | Blend deletes, pinned | the 18 stay, bit for bit; FTC 07 AP242 `Uncertain` at `784aeb19` in 37.1 s (main and before: `79b561f3`, 36.6 and 36.1 s); STC 10 `GapNotHealed` (27.6 s; 27.9 main) and CTC 02 with PMI `GapNotHealed` (12.1 s, as main); linkrods #11 past the deadline on all three (122.1 s). Not met: unmet, ryukei 23 |
  | No delete slower | every answer main's but FTC 07 AP242's stop; pinned corpus 418.4 s against main's 420.4 s (366.3 s before phase 22, its refusals spending less). CTC 01 to 05 rd read 11 to 42% slower once, just after a load spike; three alternate retimes put them level (CTC 05 rd median 6.56 s against 6.50 s, CTC 04 rd 1.06 s against 1.18 s). Every refusal inside 120 s. Met |
  | Goldens | ryukei, ryucad, ryusketch, ryumate and ryustep's determinism suites pass, `ruled_pin` the one new line. Met |
  | Work figures | `tests/work.rs` main's to the unit, the twin new (22,661 units); `work::` passes on 1, 2 and 8 threads. Met |
  | Property suites | `edit_props` built 40 of 78 and refused 38, as main, seed for seed; `blend_props`, `boolean_props`, `general_props`, `heal_props`, `tolerant_boolean_props`, `intersect_props`, `retrim`, `blends`, `booleans`, `delete_faces`, `general_booleans`, the lib's tests and ryustep's `checks` pass. Met |
  | Fuzzing | `edit`, `boolean`, `tweak` and `intersect` through `fuzz.yml`, three runs (44286251823, 44286256755 and 44286260526): no crash, timeout or OOM. Met |

- **Testing.** `ss_exact::ruled`'s `a_rulings_quadratic_is_the_quadric_along_it`, `the_charts_hold_delta`, `a_root_on_a_chart_seam_turns_the_seams`, `signs_round_the_turn_make_arcs_touches_or_nothing`, `a_stretch_where_the_rulings_miss_holds_two_roots_of_n`, `a_loop_runs_both_branches_and_closes`, `ruled_takes_cylinders_with_cones_or_cylinders_only`, the sampled `a_pin_through_a_bore_meets_it_in_two_curves_round_the_pin`, `a_pin_through_a_bores_wall_meets_it_in_one_loop`, `a_rod_wider_than_a_bore_meets_it_in_two_loops`, `skew_cylinders_of_unequal_radii` and `a_root_on_a_chart_seam_still_gives_its_loop`, and `an_outside_graze_is_a_touch`, `a_pair_kept_apart_meets_nowhere`, `a_near_miss_within_the_resolution_is_never_nothing`, `an_inside_graze_is_a_pinch_and_refused`, `an_axis_along_a_ruling_is_not_this_forms`, `the_cones_other_nappe_is_left_out`; `ss_exact`'s `a_pair_that_traces_never_tries_the_ruled_form`, `a_graze_whose_fit_fails_meets_in_closed_form` and `a_pinch_whose_fit_fails_still_refuses` (one of FTC 07 AP242's other pins with its bore, as the delete meets them, bit for bit); `face`'s `ftc_07_ap242s_cylinder_and_cone_meet_in_closed_form` and the updated `ftc_07_ap242s_pair_is_the_same_both_ways_and_inside_a_rungs_cap`; `tests/booleans.rs`' `a_pin_grazing_or_crossing_a_conical_bore_is_cut`; `tests/work.rs`' `the_ruled_pin_twin_is_bounded`; the `ruled_pin` golden.
- **Limits:** a pinch (two branches crossing at a touch) and cone against cone on different apexes have no closed form; a failed trace of a cylinder against a cone or cylinder refuses as before; the certified miss's end-to-end test still waits for a pair with no implicit form (#935's review).

## Released pins (decided in ryukei phase 23.A)

Design 919, plan 23.A (#658).

- **Released pins.** A narrowed build whose walk fails `Open`, `Ambiguous` or `Clipped` at a pinned face asks that pin released (`ask_release`, `Adjust::Released`), but only where room asks nothing. The rung is built again with the pin as a working face. It is never pinned again in that rung (`near::pinned_but`), and any pin round a pinch the release opens becomes a working face too (`near::unpinched`, on forced pins as well).
  - **Where a failure lies.** At the failing piece's own face where that is pinned. Otherwise at every pinned face one of the piece's arcs bounds or lies in (the table edges' pcurves; `pins_at`). The walk names a piece, not the arc it couldn't partner, so every arc is read. Every pin the failure lies at is released in one build.
  - **Its near box** (`near::near_of`, `released_box`): its own near box joined with the adjusted near boxes of the carried faces it shares an edge with (released ones left out), inside the rung's box. A released face is given no room of its own and is never kept off a pin: a face is adjusted one way only.
  - **Order and budget.** Room is asked first, and a release only when room asks nothing. A narrowed rung makes at most `RELEASES` (2) released builds, each under its own `Scope::Rung` cap, counted apart from `ADJUSTS` (`adjusting`: an ask that releases more faces than the build that asked it is a release). The first build that builds answers; otherwise the rung's first narrowed answer stands. 22.A's dropped-face guard applies.
  - **`narrowed_rung`** is the narrowed build and its adjusted and released builds, as `retrim_with` makes them; the tests drive it with forced pins. `near::pinned` is now the tests' only (`pinned_but` releasing nothing), and `off_pin` reads a face's box through `near_of`.
- **Census VIII (23.A)** (cox-worker-2, AMD Ryzen 7 9700X, 2026-11-18, main `ffafb0bd`, release, one thread; posted on #658):
  - **CTC 02 with PMI #295** (487 faces) on main: rung 3's narrowed build (`Retry`, 121 pins) is clipped at `1294043e`, given room twice, then fails `Ambiguous` at pinned cylinder `e153cd0e` (`GapNotHealed`, 12.6 s, 20,953,786 units). On the branch it asks `e153cd0e` released (120 pins). The released build's walk finds two closures. Planes `06252748` (piece 491) and `ad25abb3` (513) close the region, or so do the cylinder (520) and plane `1294043e` (528). The delete still refuses `GapNotHealed`, one capped build later (21,098,921 units).
  - **The twin** (below) on main: refused `HealAmbiguous` at the pinned start plane (piece 9, rung 3 `Retry`, 7 pins), for every slot end tried (0.04 to 0.08 before the round). Released, its walk fails at the plane itself. Edge 94, where the top meets the plane, is used twice the same way, because the plane's sheet is carried over its neighbours' near boxes, across the block's whole section. It fails that way unpinned in rung 2's first build too. Carrying it over its own near box alone fails the same way.
  - **The raised block's wrong pin** (21.A's, debug): with any side forced as the pin, the walk fails `Clipped` at a working face, and room keeps asking past `ADJUSTS` (a flat face's near box doubles on its thin axis). So no release comes through `narrowed_rung` there.
- **The verdict** (the coxswain, 2026-11-18, the owner's choice of follow-up): releasing a pin moves the failure from the pin to a working face, so design 919's rule settles neither body. 23.A lands the mechanism, bounded and unit-tested, with nothing on main moving. CTC 02 with PMI stays out of `PINNED_DEFEATURED`, and its one-operation parity moves to ryukei 24, whose first plan reads the two closures above. Its healed body isn't committed: no test uses it.
- **The twin** (`ryukei_testkit::released_pin`): `pinned_faces`' block with its blind slot ending `SHORT` = 0.05 before the round, its far end deleted. It guards the release. `the_released_pin_twin_asks_its_start_plane_released` asserts the refusal at the start plane and 71,126 units (main's 70,462, without the released build). The `released_pin` golden hashes the refusal and the units. Both run in debug CI.
- **Bars** (cox-worker-2, AMD Ryzen 7 9700X, release, 2026-11-18; branch `f0ffac1f` against main `ffafb0bd`; one thread for the deletes. The box was shared, with a one-minute load of 10 to 110 during the runs, so times are only indicative):

  | Bar | Result |
  |---|---|
  | CTC 02 with PMI #295, one operation | Not met: the release is asked and built, and the delete still refuses `GapNotHealed` (13.4 s; main 13.3 s). Moved to ryukei 24 |
  | No delete changed | the 7 committed and 18 pinned bodies that defeature stay, bit for bit (`dump_unnamed` hashes); every refusal's answer as main's (FTC 07 rd, FTC 10 rb, FTC 07 AP242, STC 10, CTC 02 with PMI; linkrods #11 past the deadline); pinned corpus 446.2 s against main's 508.0 s under load. Met for every body that builds. Refusals that now try a release cost its capped builds: STC 10 #3044, retimed three times alternating with main, takes 32.0 to 32.7 s against 28.3 s (+13%) and 23,975,493 units against 21,956,467 (+9.2%) for the same `GapNotHealed`; CTC 02 with PMI's release costs 145,135 units (+0.7%) |
  | Goldens | ryukei, ryucad, ryusketch, ryumate and ryustep's determinism suites pass on branch and main, `released_pin` the one new line. Met |
  | Work figures | `tests/work.rs` main's to the unit, the twin new (71,126 units, the same on one thread and eight). Met |
  | Property suites | `edit_props` built 40 of 78 and refused 38, as main, seed for seed; `blend_props`, `boolean_props`, `general_props`, `heal_props`, `tolerant_boolean_props`, `intersect_props`, `retrim`, `blends`, `booleans`, `delete_faces`, the lib's tests, ryustep's `checks` and ryucad's `direct_edits` pass. Met |
  | Fuzzing | `edit`, `boolean`, `tweak` and `intersect` through `fuzz.yml`, three runs (44337481492, 44337487140 and 44337494141): no crash, timeout or OOM. Met |

- **Mutations** (debug, as CI's nextest runs them). Each of these makes a test fail:
  - M1, `RELEASES` = 0 (`released_builds_have_their_own_budget`, the twin, the golden); M2, `ask_release` never asking (`only_a_narrowed_walk_failing_at_a_pin_asks_its_release`, the twin, the golden); M3, no `.or_else(ask_release)` at the call site, main's rule (the twin, the golden);
  - M4, `pins_at` ignoring the arcs, and M5, ignoring the piece's own face (`a_failure_lies_at_its_pieces_pin_or_the_pins_its_arcs_lie_on`); M6, a release asked on a first build (`only_a_narrowed_walk_failing_at_a_pin_asks_its_release`);
  - M7, `near::pins` not told what is released (the twin, the golden); M8, forced pins ignoring the release (`a_wrong_pin_released_builds_the_taller_box`); M9, `released_box` without its neighbours (`a_released_faces_near_box_holds_its_working_neighbours`, the twin, the golden);
  - M10, room given to a released face, and M11, a released face kept off a pin (`a_released_face_takes_no_room_and_no_cut`); M12, releases counted against `ADJUSTS` (`released_builds_have_their_own_budget`); M13, `pinned_but` ignoring `released` (`a_released_face_is_never_pinned`, `a_release_unpinches_its_neighbours`, the twin, the golden); M14, a release asked before room (`a_wrong_pin_released_builds_the_taller_box`, `section::near_room`).
- **Testing.** `near`'s `a_released_face_is_never_pinned`, `a_release_unpinches_its_neighbours`, `a_released_faces_near_box_holds_its_working_neighbours` and `a_released_face_takes_no_room_and_no_cut`; `retrim::tests`' `released_builds_have_their_own_budget`, `a_failure_lies_at_its_pieces_pin_or_the_pins_its_arcs_lie_on`, `only_a_narrowed_walk_failing_at_a_pin_asks_its_release` and `a_wrong_pin_released_builds_the_taller_box` (room first, then a forced pin released builds the taller box; the release through `narrowed_rung` is the twin's); `tests/retrim.rs`' `the_released_pin_twin_is_rounded_and_slotted` and `the_released_pin_twin_asks_its_start_plane_released`; `tests/work.rs`' `the_released_pin_twin_is_bounded` (release); the `released_pin` golden.
- **Limits.** A release reads every arc of the failing piece, so it may release a pin that needn't grow; that costs one capped build and leaves the first answer. A released face is carried over its neighbours' near boxes, which can carry it past the region it bounds (the twin's start plane across the block's whole section) or let it close a gap other faces close too (CTC 02's two closures). Ryukei 24 reads those. STC 10 #3044, FTC 07 rd, FTC 10 rb and FTC 07 AP242 #13541 refuse as before (SolidWorks refuses them as one operation too).

## The gap's budget (decided in ryukei phase 23.B)

Design 919, plan 23.B (#658).

- **One cap a deleted set.** `delete::grow` runs each set's re-trim within its gap (`grow_within`, `retrim_gap`, `Scope::Gap` of `GAP` units; see `kernel-work.md`). This applies to deletes only: moves, offsets, replaces and drafts keep their ladders and see no gap (`retrim_with`).
- **Past the gap** (`climb_within`): no build starts, `settle`'s narrowed retry included. The build that ran the gap out is discarded unless it built. The ladder answers its last finished rung's cause, or `Uncertain` at the set's least face if no rung finished. `narrowed_rung` starts no adjusted or released build past the gap (its `once` answers `Unchanged`, which the ladder discards). There is no new error, and `grow`'s `RegionTooSmall` → `GapNotHealed` applies as before. `climb` is `climb_within` never spent, and only the tests call it.
- **Census VIII (23.B)** (cox-worker-2, 2026-11-18, main `ede45371`, release, one thread a delete, Proxmox host load 60 to 120). It covered ryukei's `delete_faces`, `retrim`, `blend_edits`, `tweaks`, `drafts`, `work`, `fuzz_regressions`, `tweak_props`, `edit_props` and `--lib tweak::`; ryustep's `defeature`, committed and pinned; and ryucad's `direct_edits`. 328 sets built.
  - **The largest built ladder**, 9,871,261 units, is the bent rod's rim (`a_bent_rods_rim_is_deleted`, plan 19.A). Its rung-0 first build spends 9,606,924 refusing `Uncertain`, and its narrowed retry builds in 264,337. The next largest is 1,009,883 (pinned FTC 08's pocket floor).
  - **32 sets refused**, the largest linkrods #11 (27,459,995), FTC 07 rd (26,868,113), STC 10 #3044 (23,891,761), FTC 07 AP242 #13541 (22,336,105), CTC 02 with PMI (20,973,765) and FTC 10 rb (17,059,202). Each refusal spends most of its units in one or two builds of 9 to 14 M that refuse `Uncertain`. For FTC 07 rd that is its rung-0 first build of 14.3 M; for the other three it is rung 2's first build after two cheap rungs (1.2 to 1.6 M each).
- **The verdict on the 10 s bar** (the owner, 2026-11-18): **unmet.** Design 919's rule puts `GAP` at `1 << 26`, above every refused ladder, so the four one-operation refusals SolidWorks 2026 also refuses keep main's answers and times:
  - FTC 07 rd: `Uncertain` at pin `f19ffa9e`, 55.5 s.
  - FTC 10 rb: `HealAmbiguous` at `d0eb13c5`, 26.5 s.
  - STC 10 #3044: `GapNotHealed` at `05bec1f4`, 31.5 to 34.4 s.
  - FTC 07 AP242 #13541: `Uncertain` at `784aeb19`, 36.1 to 39.4 s.

  Any gap under 9.87 M would refuse the bent rod's rim, which builds, and the refusals spend their time in builds shaped like its first one. Units alone can't tell those builds apart. Making them refuse sooner is a later follow-up, not 23.B's. `KNOWN_REFUSED` and `PINNED_REFUSED` (STC 10 and FTC 07 AP242 must refuse typed) record it.
- **Bars** (cox-worker-2, AMD Ryzen 7 9700X, release, 2026-11-18; branch `401575127` against main `ede45371`; one thread for the deletes; host load 1 to 120, so main and the branch were run alternately):

  | Bar | Result |
  |---|---|
  | One-operation refusals inside 10 s | **Unmet** (above): each answers as main, in main's time |
  | No delete slower | Met: the 7 committed and 18 pinned bodies that defeature stay bit for bit (`dump_unnamed` hashes). Every refusal's answer is main's. Pinned corpus retimed alternately: main 460.3 and 451.0 s, branch 451.8 and 454.0 s |
  | Goldens | Met: ryukei, ryucad, ryusketch, ryumate and ryustep's suites are unmoved |
  | Work figures | Met: `tests/work.rs` is main's to the unit; `a_refused_delete_is_bounded` is new (879 units) |
  | Property suites | Met: `edit_props` as main, seed for seed. `blend_props`, `boolean_props`, `general_props`, `heal_props`, `tolerant_boolean_props`, `intersect_props`, `retrim`, `blends`, `booleans`, `delete_faces`, the lib's tests, ryustep's `checks` and ryucad's `direct_edits` pass |
  | Fuzzing | `edit`, `boolean`, `tweak` and `intersect` through `fuzz.yml`, three runs (44416276194, 44416280254 and 44416283983; the first's `edit` job lost its runner during Build, before fuzzing, and its rerun passed): no crash, timeout or OOM. Met |

- **Mutations** (debug, as CI's nextest runs them). Each of these makes a test fail:
  - M1, `GAP` = `u64::MAX` (`a_gap_is_a_scope_its_rungs_share`);
  - M2, `capped_with` ignoring its units (the gap, `exhausted`, `a_set_past_its_gap_…` and `a_retrim_within_its_gap_…` tests);
  - M3, `exhausted` as `>=` (`a_meter_is_exhausted_past_its_innermost_cap_only`);
  - M4, M5 and M6, `climb_within` without its check before each rung, between the first build and `settle`, or after a rung's answer (`a_ladder_stops_at_its_gap_with_its_last_finished_rungs_cause`);
  - M7, `narrowed_rung` starting builds past the gap (`a_narrowed_rung_past_its_gap_starts_no_more_builds`);
  - M9, the fallback naming no face (`a_set_past_its_gap_…`, `a_retrim_within_its_gap_…`).

  Two survive, as expected: M8, a gap check that ignores whether there is a gap, which only matters for a re-trim inside another cap, and none exists today; and M10, `grow` without a gap, which changes nothing at `1 << 26`.
- **Testing.** `work`'s `a_gap_is_a_scope_its_rungs_share` and `a_meter_is_exhausted_past_its_innermost_cap_only`; `retrim::tests`' `a_ladder_stops_at_its_gap_with_its_last_finished_rungs_cause`, `a_retrim_within_its_gap_builds_and_past_it_refuses_at_the_least_face` and `a_narrowed_rung_past_its_gap_starts_no_more_builds`; `delete::tests`' `a_set_past_its_gap_refuses_with_its_last_finished_rungs_cause` and `a_set_that_builds_spends_what_it_did_under_its_gap`; `tests/work.rs`' `a_refused_delete_is_bounded`; ryustep's `PINNED_REFUSED`.
- **Limits.** A refusal past a gap may name its set's least face instead of the pair it would have stopped at. Today no set reaches `1 << 26`. ryukei 24's CTC 02 with PMI and 23.C's partial deletes inherit the refusals' cost: a refused unit can spend up to 27 M units, about a minute on cox-worker-2.

## Partial blend deletes (decided in ryukei phase 23.C)

Design 919, plan 23.C (#658).

- **The operation.** `tweak::delete_blends_partial` and `delete_blends_partial_with` delete what `delete_blends` picks, where they can, and answer `(Body, Journal, PartialDelete)`. The report holds the recognition its indices point into, the units deleted (`BlendUnit`: blend indices and sorted face names) and the units kept (`KeptUnit`: the unit and the last error it refused with), each by least face name.
- **Units.** A unit is `remake::close` of one picked blend alone: the blend, its whole chain and every corner it reaches, with their faces (`partial::units`). Closure is symmetric, so units partition the closed picks. A unit may hold blends that weren't picked: a picked blend's chain, which `delete_blends` deletes too.
- **The order.**
  1. Picking is `delete_blends`' own: `remake::pick` is the part both share.
  2. Each edge-connected set is grown whole, as `delete_faces_in` grows it: the same key, in order of least name, journals merged the same way. A set `delete_faces_in` would refuse before building (no boundary: `GapNotHealed`; closable: `GrowWouldCap`) refuses here likewise. A set whose faces an earlier growth took refuses `GapNotHealed`, and its units then find their faces gone and count as deleted.
  3. A unit is deleted where every set holding its faces built. The rest are tried one by one in passes, each a `delete_faces_in` with `Heal::Grow` over the unit's faces still present. A unit that refused is tried again only after a step that built touched a face sharing a vertex with it at that try (`touched`: `Modified`, `Deleted`, a `Split` or `Merged` parent, a `Replaced` old). Passes repeat while one deletes something.
  4. A set of one unit that refused waits for a neighbour like a unit that refused: trying it again at once would repeat its refusal at its whole cost.
- **The journal.** Where every set builds, the body and journal are `delete_blends`' bit for bit. Otherwise the journal is `remake::net` of every step that built (now `pub(crate)`).
- **Budgets and cancels.** `work::run_keeping` is `work::run` for a call that settles its own budget. It counts what the call spent and still answers `Cancelled` for a cancel, but past the budget the call's answer stands. After every step, `Meter::stop_cause` says what halted the meter. A cancel answers `Err(Cancelled)`. A budget keeps the unit being tried, and every unit that would have been tried again, with `BudgetExceeded { spent, budget }`; a unit nothing changed round since it refused keeps its own cause. Before anything is built, the call refuses only as `delete_blends` refuses first: a bad size, `NotABlend`, recognition, `NotASolid`.
- **Steps.** `partial::partial_with` takes its steps as `Steps` (a set's growth, a unit's delete). `delete_blends_partial` gives the kernel's; the unit tests give steps that refuse where they choose, so the unit path is tested in a debug build.
- **The twin** (`ryukei_testkit::partial_deletes`). The plan's twin was a slab's full round, which can't work: recognition reads no fillet within `FULL_ROUND` (0.01 rad) of a half turn, and that also rules out the plan's fallback, a slot's round floor. The twin used instead is an extruded profile:
  - a slab 60 × 10 mm, 40 mm deep, with a disc of radius 10 mm floating 2 mm above it;
  - two concave 4 mm bridges joining them, each rolling on the slab's top and the disc's cylinder, which never meet;
  - a 2 mm fillet on the slab's bottom −x edge.

  The disc reads as a 10 mm fillet on the bridges, so the twin deletes up to 5 mm (`MAX_SIZE`). `delete_blends` refuses it whole. The partial delete deletes the fillet and keeps both bridges, each `HealAmbiguous`, one valid solid at the profile's closed-form volume (`the_partial_deletes_twin_keeps_its_bridges`, 1.7 s in debug). A second twin, the front cap's outline chained round the bridges, was tried and dropped: its chain unit refuses `GapNotHealed` alone, and a bridge tried as a unit runs minutes in debug.

- **Census VIII (23.C)** (cox-worker-4, AMD Opteron 6380, 8 threads, shared, host load 10 to 40; 2026-11-23; release, one thread a delete; times indicative only). The picks under 2 mm are design 919's: 101, 94, 108 and 101 faces. `delete_blends` refuses each, as on main: 414, 200, 236 and 273 s here (26.9, 17.1, 24.0 and 20.0 M units).
  - **FTC 07 rd** has 14 units in 12 sets. Two sets build (16 faces each, about 1 s). The other 10 refuse whole, 9 `Uncertain` and 1 `GapNotHealed`, at 13 to 57 M units, 200 to 1,470 s each. Its two two-unit sets refuse again unit by unit.
  - **FTC 10 rb** has 19 units in 4 sets. Three sets build (28 faces). The 66-face set refuses whole (`HealAmbiguous` at ball `d0eb13c5`). Its 12 units then each refuse alone: the 55-face chain `GapNotHealed`, and 11 one-face units, 9 `Uncertain` and 2 `GapNotHealed` at the full gap of 67 M units.
  - **STC 10 #3044** has 33 units in 18 sets. 16 sets build (38 faces). The 66-face set (`GapNotHealed`) and a 4-face set refuse, and so do all 13 of their units.
  - **FTC 07 AP242 #13541** has 12 sets, each one unit, and every one refuses: 8 `Uncertain` and 4 `GapNotHealed`.
  - No unit was tried again: nothing built after a refusal. Every unit kept refuses when grown on its own, as its set does. So the shortfall is the growth on these bodies (#652's family, mostly `Uncertain` near the gap), not the partial order. Decision 7 found no local fix inside design 919, and the units are left for 23.D's verdict.
- **The bars.** The strict timing run was skipped: the bar is unmet by hours.

  | Body | Faces deleted / picked | SolidWorks | Units kept | Time here (indicative) | Units |
  |---|---|---|---|---|---|
  | ftc_07_rd #0 | 32 / 101 | 75 | 12 | 4564 s | 360 M |
  | ftc_10_rb #0 | 28 / 94 | 90 | 12 | 6204 s | 446 M |
  | stc_10_ap242-e2 #3044 | 38 / 108 | 104 | 13 | 5672 s | 503 M |
  | ftc_07_ap242-e2 #13541 | 0 / 101 | 68 | 12 | 4259 s | 202 M |

  nist_ftc_07_asme1_rd.stp #0 kept units (least face, faces, cause at):
    01527275 (7) Uncertain f19ffa9e; 02a3b1aa (32) Uncertain f49cf26a; 03e97af8 (3) Uncertain 4c438b27; 03f34111 (7) Uncertain 91c18dc3; 0b3042ff (3) Uncertain 5d8fa7a1; 18dae4b7 (7) Uncertain 7b87a448; 329d5878 (3) Uncertain 7c08e2a4; 3df48ac1 (1) Uncertain 6d97665d; 4ba17bef (1) GapNotHealed 4ba17bef; 5b3cccfa (3) Uncertain 198b85cc; 61997ddf (1) Uncertain 00811440; 6d97665d (1) GapNotHealed 6d97665d
  nist_ftc_10_asme1_rb.stp #0 kept units (least face, faces, cause at):
    03b2bb89 (55) GapNotHealed 03b2bb89; 0cb649b9 (1) Uncertain 679672a6; 1243e143 (1) Uncertain 8d2adb72; 23245417 (1) GapNotHealed 23245417; 37cc83f2 (1) Uncertain ad2e0ac4; 64de7c94 (1) Uncertain a788f7e6; 842065ef (1) Uncertain 92fd47f5; 8d2adb72 (1) Uncertain 6b5f0a1d; 90463484 (1) Uncertain 9b8bbbd0; aa952183 (1) Uncertain c1c6e129; afa615ca (1) Uncertain cdfa357a; db7b779a (1) GapNotHealed db7b779a
  nist_stc_10_asme1_ap242-e2.stp #3044 kept units (least face, faces, cause at):
    05bec1f4 (55) Uncertain fbee4c71; 0aee4cf0 (1) Uncertain 6bd6eae9; 1290492e (1) Uncertain d5c4b387; 2b4e55a9 (1) Uncertain 8d256e01; 3924a21c (1) Uncertain 1196d7c6; 58b9211c (1) Uncertain 64ab9a11; 75e68553 (1) Uncertain 64ab9a11; 92a47293 (4) GapNotHealed 92a47293; 9dc11aeb (1) GapNotHealed 9dc11aeb; aae7ec9e (1) Uncertain 4a1836a5; c5aad21d (1) GapNotHealed c5aad21d; c9c43809 (1) Uncertain 6bd6eae9; f415980d (1) Uncertain 800dec20
  nist_ftc_07_asme1_ap242-e2.stp #13541 kept units (least face, faces, cause at):
    00bfdebd (32) Uncertain 784aeb19; 03889865 (16) GapNotHealed 03889865; 05bc25ef (16) GapNotHealed 05bc25ef; 091cff54 (7) Uncertain 86c6019c; 1e79ff65 (7) Uncertain 97dbbc86; 29b73843 (3) Uncertain cfb33267; 3cb9b231 (3) Uncertain 1803e40f; 49d0545c (7) Uncertain 784aeb19; 4d2ecb9e (3) Uncertain 0360cd1d; 54ee68b0 (3) Uncertain 813cab6f; 5fcc6252 (2) GapNotHealed 5fcc6252; 638ac96d (2) Uncertain d0f156e6

  Every result is one valid solid: `check` clean, no intersection fault the input didn't have, a clean mesh, every kept face under its name, every cause typed (`InvalidTweak`). SolidWorks' counts are unmet on all four, and the 120 s bar too, by hours. The hand tests assert today's counts as a ratchet (the coxswain, 2026-11-23, as `KNOWN_REFUSED` does), with SolidWorks' printed beside them: `SOLIDWORKS_DELETES`, `the_refused_bodies_are_deleted_partially` and `pinned_refused_bodies_are_deleted_partially`.

- **Against main** (cox-worker-4, 2026-11-23, main `908510e7` and the branch run one after the other, release):

  | Check | Result |
  |---|---|
  | No delete changed | Met: `delete_blends` refactored to `pick` changes nothing. The committed `defeature` suite passes as on main. The pinned corpus, with a local deadline of 1,800 s and `dump_unnamed` hashes, has the same 18 bodies defeatured bit for bit and the same 10 refusals: main 3,032.5 s, branch 3,037.6 s. At the committed 120 s deadline, FTC 07 AP242 #13541 runs past it on this box on main too (about 270 s against 36 s on cox-worker-2) |
  | Goldens | Met: ryukei, ryucad, ryusketch, ryumate and ryustep's suites are unmoved; `partial_deletes` is the one new line (`eb2f6ae1a52b7ede`) |
  | Work figures | Met: `tests/work.rs` is main's to the unit; `the_partial_deletes_twin_is_bounded` is new (55,779 units, the same on 1 and 8 threads) |
  | `edit_props` | Met: `seeded_edits_check_clean` is main's seed for seed (40 built, 38 refused). `seeded_partial_deletes_check_clean` is new: 10 built (0 units kept) and 7 refused of its 32 seeds |
  | Suites | Met, on the branch, release: `--lib`; `blend_edits`, `delete_faces`, `retrim` and ryucad's `direct_edits`, each as on main; `blend_props`, `boolean_props`, `general_props`, `heal_props`, `tolerant_boolean_props`, `blends`, `booleans`, `tweaks`, `drafts`, `fuzz_regressions` and ryustep's `checks` pass; workspace clippy and fmt are clean |
  | Fuzzing | Met: `edit`, `boolean`, `tweak` and `intersect` through `fuzz.yml`, three runs (45203213619, 45203230092 and 45203247134). The third's `intersect` job lost its runner during Build, before fuzzing, and its rerun passed. No crash, timeout or OOM |

- **Mutations** (debug: `--lib tweak::blends work::`, `delete_faces`, `section::partial_deletes`, `work`'s twin). Each of these makes a test fail:
  - M1, `units` closing every pick at once;
  - M2, sets never grown whole;
  - M3, the whole path's journal netted;
  - M4 and M5, `touched` always true or always false;
  - M6, a budget stop answering `Err`;
  - M7, `run_keeping` as `run`;
  - M8, a cancel kept as a unit's cause (`a_cancel_during_a_step_answers_cancelled`);
  - M10, the net journal empty;
  - M11, `pick` dropping the size picks;
  - M12, a set whose faces went waiting like a one-unit set (`a_unit_whose_faces_went_with_a_neighbour_is_deleted`);
  - M13, no one-unit-set rule (the golden);
  - M14, a stop leaving kept units their old causes (`a_budget_spent_in_a_unit_keeps_the_rest_with_it`).

  M8 and M14 survived the first tests, and each got the test named. M9, a refused step leaving a partial body, doesn't apply: a step that refuses returns no body.
- **Testing.**
  - `blends::partial`'s tests: `units_partition_the_closed_picks`, `where_every_set_builds_it_is_delete_blends`, `a_budget_that_runs_out_keeps_the_rest`, `a_unit_is_retried_only_after_a_neighbour_changed`, `a_cancel_answers_cancelled`, `a_refused_set_is_tried_unit_by_unit`, `a_unit_whose_faces_went_with_a_neighbour_is_deleted`, `a_cancel_during_a_step_answers_cancelled`, `a_budget_spent_in_a_unit_keeps_the_rest_with_it` and `a_budget_spent_in_a_later_set_keeps_an_earlier_sets_units_with_it` (#1047's review: a refused set's units are untried, so a budget spent on a later set keeps them with it).
  - `work`'s `run_keeping_keeps_the_answer_past_a_budget_only`.
  - `tests/delete_faces.rs`' `a_partial_delete_of_nothing_is_the_body`, `the_partial_deletes_twin_holds_its_bridges_and_a_fillet` and `the_partial_deletes_twin_keeps_its_bridges`.
  - The `partial_deletes` golden section, and `tests/work.rs`' `the_partial_deletes_twin_is_bounded`, at 55,779 units.
  - `edit_props`' `seeded_partial_deletes_check_clean`, release (full.yml): `edit_bytes::partial_case` and `run_partial`, with `edit_case`'s seeds unmoved. The `edit` fuzz target makes a partial delete when its first byte is `0xFE`.
  - ryustep's `the_refused_bodies_lose_what_solidworks_loses` and `pinned_refused_bodies_lose_what_solidworks_loses` are ignored and run by hand (question 1245); `RYUKEI_PARTIAL_ONLY` runs one body.
- **Limits.**
  - The order is greedy: a unit kept might have gone in another order, and the design forbids searching orders.
  - A unit that refuses costs about what its set's refusal did (23.B), so a body's partial delete costs roughly its refused sets plus its refused units, each up to a gap.
  - Where a body's sets refuse alone, as FTC 07's do, no order of units helps: the refusal is the growth's (#652).

## SolidWorks parity: the verdict (decided in ryukei phase 23.D)

Design 919, plan 23.D (phase 6; #652, #658). The owner's direction (2026-11-18) was "go for SW parity and call it good". The bars, from 23.A to 23.D:

| Bar (design 919) | SolidWorks 2026 | Result |
|---|---|---|
| CTC 02 with PMI #295, one operation | deleted, 3 faces | **Unmet** (23.A): the release is asked and built, and the delete still refuses `GapNotHealed`; moved to ryukei 24 |
| One-operation refusals inside 10 s | 0.1–2 s | **Unmet** (23.B, the owner's choice): `GAP` = `1 << 26` keeps main's answers and times, 26.5 to 55.5 s on cox-worker-2 |
| Partial, FTC 07 rd | 75 of 101 faces | **Unmet** (23.C): 32 |
| Partial, FTC 10 rb | 90 of 94 | **Unmet**: 28 |
| Partial, STC 10 #3044 | 104 of 108 | **Unmet**: 38 |
| Partial, FTC 07 AP242 #13541 | 68 of 101 | **Unmet**: 0 |
| Partial results valid | every one valid | **Met**: one valid solid each, every kept face under its name, every cause typed |
| Partial, time inside 120 s | – | **Unmet**: hours on cox-worker-4; the strict run was skipped, since the bar is unmet by hours (the coxswain) |
| No delete changed, goldens, work figures, property suites, fuzzing | – | **Met** in 23.A, 23.B, 23.C and 23.D |
| ryucad's `delete_blend` with `partial` | – | **Met** (23.D; `ryucad-direct-editing.md`) |

- **The reading** (census VIII, #658's issuecomment-7110808604):
  - In every NIST body, every unit kept refuses when grown on its own, as the set holding it does, mostly `Uncertain` near the gap at 10 to 67 M units each.
  - No unit was tried again, because nothing built after a refusal.
  - So the limit is the re-trim's growth on these bodies (#652's family), not the order of deletes. Phases 16 to 23 each moved a failure rather than removing the family.
- **The verdict** (the owner, 2026-11-24, question 1279 on plan 981): **accept this level.** #652 and #658 are closed with the measured shortfall and every kept unit's cause on record. No new stage follows from them. CTC 02 with PMI's one operation continues in ryukei 24, which design 919's verdict doesn't close.

## The closures read (decided in ryukei phase 24.A)

Design 990, plan 24.A (issue #1119). No kernel behaviour changed: this plan measured.

- **Census IX** (cox-worker-2, AMD Ryzen 7 9700X, 2026-11-25, main `4b32eee3f`, release, one thread; #1119's issuecomment-7234610200). NIST CTC 02 with PMI #295's failing set, rung 3 `Retry`:
  - **Room(2)** (121 pins): `Ambiguous` at piece 454 of pinned cylinder `e153cd0e`. Two closures, the whole search done in 44 tries. They disagree on pieces 454 (`e153cd0e`, the pin, inside its old face), 490 (plane `06252748`, grown), 511 (plane `ad25abb3`, grown) and 517 (plane `1294043e`, inside its old face). Closure 0 keeps 490 and 511; closure 1 keeps 454 and 517.
  - **Released** (23.A, 120 pins): `Ambiguous` at piece 491 of working plane `06252748`. Two closures in 30 tries, disagreeing on 491, 513 (`ad25abb3`), 520 (`e153cd0e`, released, inside its old face) and 528 (`1294043e`): the same two shells.
  - The two earlier builds of the rung (no adjust, Room(1)) now fail `RegionTooSmall` at `1294043e` (census VIII read `Clipped`): 22.A's dropped-face guard answers first.
  - **Forced and built:** every closure of either walk gets past the walk and is then refused `ToleranceTooLarge` (2.83e-4 m) at the closed edge `2d33569a` and its vertex `96b48134`. That edge lies between the 450 mm working plane `06252748` and NURBS `f0fefb8d`, 0.24 m from the blends. The re-trim intersects the plane with the NURBS again there and needs four times the input's tolerance (6.9e-5 m, the input's largest). The cause is the same in every closure. With that check skipped (census only), every closure builds 484 faces, one shell, and passes `check` and `check_intersections`, with no mesh fault.
  - **In the part's terms:** the two closures are nearly one solid. Their volumes differ by 5.4e-15 m³ while `e153cd0e` and `ad25abb3` trade 0.97 mm²: a sliver about 6 nm thick, where the grown plane `ad25abb3` runs within tolerance of the cylinder. Closure 0 closes the gap with the two grown planes and trims the cylinder to 16.383 mm². Closure 1 keeps the cylinder as it was (17.351 mm², every digit) and closes with it and plane `1294043e`; `ad25abb3` grows to 30.733 mm² rather than 31.700. Mass's volume bound (1.5e-3 m³, widened by the 2.8e-4 edge) can't tell them apart; face areas can.
- **The walk with the pins whole** (design 990's rule, as a hook): at the Room(2) walk it adds the pin's 2 pieces and closes on closure 1. The build is then refused at `2d33569a` as above, and the delete answers `GapNotHealed` (13.3 s, 25,423,196 units). Past that check it is closure 1's body to the last digit (484 faces, volume 0.047101289087887105 m³).
- **SolidWorks 2026: not taken.** The brief (Delete Face → Delete and Patch on the three blends, with the four faces' areas before and after) went to four sessions, one on seiraiyu1 and three on seiraiyu2. None could reach SolidWorks through the solidworks-mcp and CADapter COM servers. The owner then skipped the reference (2026-11-28: "I don't think this is an issue any more"), and no data file is committed. So parity is shown by validity, not by SolidWorks' solid. If the run is ever made, `e153cd0e`'s area after the delete tells the closures apart (17.3511 mm² in closure 1, 16.3825 mm² in closure 0).
- **What else the rule would move** (14 ambiguous narrowed walks across ryukei's tweak suites, `edit_props`, both corpora and ryucad's `direct_edits`): only CTC 02's two walks have closures at all. Every other `Ambiguous` walk is an edge the seeds over-use, with no closure to choose. Three others lie at pins: the `released_pin` twin (`4c241197`), FTC 10 AP242 #17967 (`4ce243c4`, `a1bfdf45`) and STC 10 #3044 (`672562b3`). Whole pins closes none of them. Applied everywhere, it changes no test, no body's answer and no face count: 7 committed and 18 pinned bodies deleted as on main, `edit_props` 40 of 78.
- **The verdict** (census IX, 2026-11-28, given to the coxswain): **case 2 of design 990, with a local cause after the walk for 24.B.** The whole-pin walk closes on the closure that keeps the pin whole, and that body checks clean once the cap's local cause is set aside. The `ToleranceTooLarge` at `2d33569a` is the same whatever the closure and lies 0.24 m from the gap, so it is not case 3 (Task 9's note). No SolidWorks reference was taken. 24.B lands whole pins on its premise, and it must also build `06252748`'s far loop with `f0fefb8d` within the 1e-4 m cap, or CTC 02 still refuses.
- **The cuts.** `tests/data/nist_ctc_02_closures_room2.arr` and `nist_ctc_02_closures_released.arr`: each walk's arrangement, with its pinned faces (`pins`) and the closures the census read (`closure`), in `nist_ftc_10_slit.arr`'s format.
- **Testing.** `seeds`' `a_cut_carries_its_pins_and_closures` (the reader and `is_closure`, a test-only check by counting), `ctc_02s_room_walk_closes_two_ways_at_its_pin` and `ctc_02s_released_walk_closes_by_two_planes_or_the_cylinder_and_a_third`. All run in debug CI.
- **Limits.** The hooks that listed and forced closures, and skipped the tolerance check, are not committed (`~/census-24a/hooks.patch` on cox-worker-2). The committed code still stops at two closures and lists none. Whole pins alone doesn't make CTC 02 build: 24.B also needs the far loop of `06252748` built within the cap.

## Whole pins (decided in ryukei phase 24.B)

Design 990, plan 24.B (#1119). CTC 02 with PMI #295 still refuses: its last cause is a held seam past the tolerance cap (census X, below), which needs a rule design 990 doesn't have. That rule is with the owner.

- **The rule.** In a narrowed build, a walk still `Ambiguous` after every seed set and the seed retry, and lying at pins (`pins_at`, 23.A's reading), walks once more with every piece of those pins seeded, on each seed set in order (`seeds::walk_whole`). The first walk that closes, or a halt, answers. One that fails again leaves the first failure, and the build asks a release as before. A try that already holds every piece of the pins is skipped without walking. Released faces are working faces and are never held whole, and a released build doesn't run the rule at all: still `Ambiguous`, it refuses as before (design 990, Decision 8; `holds_pins_whole`). A first build has no pins, so the rule never runs there either.
- **Why it holds.** Seeding removes choices and adds none, so the closure is one the walk could have found anyway. Between two closed shells, it keeps the one where a face that touches no change is unchanged.
- **CTC 02 #295's Room(2) walk** (rung 3 `Retry`, 121 pins) now closes with pin `e153cd0e` whole, on census IX's closure 1. The build is then refused `ToleranceTooLarge` at `2d33569a`, and the delete answers `GapNotHealed`, as on main.
- **Census X** (cox-worker-2, 2026-11-28, main `732108e54`, the whole-pin Room(2) build; `~/census-24a/census-x.md`). `2d33569a` is the closed edge where plane `06252748` (working) meets NURBS `f0fefb8d` (pinned), 0.24 m from the blends:
  - It is **tangent** (`classify::tangent` is `Ok(true)`). Both faces are still and both ends stay, so it is **already a held seam** (design 642).
  - `known_seam` meets the pair along it at **2.83e-4**: certifying the edge's curve and pcurves, which `SEAM_SLACK` allows up to 10 × the edge's 6.9e-5, reaches that bound. That is past the 1e-4 cap.
  - Traced fresh, the same pair meets in two tangent stretches at **1e-6**.
  - So plan 24.B's rule A (hold an unheld transversal edge) doesn't apply. By its stop rule, no cap rule landed. The owner was asked (2026-11-28) to choose: trace held seams past the cap once, only where a build is refused (keeps every body's bits); tighten `known_seam`'s certification (moves bits wherever held seams are met); or stop. The answer comes as a new plan or a revision of design 990.
- **Nothing else moves.** On the branch, the 7 committed and 18 pinned bodies delete to main's face counts. Every refusal is main's, linkrods past the deadline as on main. `edit_props` builds 40 of 78, every line as on main. The `released_pin` golden and its 71,126 units are unmoved: every piece of its pin is already a seed, so its walk isn't repeated.
- **No twin** (question 1342). 23.A's `released_pin` candidate leaves whole pins nothing to seed, and no closed-form shape was sought. The rule is covered by `seeds`' unit tests, CTC 02's committed cuts and the pinned corpus.
- **Where it lives.** `seeds::walk_whole` walks with the pins whole. `seeds::retried` runs the seed retry and then whole pins, and `attempt_adjusted`'s `select` calls it after every seed set has failed.
- **No SolidWorks solid.** The owner skipped the reference (2026-11-28) after four sessions couldn't reach SolidWorks through MCP. Design 990's "same solid" bar wasn't judged.
- **Bars** (cox-worker-2, 2026-11-28, main then the branch): every bar but CTC 02's is met. The corpora, refusals, goldens (ryukei, ryustep, ryucad, ryusketch, ryumate), `tests/work.rs` and `edit_props` are as on main; the pinned corpus took 302.2 s on main and 298.1 s on the branch, and no body that builds is more than 10% slower. The fuzz run is `fuzz.yml` run 46121790969.
- **Testing.** `seeds`' `a_walk_ambiguous_at_a_pin_closes_with_the_pin_whole`, `every_piece_of_the_pin_is_seeded`, `a_whole_pin_walk_that_fails_again_answers_nothing`, `no_pin_or_a_pin_already_seeded_is_never_walked_again`, `the_first_try_that_closes_with_the_pin_whole_answers`, `a_halt_in_the_whole_pin_walk_answers`, `ctc_02s_room_walk_closes_with_its_pin_whole` and `ctc_02s_released_walk_has_no_pin_to_hold`, all in debug CI. `the_seed_retry_answers_before_whole_pins` tests `seeds::retried`, which runs the seed retry before whole pins. Six mutations were run: four caught as planned; one first caught by no test (whole pins before the seed retry), which is why the order moved into `retried` and got its test; and one equivalent (dropping the `narrowed` guard, since a first build has no pins).
- **Limits.** CTC 02 with PMI isn't in `PINNED_DEFEATURED`. The bars that need it to build (one operation inside 120 s, the stage's verdict) wait on the owner's choice.

## Held seams certified to the cap (decided in ryukei phase 24.D)

Design 990, plans 24.C and 24.D (#1119).

- **Tracing refused (24.C, census XI).** Built again with CTC 02's held seam `2d33569a` traced instead of held, the table is `Uncertain` at the tangent pair `f0fefb8d`/`06252748`. That is the case held seams were made for (design 642). Nothing landed.
- **What the cap was refusing (census XII).** `known_seam` certifies a held seam's pcurves within `SEAM_SLACK` (10) edge tolerances, and the certificate stops refining once it is inside its target. On CTC 02's far loop that left the NURBS face's pcurve at 2.83e-4 m, though the seam is only 6.9e-6 off that surface. Asked for the cap, the same certificate gives 7.51e-5, and the plane's refitted ellipse gives 8.9e-5.
- **The rule.** A build refused `ToleranceTooLarge` is built once more with the held seams it names certified to the cap (`Seam::capped`; `known::seam_target`, `min(SEAM_SLACK × tolerance, TOLERANCE_CAP)`). The named seams are those whose input edge, or one of its vertices, has the name of a result edge or vertex past `TOLERANCE_CAP` (`held::past_cap_seams`). They stay held. The retry runs once (`capped_retry`), inside the rung's cap. A capped seam the certificate can't bring in is withheld, and its pair is traced. A build that passes the cap never sees the rule, so every body that builds today keeps its bits.
- **Census XIII** (cox-worker-2, 2026-11-28, the branch at merge base `c134d20ca`; `~/census-24a/census-xiii.md`): the retry fires twice in all, both times for CTC 02 with PMI #295 and capping `2d33569a`. It fires nowhere else: not in `ryukei --lib tweak::`, retrim, delete_faces, blend_edits, tweaks, drafts, work, `edit_props`, ryucad's `direct_edits`, or the committed and pinned corpora.
- **CTC 02 with PMI #295** deletes its three blends as one operation: 487 faces to 484, `check` and `check_intersections` clean, mesh faults 0, one shell. Its volume is 0.04710128908788878 ± 1.0e-4 m³, and `2d33569a` and `96b48134` are at 7.51e-5. It took 15.34 s and 30,261,145 units on cox-worker-2, one thread. SolidWorks 2026 takes 0.30 s on seiraiyu1 (2026-11-18); its solid wasn't taken for comparison. CTC 02 #295 is in `PINNED_DEFEATURED`.
  - **Why 15 s.** Re-trim 2 climbs rungs 0 to 3, failing as main does before it refuses, and only rung 3's Room(2) build is refused at the cap; its capped retry builds (3.96 s). Re-trim 3's first build is refused at the cap and its retry builds (0.18 s). Capping every held seam from the start takes 0.70 s and gives the same body, but that is beyond design 990 and wasn't measured against the hard bar.
- **Bars** (cox-worker-2, 2026-11-28, main then the branch): every bar is met. The committed corpus's lines are main's (7 defeatured, 2 refused). The pinned corpus differs from main in one line, CTC 02 #295: 19 defeatured and 8 refused against main's 18 and 9, with linkrods past the deadline on both (428.0 s on the branch, 429.6 s on main). Apart from CTC 02, no body is more than 4% slower, which is noise. `tests/work.rs`'s units and `edit_props`' lines (40 of 78 built) are main's. The goldens (ryukei, ryustep, ryucad, ryusketch, ryumate) pass, and none moved. The fuzz run is `fuzz.yml` run 46217682340 (edit, boolean, tweak, intersect).
- **Testing.** `known::tests`' `a_seam_certified_to_the_cap_is_within_it_or_withheld` and `a_seam_within_the_cap_is_certified_as_before`; `retrim::tests`' `the_held_seams_past_the_cap_are_named_by_the_result`, `the_cap_retries_once_and_only_with_seams_to_cap` and `ctc_02s_far_loop_is_past_the_cap_held_and_within_it_capped` (release only; the cut `tests/data/nist_ctc_02_far_loop_{input,work}.body`); the pinned corpus. Seven mutations were run: six were caught (`seam_target` capping always or never, the retry repeating, `past_cap_seams` naming every seam or comparing `>= 0`, `WorkBody::seams` capping every held seam), and one is equivalent by construction (the retry before the cap's check: `past_cap_seams` is empty unless the cap refuses).
- **The retry's hand-off tested (ryukei 27.A, #1186).** None of those tests ran a build whose retry must hand its seams over, and since 25.B CTC 02 with PMI #295 builds through the ambiguous retry, so 24.D's retry ran for no known body and nothing caught a retry that handed over no seam. `retrim::tests`' `the_caps_retry_builds_with_its_seams_capped` does, under CI's profile in about 3 s. Its twin (`loose_rod`) is the bent rod with its far cap moved 0.2 out and the seam where that end's cylinder leaves the bend at a tolerance of 5e-5: the seam is held at the frontier, the pair's first trace fails (the cylinder and the bend aren't coaxial; a boss and its rim fillet are, and their analytic trace never reaches the seam's certificate), each pcurve is certified within 1.807e-4 against the slack and 4.518e-5 against the cap, and the build answers within the cap through the retry. The two builds spend 1,066,882 units; the test gives them `1 << 22`, so a retry that never caps its seam stops and fails. The committed far-loop cut is two faces, not a solid, so no build runs on it.
  - Mutations, each one change in `retrim/mod.rs`: 24.D's retry handing over an empty set (the test fails once its room is spent, about 11 s); `WorkBody::seams` given an empty set (`ToleranceTooLarge`, 1.807e-4); `capped_retry` never retrying (this test and both retry-decision tests fail).
  - Not caught, and why: the ambiguous retry handing over an empty set. No walk fails `Ambiguous` at a seam met past the cap on any body a unit test can build (25.B: 143 ambiguous walks, CTC 02's alone). Its guard stays ryustep's pinned `defeature` (`pinned_bodies_defeature`, `--ignored`, the fetched corpus), which `full.yml` runs before a release. A retry capping every held seam is the same build on the twin, whose one held seam is the one past the cap.
- **Follow-up** (#1176). A capped retry also for a walk `HealAmbiguous` at a held seam's face would let re-trim 2 build at rung 0. It needs a design revision and a measure against the hard bar.
- **Stage 24's verdict** (2026-11-28): CTC 02 with PMI deletes its three blends as one operation, as SolidWorks 2026 deletes them, in 15 s against SolidWorks' 0.30 s, and every body that built before keeps its bits. Stage 24's goal is met. The time is #1176's to cut.

## The keys read (decided in ryukei phase 25.A)

Design 1170, plan 25.A (issue #1255). No kernel behaviour changed: this plan measured.

- **Key independence.** An operation is key-independent when, for any two keys A and B, `op(body.renamed(A→B), B)` is `op(body, A).renamed(A→B)` bit for bit, refusal and journal included. `ryukei_testkit::rekeyed` tests it. A case is a function of one key, `Fn(OpKey) -> Result<(Body, Journal), Error>`. `recorded` runs it on a pool of one thread under `name::record::recording`, from a scoped thread. `sweep` runs it under each of `keys(n)` and compares each result with the first key's after renaming. The verdicts are `Same`, `Body { names_alike, unnamed_alike }`, `Outcome`, and `Stopped`, which is a cancel and isn't counted.
- **What the renaming had to learn.** `Derivations::rekey` keeps a name's parents in recorded order, but the kernel sorts many parent lists by value: a primitive's edge takes its faces as a `BTreeSet<Name>`, and a boolean's piece takes `[face, cutters sorted.., ordinal]`. Under another key those sort otherwise. So `rekeyed::Renaming` derives such a name from its parents as recorded and, failing that, with each ascending stretch sorted, and keeps whichever the first key's run made. Journals compare as sets of events, a split's children as a set: the kernel reports events in name order, and `Journal::renamed` doesn't sort a split's children again. A refusal's lists of names compare as sets, because a loft names its pair of faces in name order. Without these, the census read booleans, blends, tweaks and lofts as keyed, every one with the same body unnamed.
- **`KEYED`** in `tests/key_props.rs` lists `heal` and `heal-seeded`. The healer lays every vertex, edge and face out in name order (`heal/build.rs`, `Order::new`) and orients from the least-named face (`heal/orient.rs`), so two keys give the same entities in another order or sense. A family in the list must still have a case that differs, and one not in it must have none. The list only shrinks: 25.C's neutral keys take the heals out.
- **Census XIV** (cox-worker-2, AMD Ryzen 7 9700X, 2026-12-03, main `fa0b224dc`, release, one thread; #1255's issuecomment-7392592996):
  - **CTC 02 with PMI #295.** ryucad's two part IDs heal it to the same entities in another order: 2,154 of 2,157 at another index, and nothing moved, turned or re-curved. Under eight keys every heal orders it otherwise. On one healed body the delete's outcome follows that order, not the names. The ctc02 heal builds 484 faces under either part's names, and the nist heal refuses `HealAmbiguous` under either. The first build that parts is set 2's rung 3 capped first build, which stops `Uncertain` at another pair. The narrowed retry then finds room or a released pin. The names separately order the delete's sets: 30.3 M against 59.9 M units on one body.
  - **Families** (8 keys, 64 seeds). Heals: 3 of 5 seamed primitives and 36 of 49 seeded, order and sense only. Sheets: 5 of 43, through the healer. Sheet metal: 59 of 64, with last-bit geometry (vertices ~1e-18 m apart), senses, a few names the renaming can't follow, and which entity a refusal names (`sheet_metal/recognize.rs` takes a fixed flange's least-named bend). Primitives, booleans, blends, deletes, tweaks, sweeps, sweeps along paths, lofts, offsets and shells: none. No family flips an outcome with its key.
  - **Outcome flips today**, 8 keys, read and heal under the key, delete under a key made from it: 2 of 37 bodies. CTC 02 AP203 #295 builds under 5 keys, and FTC 08 AP242 #1711 under 7. Seven bodies refused on main refuse with different causes, or run past the deadline. `edit_props`' 78 and 17 partial seeds never flip: 40 and 10 build under every key.
  - **Neutral keys, as a hook.** As designed (heal and re-trim under neutral keys, results renamed back), every `key_props` family is key-independent. But CTC 02 still flips, because `tweak/delete/mod.rs` grows a delete's sets "in order of its least name", outside both wraps. With that order taken from slots too, every body and seed answers alike under every key, bit for bit in units. But CTC 02 #295 and FTC 08 AP242 #1711 then refuse under every key: they built on main only by the luck of the order. FTC 08's hard set is grown last instead of second. Growing a set that refused after others grew first, and starting the delete again once, makes both build as on main, with everything else as on main. Refused bodies then spend up to twice their units (STC 10, 48.9 M). Under the hook 16 of ryukei's golden sections and 4 of ryustep's move, and `heal_props`' fixed point fails for 1 of 384 seeds. No ratchet changes outcome.
  - **Recording.** On eight threads a thread-local recording missed no name: 61 heals, and every re-trim of CTC 02 and of the seeds. The kernel derives names on the calling thread. A process-wide sink cost nothing measurable on CTC 02 and +0.9% on the seeds, under the design's 2%.
- **The verdict: B.** Neutral keys settle it, with one local cause for 25.C: a delete's set order (`tweak/delete/mod.rs`), which must be inside the neutral naming. The retry rule that keeps CTC 02 and FTC 08 AP242 building isn't decided here. It goes to 25.C's plan as a question, with its cost (up to twice the units on refused bodies) and the golden sections it moves. 25.C's wrap must name a re-trim's input from the body's name index by slot, since a live walk misses named entities. It must pass through names it doesn't know (`Body::renamed` renames recipes too), and keep `heal_props`' fixed point or restate it. For 25.B: under the hook CTC 02 builds only at rung 3, never at rung 0.
- **Testing.** `key_props`: `the_instrument_tells_a_keyed_case`, `a_refusal_is_the_same_under_any_key`, `primitives_are_key_independent` and `heals_of_seamed_primitives_are_key_independent_or_listed` in debug CI. `operations_are_key_independent` covers seeded heals, booleans, blends, deletes and tweaks under eight keys. It is release only (199 s on cox-worker-2) and has its own `full.yml` step. `rekeyed`'s `lists_of_names_compare_as_sets` is a unit test.
- **Limits.** Sweeps, lofts, offsets, sheets and sheet metal build under keys fixed inside their builders, so the committed test doesn't sweep them; the census did, with a scratch key override. Errors compare by `Debug` text with names renamed and lists of names as sets. The hooks (the build trace, neutral keys, the slot order and retry, the sink) are not committed: `~/census-25a/hooks.patch` on cox-worker-2.

## Held seams at an ambiguous face (decided in ryukei phase 25.B)

Design 1170, plan 25.B (#1176).

- **The rule.** 24.D's capped retry gets a second trigger. A build whose walk fails `Ambiguous` (after its seed sets, the seed retry and, in a narrowed build, the whole-pin walk), where the table met held seams past `TOLERANCE_CAP`, is built once more with those seams certified to the cap. This happens before any room or release is asked.
  - *The seams*: the pairs whose stretches the table met past the cap, where one face is the failing piece's own face or a face its arcs bound or lie in (`seams_past_cap_at`), mapped to held input edges (`held::seams_of_pairs`). A stretch's tolerance is what its seam's pcurves were certified within, where that is more than the edge's own (`known::branch`).
  - *Once*: only from a build that capped nothing (`ambiguous_retry`, over `capped_retry`), so a capped build never retries again, by either trigger.
  - *Kept only if it builds* (`built`): otherwise the first build's failure and its asks stand, as if the retry hadn't run. Its units stay spent, inside the rung's cap.
- **Why it holds.** Capping certifies the same held seams tighter, as 24.D does. A build that closes never reaches the rule, and a retry that doesn't build changes nothing but units.
- **CTC 02 with PMI #295.** Its second re-trim's rung 0 first build walks `Ambiguous` where held seam `2d33569a` was met at 2.83e-4. Built again with it capped, it closes. The delete builds 484 faces with 24.D's volume (0.04710128908788878 m³ within mass's bound) at rung 0. It takes 547,723 to 566,297 units and 0.79 to 0.87 s on cox-worker-2, one thread, under the tests' key and census XIV's eight. On main it took 30,261,145 units and 15.29 s at rung 3, and refused under three of the eight keys. Through ryucad, #1255's two part IDs both pass `check`, in 2.8 and 2.9 s (main: `ctc02` 22 s, `nist_ctc_02_asme1` refused `heal_ambiguous` after 52 s). Whether the two bodies are the same after renaming is 25.C's.
- **Where it fires** (cox-worker-2, 2026-12-03, release). 143 walks failed `Ambiguous` across ryukei's tweak suites, `retrim`, `delete_faces`, `blend_edits`, `tweaks`, `drafts`, `work`, `edit_props`, both corpora and ryucad's `direct_edits`. Only CTC 02 #295's met a held seam past the cap. The rule retried once in all, and that retry built. No other body changes.
- **Bars** (cox-worker-2 quiet, main `f69288966` then the branch, alternated, one thread, release, `RYUKEI_BARS=1`):
  - The committed corpus is as main: 7 defeatured, 2 refused, 97.9 s against 98.4 s.
  - The pinned corpus is as main: 19 defeatured, 9 refused, 379.2 s against 395.6 s. CTC 02's line went from 16.13 s to 1.62 s, recognition included.
  - `edit_props` builds 40 of 78 with every refusal line as main's, and `work` is unchanged.
  - Body for body, nothing is slower beyond noise: the largest change is CTC 05 AP203, 2.51 to 2.61 s.
  - The ryukei, ryustep, ryucad, ryusketch and ryumate goldens didn't move.
  - Fuzzing: `fuzz.yml` run 47228718813 (`edit` and `tweak`, the workflow's 10 minutes each).
- **Testing.** In debug CI, `retrim::tests`' `an_ambiguous_walk_retries_once_with_its_seams_past_the_cap`, `only_a_retry_that_builds_answers`, `the_pairs_met_past_the_cap_at_a_piece_are_named` and `the_held_seams_of_named_pairs_are_named`. In ryustep's `defeature`, `ctc_02_with_pmi_deletes_at_its_first_rung`, which is ignored: it needs `scripts/fetch-corpus.sh` and runs with `--ignored`. Eight mutations were run and all were caught. Two of them (the retry only after room, and the trigger removed) are caught only by that ignored corpus test. `rekeyed`'s `a_refusals_names_are_renamed` answers #1338's review.
- **Limits.** The rule fires only where the table met a held seam past the cap at the ambiguous piece. Under neutral keys (25.C) it is unchanged.

## Neutral keys (decided in ryukei phase 25.C)

Design 1170, plan 25.C (#1255).

- **The rule.** Heals and re-trims are key-independent: `heal_with`, `retrim_with` and `retrim_gap` run under the kernel's constant keys `ryukei.heal.neutral.1` and `ryukei.retrim.neutral.1` (`name::neutral::heal_key`, `retrim_key`), on input names that depend only on the body, and their results are named again as the caller's key names them (`name::neutral::wrapped`). Nothing inside the healer or the re-trim changed its rule: every "least-named" stays, and reads neutral names.
  - *Input names by slot.* `index_names` names every entity of the body's name index (`body.names`) by its kind and slot, so a re-trim's input with named entities a live walk misses is covered. A heal's input has no names. Names the map doesn't know (a recipe's) pass through.
  - *Names back.* The neutral run is recorded (`name::record::recording`). A kept name goes back to what it was; a made name is derived again under the caller's key from its recorded parents (`Back`, over `Derivations::rekey`). A name the result holds that is neither kept nor recorded is `Error::Topology(Inconsistent)`, a kernel fault, never a fallback. A refusal's names are renamed back too (`Error::renamed`, `TweakError`, `HealError`), and `HealReport::renamed` sorts every list it renames.
  - *Sorted parents noted.* A site that sorts its parents by value, or a stretch of them, says so: `Name::derive_sorted` / `Body::derive_name_sorted`. The recording keeps the stretch (`Derived::sorted`) and `rekey` sorts it again after renaming, so a name derived again is the one main gives (the hash is unchanged). The sites: `boolean/names.rs` (a piece's cutters, a cut's cutters, merged faces, merged edges, intersection vertices) and `tweak/retrim/names.rs` (an `EditRole::Edge`'s two faces, an `EditRole::Vertex`'s edges). `boolean/flat.rs` sorts `FaceId`s, not names, and needs nothing.
  - *Recording follows the work.* `Meter::par_map` records each task where it runs while its caller records, and merges what they saw on the caller's thread in task order (`record::active`, `merge`). The kernel otherwise derives names on the calling thread.
  - *A delete's set order.* `delete_faces_in` and the partial delete grow their sets in order of each set's least face slot, not its least name, which followed the key (census XIV; the one place a name decided something outside the two wraps). A set refused after others grew is grown first and the delete started again, once (`grow_in_order`; question 1645): CTC 02 with PMI #295 and FTC 08 AP242 #1711 built on main only by the luck of the name order, and refuse without it.
- **Why names are kept.** Design 1170 sketched the wrap without the sorted parents. Re-deriving a name whose site sorted its parents by value sorted them under the neutral key's names: 19 of 21 built deletes then had other names than main's. With the sites noted, every healed body and all but two built deletes keep main's names (below), and saved references don't move.
- **`KEYED`** in `tests/key_props.rs` is empty: heals and seeded heals are key-independent.
- **Figures** (cox-worker-2, AMD Ryzen 7 9700X, 2026-12-04, release, one thread):
  - *Goldens.* Exactly the 16 sections named before the work moved (question 1625): ryukei's `heal`, `general_booleans`, `self_union`, `flat_pieces`, `tolerant_booleans`, `tolerant_blends` (their inputs healed under the neutral key), `released_pin` (its re-trim's ties broken under the neutral key), `slit_seeds` (its two sets grown in slot order, not least-name order), `partial_deletes` (both: the partial delete's sets in slot order and its re-trims' ties under the neutral key); ryustep's `read`, `sheets`, `write_m`, `write_mm` (bodies read are healed); ryucad's `imports`, `formats` and `partial_blend_delete` (an import healed under the neutral key; the last is the partial twin through STEP). Each was traced by undoing the four changes (the heal wrap, the re-trim wrap, the slot order at both its sites, the retry) in all 16 combinations and finding main's hash again: the heal wrap alone gives back the six healed ryukei sections, ryustep's four and ryucad's three (`partial_blend_delete`'s `44fd278ee4eb2850` included); the re-trim wrap alone `released_pin`; the slot order alone `slit_seeds` (`e39ace0cc6882684`, `delete_faces_in`'s site); `partial_deletes` takes both the re-trim wrap and the slot order (the partial delete's own site), and neither alone gives it back. The retry moves none, and with all four undone every section is main's. `retrim`'s `the_released_pin_twin_asks_its_start_plane_released` still refuses `HealAmbiguous`, at the slot's +y wall, at 71,236 units.
  - *`heal_props`.* Its fixed point is restated: a second heal orders its entities by its own input's names, so a fixed point is the same faces, edges and vertices (geometry and senses bit for bit), tolerances and names in any order. Seed 339 (`boolean`) keeps its geometry, tolerances and counts bit for bit but renames two names, `8ee5209e22c5ea6d702fd65e04f3a8a0`, `f6d91d230c933d49d0f0d93abd058273` to `5677c8b08bfee428765b7373425cb406`, `99a3409f18fe6ebeeb127c49fc904fbb`, listed in `KNOWN_RENAMED` with that string (question 1649); the test fails if the names come back.
  - *ryucad.* No committed corpus file's import sews (every import's `heal.sewn` is 0), so `an_import_under_two_part_ids_deletes_its_blends_to_one_body` uses FTC 06 rd (144 faces, the delete builds 141): the healer's name order alone made main's two part IDs give two bodies, and the test fails on main. The cache needs no stamp: a release's `build_identity` holds its commit (Decision 9). The committed corpus's manifest is unchanged.
  - *CTC 02 with PMI #295*, `ctc_02_with_pmi_deletes_at_its_first_rung`: healed and deleted under 11 keys (`OpKey(7)`, `rekeyed::keys(8)` and ryucad's two part IDs), one body after renaming, 484 faces, 547,475 units each. The test deletes under the heal's own key, because `rekeyed::Renaming` follows only one level of key derivation: a delete key made from the heal key's bytes failed on keys, not on the kernel.
  - *Bars* (main `82899ffb5` and the branch alternated, release, `RYUKEI_BARS=1`, release-11 paused).
    - *Key independence.* Under 8 keys (scratch census tests, one thread) every committed and pinned body answers alike, units bit for bit: 28 pinned bodies, 19 building, CTC 02 AP203 #295 at 547,475 units and FTC 08 AP242 #1711 at 13,474,477 under each (on main they built under 5 and 7 of the 8). Only FTC 07 rd and linkrods differ, cancelled at the deadline under every key. All 78 `edit_props` seeds and 17 partial seeds answer alike, 40 and 10 building as on main. `key_props` reads 0 keyed cases in every family.
    - *Names.* Every pinned body healed under `OpKey(7)` and deleted under `OpKey(0x13d)`: all 36 heals and every built delete with main's names, but the two exceptions below.
    - *The committed corpus*: 98 s on main, 165 s here. 7 defeatured, as main. FTC 07 rd, which refused `Uncertain` in 54.6 s on main, now runs past the 120 s deadline, so under `RYUKEI_BARS` the defeature test fails (1 refused, 1 past the deadline) and passes without it (Decision 7, the parent's choice; 25.D's plan makes it pass again). Every other body as main within noise.
    - *The pinned corpus*: 382.0 s on main, 619.7 s here. 19 defeatured at main's face counts; FTC 08 AP242 2.17 to 5.31 s (the retry, question 1645) and STC 08 AP242 2.34 to 2.95 s (+26%, its sets in slot order) slower. FTC 07 rd and linkrods (refused in 54.4 and 94.6 s on main) run past the deadline. Refusals that retry take up to 2.3 times main's time (FTC 10 AP242 42.4 to 98.9 s, STC 07 AP242 54.6 to 102.0 s, STC 10 AP242 31.2 to 62.8 s), and three of them refuse at another face or with another cause. FTC 07 AP242 is faster, 33.0 to 26.3 s.
    - *`edit_props`, `work`, `heal_props`*: 268 s on main, 271 s here, every seed's line as main's. `work`'s twins move with their goldens: the partial-delete twin 55,779 to 83,085 units, the slit-seeds twin 569,404 to 226,391, the released-pin twin 71,126 to 71,236. Recording charges nothing.
- **The names bar's two exceptions.** STC 08 AP242 #1781: 5 names, its sets grown in slot order, a tie the key broke now broken by the body (question 1648). FTC 08 AP242 #1711: 15 of its 1,090 names (7 edges, 8 vertices, no faces), rebuilt by the retry with its sets in another order (question 1650). Any other healed body or built delete whose names change is a fault.
- **Answers.** Question 1645 (the retry): yes, refusals that retry may spend up to about 3x their units until 25.D's caps. 1646 (sorted stretches noted): yes. 1648 and 1650: the two exceptions above. 1649: restate the fixed point; seed 339 in `KNOWN_RENAMED`.
- **Testing.** Unit tests: `name::neutral`'s `index_names_are_distinct_and_by_slot` and `the_wrap_names_its_result_as_the_callers_key`; `name::record`'s `a_sorted_stretch_is_sorted_again_under_the_other_key`; `boolean`'s `a_booleans_names_derived_again_are_the_other_keys`; `work`'s `a_parallel_maps_names_are_recorded_for_its_caller` (1, 2 and 8 threads); `error`'s `a_refusals_names_are_renamed`; `heal::tests::names_derived_again_under_another_key_are_that_keys`; `retrim::tests`' `a_retrim_under_two_keys_is_one_body_after_renaming` (a raised block: it passes without the wrap too, since nothing there breaks a tie by name, and is kept as the property's twin). `key_props` in release; ryucad's `an_import_under_two_part_ids_deletes_its_blends_to_one_body`; ryustep's ignored `ctc_02_with_pmi_deletes_at_its_first_rung` (after `scripts/fetch-corpus.sh`). Ten mutations were run; all ten are caught in debug CI. A piece's cutters back to plain `derive` passed the first version of `a_booleans_names_derived_again_are_the_other_keys`, whose inputs had fixed names and split no face; it now subtracts two crossing slots from a plate whose names, and the tools', are derived under keys made from the boolean's, and catches it. The re-trims unwrapped (`retrim_with` and `retrim_gap` calling `retrim_within` directly) passes `ryukei --lib`, `key_props`, ryucad's two part IDs and CTC 02's 11 keys, but fails `ryukei --test determinism` (`partial_deletes`, `released_pin`) and `tests/retrim.rs`' `the_released_pin_twin_asks_its_start_plane_released` (its refusal names another face, at 71,126 units): the twins' re-trims break ties by name (#1352's review). Fuzzing: 30 minutes a target on cox-worker-2 under `fuzz.yml`'s flags, from the committed corpora, with no crash, timeout or out-of-memory (`edit` 18,398 runs, `tweak` 28,443, `heal` 12,379, `step` 587,477, `boolean` 1,534, `intersect` 8,970), and `fuzz.yml` run 47317809864 (the same six targets, the workflow's 10 minutes each), green.
- **Limits.** Only heals and re-trims are wrapped. Sweeps, lofts, offsets, sheets and sheet metal still build under keys fixed inside their builders, as 25.A left them, and sheet metal's recognition still differs in the last bit with its key. FTC 07 rd #7830 and linkrods #11, known refusals that refused inside 120 s under the tests' keys on main, now run past the deadline; both are in `KNOWN_REFUSED` and the pinned refused lists, whose tallies count a cancel as the known outcome. Their speed is 25.D's, and so is the `RYUKEI_BARS` defeature run's green.

## Fast refusals (decided in ryukei phase 25.D)

Design 1170, plan 25.D (#1261). The rules are in `kernel-work.md`'s "Fast refusals": `Scope::Meet` at `1 << 23`, honest NURBS bound charges, `GAP` at `1 << 25`, and no ladder memory.

- **The refusals before and after** (cox-worker-2, AMD Ryzen 7 9700X, 2026-12-05, release, one thread, deadline lifted; main `bb57a0689` against the branch; units exact):

| Body | Main | Branch |
|---|---|---|
| FTC 07 rd #7830 | 57,153,806 units, 185.7 s | 33,555,905, 91.9 s, `Uncertain` |
| linkrods #11 | 33,624,904, 722.8 s | 33,622,837, 132.6 s, `ExtensionUnsupported` |
| STC 07 AP242 e3 #11020 | 33,556,792, 103.5 s | 33,556,396, 98.8 s, `Uncertain` at another face |
| FTC 10 AP242 #17967 | 47,441,520, 99.5 s | 47,459,790, 101.5 s, `GapNotHealed` |
| STC 10 AP242 #3044 | 48,851,399, 62.4 s | 49,386,773, 63.5 s, `GapNotHealed` |
| FTC 07 AP242 #13541 | 29,470,307, 26.3 s | 29,475,698, 27.3 s, `Uncertain` |
| FTC 10 rb #6468 | 16,741,401, 27.3 s | 16,748,871, 26.9 s, `HealAmbiguous` |
| FTC 09 AP242 #6016 | 11,714,383, 20.6 s | 11,714,383, 20.4 s, `GapNotHealed` |
| FTC 11 AP242 #466 | 134,703, 2.0 s | 134,703, 1.9 s, `Uncertain` |

- **The bars** (`RYUKEI_BARS=1`, main and the branch alternated):
  - The committed defeature run passes again: FTC 07 rd refuses in 92.0 s; 7 defeatured, 2 refused, none past the deadline. On main it failed with FTC 07 rd past the deadline.
  - The pinned corpus: 19 defeatured at their face counts, every body that deletes within 10% of main, 620.5 s against 590.3 s. Linkrods is still past the 120 s deadline.
  - `edit_props` builds 40 of 78 and its partial seeds 10 of 17, every line as main's.
  - No golden moved. Of `tests/work.rs`' figures only the bent rod's delete moved (9,871,290 to 8,652,978).
- **Design 919's bars stay unmet** (question 1664: recorded on #1261, which stays open for a later stage). The 10 s bar for the four one-operation refusals: FTC 07 rd 91.9 s, FTC 10 rb 26.9 s, STC 10 63.5 s, FTC 07 AP242 27.3 s. The 60 s bar for every corpus refusal: FTC 07 rd, FTC 10 AP242, STC 07 AP242 e3 (about 110 s per body from ryucad), STC 10 AP242 and linkrods are over it. What is left (census XV):
  - held pairs that never certify (FTC 07 rd's torus/cylinder pairs, linkrods' NURBS/plane pair);
  - narrowed rebuilds that meet the same pairs again;
  - several sets, each under its own gap (FTC 10 AP242, STC 10 AP242).

  No cap at the kernel's own rules separates any of them from building work.
- **STC 08 AP242 #1781** deletes in 2.84 s on main and on the branch. That is 25.C's +26% (2.34 s before 25.C: its sets grow in slot order, question 1648), recorded here as a finding; 25.D neither adds to it nor removes it.
- **Testing.** See `kernel-work.md`. Fuzzing: 30 minutes a target on cox-worker-2 under `fuzz.yml`'s flags, from the committed corpora, with no crash, timeout or out-of-memory (`edit` 15,849 runs, `tweak` 13,309, `heal` 11,780, `step` 460,689, `boolean` 1,707, `intersect` 9,084), and `fuzz.yml` run 47503431438 (the same six targets, 10 minutes each), green.
- **Limits.** The re-trim still rebuilds narrowed faces from the start after each ask, meeting pairs it met before. A later stage takes this.

## The gap by its rule (decided in ryukei phase 26.A)

Design 1213, plan 26.A (#1261). The caps are in `kernel-work.md` under the same heading.

- **Smooth seams withheld are not traced whole.** A held pair is traced under `SEAM_TRACE_FIRST`, then met along its seams (`known_seam`), then traced whole (plan 18.C). Where every seam of the pair is tangent all along (`classify::tangent` is `Ok(true)` for its edge) and the meeting along them is withheld, the pair answers `Uncertain` at once. The faces then cross through a curve of tangency, which a trace can't certify, and the first step has already run that trace.
  - `held::held_class` answers `Some(true)` all along, `Some(false)` in places or at an unsettled bend, `None` for an edge that isn't held; `Held::smooth` and `intersect::known::Seam::smooth` carry it, and `boolean::table::build_capped` reads it. `held_tangent` is the tests' only.
  - A pair with any seam tangent only in places or unsettled keeps its whole trace under `Scope::Meet`: FTC 07 AP242's three cylinder/NURBS pairs certify there.
  - The pair answered `Uncertain` before, at `Scope::Meet` or the rung's cap, so `settle` builds the rung narrowed as it did, and no body that builds changes. Census XVI found no such pair certifying at the third step in any build (181 pairs, 117.9 M units).
- **The refusals before and after** (cox-worker-2, AMD Ryzen 7 9700X, 2026-12-06, release, `RYUKEI_BARS=1`, one thread a delete, main `72c353c79` and the branch alternated, one-minute load 0.43 to 1.46):

| Body | Main | Branch |
|---|---|---|
| FTC 07 rd #7830 | 92.9 s, `Uncertain` | 10.32 s, `Uncertain` |
| FTC 10 rb #6468 | 27.0 s, `HealAmbiguous` | 7.41 s, `HealAmbiguous` |
| STC 10 AP242 #3044 | 64.1 s, `GapNotHealed` | 8.51 s, `HealAmbiguous` |
| FTC 07 AP242 #13541 | 26.5 s, `Uncertain` | 4.53 s, `Uncertain` at another face |
| FTC 10 AP242 #17967 | 100.2 s, `GapNotHealed` | 14.52 s, `HealAmbiguous` |
| STC 07 AP242 e3 #11020 | 98.9 s, `Uncertain` | 4.73 s, `Uncertain` |
| FTC 09 AP242 #6016 | 20.7 s, `GapNotHealed` | 13.51 s, `GapNotHealed` |
| linkrods #11 | past the 120 s deadline | 24.51 s, `Uncertain` |
| FTC 11 AP242 #466 | 2.0 s, `Uncertain` | 2.0 s, `Uncertain` |

- **The bars.**
  - Every corpus refusal inside 60 s: met.
  - The four one-operation refusals inside 10 s: met for FTC 10 rb, STC 10 #3044 and FTC 07 AP242 #13541; **unmet for FTC 07 rd, 10.32 s** (the same on a second run in the other order; 10.7 s from ryucad). Its ladder stops at the gap; its narrowed build's working faces and held pairs cost more than a microsecond a unit. Plan 26.B charges them honestly (question 1678).
  - Nothing that builds refuses: the 7 committed and 19 pinned bodies defeature with every line as main's, and `edit_props` and its partial seeds are main's line for line. No body that builds is more than 5% from main's time.
  - No golden moved. Of `tests/work.rs`' figures only the bent rod's delete moved, 8,652,978 to 437,572 units.
  - `RYUKEI_BARS=1` defeature: committed 54 s (157 s on main) and pinned 170 s (637 s on main), none past the deadline.
- **Refusals may name another cause.** A ladder past its gap answers its last finished rung's cause (plan 23.B), so with a smaller gap STC 10 AP242 and FTC 10 AP242 now refuse `HealAmbiguous` where they refused `GapNotHealed`, and FTC 07 AP242 names another face. `PINNED_REFUSED` and `KNOWN_REFUSED` ask only for a typed refusal.
- **Testing.** `held`'s `a_held_edges_class_says_whether_it_is_smooth` (the bent rod's edges against `classify::tangent`), `an_uncertain_bend_is_held_and_a_transversal_edge_is_not` (FTC 07's partly smooth ellipse: held, not smooth) and `stc_07s_uncertain_bend_is_held` (an unsettled bend: held, not smooth); `body`'s `kept_faces_tangent_along_a_round_record_their_seams` (a seam carries its edge's class); `retrim::tests`' `ftc_07s_smooth_seam_withheld_is_not_traced_whole` (FTC 07's committed torus/cylinder cut: under `1 << 18` units smooth, past `1 << 20` marked not smooth or with a second seam that isn't; release only); `BENT_ROD_DELETED_HASH` unmoved.
- **Mutations**, eight, all caught: `held_class` calling a partly smooth edge smooth (`an_uncertain_bend_is_held_and_a_transversal_edge_is_not`, on FTC 07's partly smooth cut; the review of 26.A found that with only that arm changed nothing caught it, since `stc_07s_uncertain_bend_is_held`'s edge is an unsettled bend), or an unsettled bend smooth (`stc_07s_uncertain_bend_is_held`); `held` never smooth, or `WorkBody::seams` not carrying it (`kept_faces_tangent_along_a_round_record_their_seams`, `a_stopped_delete_is_bounded`); no held pair traced whole, and `any` seam smooth for `all` (`ftc_07s_smooth_seam_withheld_is_not_traced_whole`, whose pair of one smooth and one not-smooth seam was added when the first run found nothing catching the second); `GAP` at `1 << 25` or `1 << 20` (`a_gap_is_a_scope_its_rungs_share`).
- **Limits.** Unheld pairs that never certify (FTC 10's cylinder/torus pairs, FTC 07 AP242's cylinder/NURBS pairs) and a refused set's second ladder (plan 25.C) are bounded by the gap, not removed. A build's working faces still cost 8 to 20 µs a unit (census XV).

## Honest rails searches (decided in ryukei phase 26.B)

Design 1213, plan 26.B (#1261). The charge is in `kernel-work.md` under the same heading.

- **What bounded FTC 07 rd after 26.A** (census XVII). Its refusal is one build: rung 0's first build spends the whole gap, 4,194,656 units, in 10.27 s, all on its table's pairs. Its 34 held pairs past the first trace spend 3.51 s in that trace and 5.23 s meeting along their seams, in the keep-off search over each face (`face_beside_rails`). Each of its eight doomed torus/cylinder pairs runs that search to the end of its ladder, about 75,000 parts, in 0.63 s.
- **The rule.** Each part of that search is charged five units (`RAIL_COST`), so a refusing ladder reaches its gap in fewer seconds. No pair's answer changes: charges alter a result only at a cap, and every build that builds is far under its caps.
- **The refusals before and after** (cox-worker-2, AMD Ryzen 7 9700X, 2026-12-06, release, `RYUKEI_BARS=1`, one thread a delete, main `f1dc19dfe` and the branch alternated, one-minute load 0.92 to 1.36):

| Body | Main (26.A) | Branch |
|---|---|---|
| FTC 07 rd #7830 | 10.32 s | 8.12 s |
| FTC 10 rb #6468 | 7.41 s | 7.41 to 7.51 s |
| STC 10 AP242 #3044 | 8.61 s | 8.71 s |
| FTC 07 AP242 #13541 | 4.53 s | 2.73 s |
| FTC 10 AP242 #17967 | 14.62 s | 14.62 s |
| STC 07 AP242 e3 #11020 | 4.83 s | 4.83 s |
| FTC 09 AP242 #6016 | 13.51 s | 13.51 s |
| linkrods #11 | 24.38 s | 24.45 s |
| FTC 11 AP242 #466 | 2.01 s | 2.01 s |

- **The bars: all met.** The four one-operation refusals are inside design 919's 10 s (FTC 07 rd 8.12 s on three runs, where 26.A left it at 10.32), and every corpus refusal is inside 60 s (linkrods, the slowest, 24.5 s). The 7 committed and 19 pinned bodies defeature with every line as main's, in 0.99 to 1.04 times main's seconds; `edit_props` and its partial seeds are main's line for line; no golden moved. From ryucad's `nist_blend_deletes_under_a_budget` every refusal answers in 1.9 to 14.8 s (STC 07 AP242 e3's bodies 8.1 s each).
- **Limits.** A refusal still costs its gap's units at what each pair costs: FTC 10 AP242 and FTC 09 AP242 take 14 s, linkrods 24 s (two ladders, and NURBS pairs at 3 to 5 µs a unit). `GAP`'s margin over the bent rod's ladder is 1.2% (`kernel-work.md`).

## Blend deletes ending on curved walls (decided in ryukei 33.A, #1836)

- **Why.** Deleting #1786's pedestal feet (fillets on the opening's bottom edges, ending on the outer wall's R200 side arc and the bore's R193) was refused `HealAmbiguous`. The re-trim's walk found no closure that kept every piece as it was, and two that kept pieces reversed. The region box was the cause. `face_box` gives a cylinder's face, and every circle's edge, its whole ring's box, so a 50 mm wall on an R200 arc reached ±354 mm. Every plane's working sheet reached that far, and so did each periodic wall's whole turn, which met the walls' far sides. That made lens and plug pieces at y ≈ −350 mm, and the walk closed through them two ways.
- **The rule.** `region_box` bounds each region face by its own extent (`body::region_face_box`), never by more than `face_box`:
  - a plane, by its edges' own pieces (`Curve::piece_bounds`: an arc's, not its ring's);
  - a cylinder or cone turning less than half way round, by its edges and its end arcs over its own turn;
  - any other surface turning less than half way round each period, by its patch over the face's parameter box. That patch is bounded from the middle point by the first partials' closed-form bounds (`intersect::first_bound`).
  - A face's turn is the least arc that holds every fin's pcurve span round the period (`cover`), so a face whose fins sit either side of the seam turns its own 0.27 rad, not 2π.
  - `face_box` stands wherever a fin has no pcurve, a loop is a lone vertex, the turn is half a period or more, or the end rings don't match the surface's parameters.
  - `reach` (the gap's size) keeps `face_box`: near boxes are sized from it.
- **Slits merged.** With the tight box the bore wall's run-on still cuts the underside past the bore's corner. The walk keeps the underside's pieces either side of it, which leaves two loops of one face sharing one edge. That is neither a ring nor one loop inside the other, so `boolean::merge` used to keep it, and the face meshed `BadDomain`. Now merge sends any second loop of a face that shares an edge with the first to a face of its own (MFKRH) and removes the edge by KEF. The two loops become one.
- **Testing.** `tests/fillet_fixes.rs`' `the_pedestals_feet_are_deleted_and_resized` covers W 50 at 1 and 2.1 mm and W 46 at 2 and 3 mm. Each case is deleted, checked against the sharp pedestal's volume, then resized and checked against `pedestal_feet_taken`. Before the fix every case was refused `HealAmbiguous`; with the box fix alone, W 50 r 1 meshed `BadDomain`. `cover`'s unit test covers seams, periods and half turns.
- **Golden moves.** Six sections moved, all from the boxes: `blend_recognition`, `delete_faces`, `known_seams`, `near_room`, `partial_deletes` and `slit_seeds`. Their bodies keep every face and edge name, their counts, every vertex to 1 nm and their journals' lengths. Only the bits moved, because the working sheets are smaller and the new edges' curves and pcurves are parameterised over them. ryucad's `rebuild.txt` moved for the same reason in `deletes`, `blend_edits`, `partial_blend_delete` and `topology_tweaks`. Each rebuilt solid keeps its names, counts, vertices to 1 nm and origins, and each edit report is unchanged except `spent`, which grew by 2 units in three edits: `unround` 675 to 677, `relip` 724 to 726 and `rebevel` 17,331 to 17,333. The merge change moved none.
- **Limits.** A foot that runs past the outer wall's tangent vertex onto its corner arc (W 50 at 2.2 mm and more) was still refused `HealAmbiguous` (#1948). The cause was the split's order of tangent darts on the underside, not the walk; ryukei 35 fixed it (`kernel-booleans.md`, "Tied darts compared at one distance").
