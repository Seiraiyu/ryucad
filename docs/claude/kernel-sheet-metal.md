## Recognition and unfold (decided in phase 11)

The design is document 298 in the Coxswain planning project `ryucad-ryukei`; this is its plan 11.A.

- **Names.** Sheet metal is `ryukei::sheet_metal`, its refusals `SheetMetalError` in `Error::InvalidSheetMetal`, its fixtures `ryukei_testkit::sheet_metal` and its tests `tests/sheet_metal.rs`: `ryukei::sheet`, `SheetError` and `Error::InvalidSheet` are sheet bodies' (plan 12.A; see `kernel-sheets.md`). Design 298 wrote `ryukei::sheet`; plans 11.B to 11.D use these names.
- **API.** `ryukei::sheet_metal`: `recognize(&Body, &SheetOptions { tolerance })` gives a `SheetModel` (thickness, the tolerance used, flanges by name with their two `Side`s (a plane, its `z` the outward normal, and its faces), bends by name with their inner, outer and wall faces, axis frame, radius, angle, flanges (the one nearer the fixed flange first), bend-line edges per end and `BendDirection`, the default fixed flange, and the first `Cycle` if the bends make one); `unfold(key, &Body, &SheetModel, &UnfoldSpec { fixed, bends, allowance, overrides })` gives `Unfolded { body, journal, pattern: FlatPattern, map: FlatMap }`. Refusals are `Error::InvalidSheetMetal(SheetMetalError)`, naming faces, edges and bends. `Allowance::KFactor(k)` (`k` in `[0, 1]`, `ba = θ (r + k t)`) or `Length(ba)`.
- **Bends.** A concave cylinder face and the convex faces coaxial with it, larger, from a box tree over the cylinder faces (boxes grown by their radii), each joined at both ends of its angle tangentially to planes along lines parallel to the axis (the bend lines). The angle is read from those lines, not from pcurve bounds (a spline pcurve's hull overshoots). Pieces on one cylinder joining the same flanges are one bend, named by the least name among its faces. A coaxial pair a whole turn round is a tube (`BendLoop`); a bend past half a turn `NotSheet` (a pair whose lines don't reach both ends is no bend, its faces judged as a flange's); a cone met by a plane along a ruling `ConicalBend`.
- **Thickness.** The bends' radius difference, all agreeing (`MixedThickness`); with no bends, the pair of opposite planes facing apart with the greatest extent (the boxes of their vertices in their planes), ties to the least name, so an extrusion wider than it is long reads as a plate of its profile's thickness. Then planes `t` from a partner meeting another such plane at a sharp edge, or a lone cylinder rounding such a corner on one side, are `SharpBend`.
- **Flanges.** Faces that are neither a bend's cylinders nor its walls (the other faces meeting them) join across shared edges, and the planes across one end's bend lines join each other, so a channel's web is one piece. Its sides are the two planes its bends' lines give, `t` apart; every other face of it must lie between them: planes by their edges, spline edges by their control hulls, halved up to six times where a hull straddles a side (an end outside certifies an edge out, a hull inside in, anything left `Uncertain`), cylinders along the normal by their height range, cones along it by their boundary (their edges and a lone apex vertex: height runs with v and has no extremum inside a face off the apex, while `face_rect` takes every cone face on to its apex, so a countersink in a plate thinner than its radius was refused `OutOfSlab`, #1516, v0.12.1), cylinders across it by their angles, tori about it by their tube, anything else by the height's mean value form over its parameter box cell by cell (4,096 cells at most, else `Uncertain`). A face whose box reaches past the face itself can be refused `OutOfSlab` wrongly there (a NURBS wall cut from a larger surface). A flange's side meeting a bend's cylinder away from its bend lines is `BendBlocked`, naming the bend (its least face over every piece) and that side.
- **Walls.** Planes square to the axis may run on across flanges (their edges there must lie in each flange's slab); planes through the axis, and any other surface certified radial (`|N · r| <= s |N| |r|`, `N = S_u × S_v`, `r` the offset from the axis, `s = tol / √(t² + tol²)`, by the mean value form cell by cell: across the thickness the face strays at most `tol` from radial), must meet no flange face; planes along the axis but off it, tilted planes, and surfaces certified not radial are `NotRadial`.
- **The graph.** A breadth-first walk from the fixed flange, bends in name order, gives each bend's near flange, the tree and the first closing bend (`Cycle`: the loop's bends and the closing bend's faces); flanges it doesn't reach are `Disconnected`. A bend's direction is `Up` when its near flange's inner side, turned flat, faces the viewer: the fixed flange's side away from its first bend's centre.
- **Unfold.** Each flange moves by the product of the unfolded bends between it and the fixed one, each a turn by `-θ` about its axis then a move of `ba` across the strip. Faces, edges and vertices take their region's map: a bend's cylinders become the strip's planes, walls square to the axis move with the near flange, walls through it become planes square to the flat, curved radial walls the extrusion (a plane, for a line) of their inner edge's image along the flat's normal, their other edges' tolerances growing by `tol · max(1, ρn / r)`; lines along the axis and radial lines keep their parameters, arcs about it become lines with parameters scaled by `ρn = ba / θ`, any other edge on a bend face its pcurve's affine image lifted into the strip. Pcurves of a face and an edge that move by one motion are kept, the rest found again by `pcurve::fill` (a plane takes every curve kind exactly). The flat must pass `check` and `check_intersections` (`FlatOverlaps`). `key` names nothing: every name is kept and journalled `Modified`.
- **Pattern and map.** `FlatPattern`: the fixed flange's viewer side and everything laid flat with it, its boundary as loops of `PatternSegment`s (each its fin's pcurve carried rigidly into the pattern's frame, naming its edge), outlines (positive area) first, then holes, each group by least edge name; each unfolded bend's centre line across the strip with its edges, direction, angle, radius, length and allowance. `FlatMap`: each unfolded strip (bend, near and far flanges by name, folded axis frame, flat strip frame, radius, angle, length, allowance) and each flange's motion; `codec::encode_flat_map`/`decode_flat_map` (`ryukei.flatmap.1`).
- **Testing and limits.** Unit tests per module (`sheet_metal/tests.rs` over extruded bent strips, a notched bend and its spline wall, a tube, refusals), `codec`'s flat-map round trip, and `tests/sheet_metal.rs` (brackets at any angle against `L₁ + L₂ - 2 (r + t) tan(θ / 2) + ba`, channels and jogs with their directions and outline areas, a hem, the codec), all in CI's debug builds. No body 11.A can build overlaps in the flat (strips unfold to strips), so `FlatOverlaps` is first reached by 11.C's trays. Golden sections, the `sheet_metal` fuzz target, benches and the bar are plan 11.D's.

## The bent surface and refold (decided in phase 11)

The design is document 298 in the Coxswain planning project `ryucad-ryukei`; this is its plan 11.B (phases 3 and 4).

- **The surface.** `Surface::Bent(Arc<Bent>)` (`geom::bent`) is a base surface in a strip's coordinates (`x` across, `y` along the axis, `z` through the sheet) carried by the fold map `F(x, y, z) = O + y a + (r + z)(cos(κ x) e₁ + sin(κ x) e₂)` over a box of the base's parameters. It keeps its base's parameters, so pcurves carry over exactly. It stores the neutral curvature `κ = θ / ba` (rounded once) rather than the neutral radius.
  - Bases are planes, cylinders, extrusions and NURBS. Cylinders are added to the design's list: a round hole's wall in the flat is a cylinder.
  - `Bent::new` certifies, over the base's own cells cut to the box (halved up to 16 times, 16,384 cells at most), that `B_u × B_v` doesn't vanish and `r + z > 0`, and that `κ x` spans less than a turn. Otherwise it is `Degenerate`.
  - Cell sides closer than a millionth of the box are merged. A box ending a few ulps from a side of the base's cells left a sliver cell, over which the NURBS form's Hermite spans magnified rounding: its second derivatives came out 10⁴ times the surface's, and healing's shell mesh was refused as 12M triangles.
  - `F`'s Jacobian is orthogonal with determinant `κ (r + z)`, so the natural normal is the base's carried by `F`'s cofactor: `n_x t + κ (r + z)(n_y a + n_z ρ̂)`.
  - Jets to third order are the base's (closed forms for planes and cylinders, `Sheet::jets3_at` otherwise) composed with `F` by Leibniz's rule and the chain rule, in `f64` and over intervals. So it is a `Sheet`: every intersector, the mesher's bounds, `beside`, projection (`sheet::nearest`) and offsets (`Offset::new` takes a bent base) take it.
  - `transformed` moves the axis frame. `mirrored` reflects the frame (its axis negated, so it stays right-handed) and the base across the strip's `y = 0`, and its parameters map as the base's do: the design said `ParamFlip::Kept`, which holds only for NURBS and extrusion bases.
  - `to_nurbs` is `Degenerate`. `Bent::to_nurbs_within` is the offset's certified bicubic Hermite fit, which now serves both through `offset::fit::Fitted`; the offsets' arithmetic is unchanged, so no golden hash moved.
  - Codec tag 12; the dump writes `bent axis=… r=… k=… over=… base=(…)`. Blends refuse bent faces (`blend::spec::supported`), as they do sweeps.
- **The flat map.** `Strip` gains `span`, its extent along the axis in its frame (from the bend's faces' vertices). Refolding cuts the flat at bend lines only over it. The flat map's bytes changed in place: no release ever wrote `ryukei.flatmap.1`, so the tag stays.
- **API.** `sheet_metal::refold(key, &flat, &FlatMap, &RefoldSpec { bends })` gives `(Body, Journal)`. `bends: None` folds every strip; named ones fold only those (`NoSuchBend` otherwise). A strip left flat is carried with its near flange.
- **Imprint** (`sheet_metal::imprint`). Each folded strip's bend lines (`x = 0`, `x = ba`, over its span) cut the flat. Edges crossing a line are split there (SEMV, crossings found by `intersect::curve_surface`). Then faces crossing it are cut:
  - a side (a plane square to `z`) along the line between consecutive vertices on it;
  - a wall square to the sides (a plane, or a cylinder or extrusion along `z`) by a line through the sheet;
  - each only where the segment's middle is inside the face and no edge already joins the two vertices.

  A segment joining two loops is MEKR, one splitting a loop MEF. MEF is refused (`Uncertain`) on a face with other loops, since which side they belong on isn't worked out; no case needed it, because booleans in the flat keep the bend lines as edges and leave the sides split there. Planes square to the axis are left whole. Every cut is named by the Euler operators under a key from the refold's key, the bend and the line (`name::SheetMetalRole::Imprint`, role code 15).
- **Regions** (`sheet_metal::regions`). A face is in a strip when every point sampled along its edges is in the strip's box (grown by `DEFAULT_TOLERANCE`) and one lies strictly between its bend lines. A plane square to every strip it crosses runs across (a bracket's end face: refolding takes it to one plane). Any other face crossing a bend line is `NotRadial` (a countersink cut across it).
  - The other faces join into groups across shared edges. Faces beside one strip's near line, or beside its far line, are one flange's and join, though only the end faces running across connect them (a flange between two bends has just its two sides).
  - A group beside both lines of one strip, or beside a line along the strip's middle, is `BendBlocked`.
  - Motions: folding every strip, a group goes back by the inverse of its flange's motion in the flat map, exactly. Folding some, a group goes back by the product of the folds between it and the fixed flange, each `M_near M_far⁻¹` in the flat.
- **The fold map** (`sheet_metal::refold`).
  - Faces:
    - Sides become the bend's cylinders, their seam opposite the bend's middle (`u = κ x + π - θ / 2`), their pcurves mapped by that affine map (`curve2::mapped`).
    - Planes square to the axis stay planes. Planes through it become planes through the axis.
    - Any other wall square to the sides becomes a bent surface of its own surface. Its box comes from points along its edges, unwrapping a periodic direction at its widest gap (a whole turn only where no gap passes an eighth of it). Each pcurve is moved by whole periods into that box. A box of the whole turn put the bent surface through the hole's flat half at mid-thickness, where `F` keeps lengths, and the self-intersection check couldn't part them.
    - NURBS walls in a strip are refused `NotRadial`; the design's "certified to be one within the tolerance" is left to 11.D.
  - Edges:
    - lines along the axis stay lines, lines through the sheet become radial lines, both on the same parameter;
    - lines across the axis become circles about it, on the parameter `σ κ x₀ + κ t` (pcurves follow);
    - any other edge is on a side and is fitted along its pcurve there (`intersect::fit_along`), its certified bound joining its tolerance.
  - Faces and edges in groups move rigidly with their pcurves. The imprint's new fins get pcurves (`pcurve::fill`) before regions are read, and the dropped ones after.
  - The result must pass `check::check` and `check_intersections`: crossing or overlapping faces are `SheetMetalError::FoldCollides { faces }` (new), anything else `Uncertain`.
- **Recognizing refolded walls.** A bent surface about the bend's own axis whose base is ruled along the strip's `z` (a plane square to the sides, or a cylinder or extrusion along their normal) is radial in closed form (`radial::ruled_about`): the fold map takes its rulings to radii. The mean value form couldn't certify it within `1e-7`.
  - A radial wall may now meet a flange face across an edge in the plane through the axis and one of the bend's lines (`recognize::at_line`), where a wall cut across a bend line in the flat runs on into its flange as another face.
  - So a refolded flat with a hole and a slot across its bend line is recognized, and unfolds again to the flat's volume.
- **Round trips.** `refold(unfold(b))` has `b`'s topology and names and its points within ulps (`1e-12` m in the tests), and unfolding it again gives the flat as closely. Bit for bit, as the design asked, doesn't hold: the fold map and its inverse round.
- **Exchange.** `heal::seamed` writes a bent face as its NURBS form within `pipe_tolerance` on the same parameters, keeping its pcurves (`bent_to_nurbs`); seams on a bent face that wraps are fitted as an offset's are. USD gets the same through `seamed_with_origins`. A refolded bracket drilled across its bend line goes through STEP and back to the same volume and is recognized again. Its NURBS wall is accepted as radial at a tolerance of `1e-5` (a hundredth of the thickness), not at the default `1e-7`: the NURBS form is itself `1e-7` off, and the mean value form's cells can't certify within `1e-6`.
- **Testing.** Unit tests in `geom::bent` (sides onto cylinders, jets against differences, enclosures, normals, refusals, moves and mirrors, projection, offsets, the NURBS form), the codec's geometry round trip, and `sheet_metal::tests` (strips, groups and their motions, a partial fold, imprinting a hole and a slot). `tests/sheet_metal.rs`:
  - round trips of brackets, channels, jogs and hems;
  - a hole and a slot at 30° across a bend line refolded: they check, mesh, keep the volume at a K-factor of a half, and each side's area scales by `(r + z) κ`;
  - a partial refold;
  - refusals: a countersink, a flange that folds through another, an unknown bend.

  ryustep's `tests/write.rs` holds the STEP round trip. Golden sections, the `sheet` fuzz target, seeded round-trip properties, benches and the bar are 11.D's.
- **Limits.**
  - The self-intersection check settles a bent wall against the flat half of its own hole, tangent along the cut, only from the flat half's side, through `beside`. The bent wall's own surface crosses the flat half's cylinder (inside it below mid-thickness, outside above).
  - A face to be split while it has other loops is refused.
  - Refolding re-runs the whole self-intersection check, which dominates its time.

## Edge flanges (decided in phase 11)

The design is document 298 in the Coxswain planning project `ryucad-ryukei`; this is its plan 11.C (phase 5).

- **API.** `sheet_metal::flange(key, &Body, &[EdgeFlange], &SheetOptions) -> (Body, Journal)`. Each `EdgeFlange` names its `edge`: a straight edge between a flange's side and a planar wall square to it. It may also name the `side`, which must be one of the edge's faces. It gives the `angle` in `(0, π]` and the `length`, `measured` from the `OuterMould`, the `InnerMould` or the bend's end (`Tangent`). It gives the inner `radius`, the `position`, `setbacks` from the edge's start and end vertices, and a `Relief` at each end: `None`, `Rectangular { width, depth }`, `Obround { width, depth }` or `Tear { width }`. The flange folds towards the side's outward normal, the inner radius on that side. The body is recognized first, and its thickness taken.
- **Positions.** These follow SolidWorks and Onshape, a departure from design 298's wording, which the coxswain chose. `MaterialInside` cuts the base back by `r + t` (a square flange's outer side is flush with the old wall), `MaterialOutside` by `r` (its inner side flush), `BendOutside` not at all. The design gave `r` to `BendOutside` and nothing to `MaterialOutside`. The trims are those at every angle.
- **Measures.** The straight length past the bend is the length (`Tangent`), or the length less `(r + t) tan(θ / 2)` (`OuterMould`) or `r tan(θ / 2)` (`InnerMould`). At a half turn the mould lines are at infinity, so a length measured to one is `BadSize { what: Length }`.
- **Reliefs.** A relief is cut only where the flange's trim cuts into the base beside material a setback leaves: a trim and a setback at that end. There, `None` is `ReliefNeeded { edge, vertex }`; elsewhere a relief given is ignored. A relief runs from past the wall to `depth` past the bend line, `width` wide beside the bend's end. An obround's `depth` is its farthest point, at least half its width; a tear reaches the bend line. Recognition doesn't see material against a bend's end face (it allows walls across a bend's ends), so this check is the plan's, not recognition's.
- **Tools.** Each flange is three exact sweeps in its edge's frame (`s` along the edge from its start vertex, `x` into the base from the wall, `h` along the side's normal):
  - the bend, the section `h ∈ [-(r + t), -r]` about the axis through the bend line `r` along the normal, revolved through `θ`;
  - the flange, the bend's end section extruded `straight` along the way the bend leaves it;
  - the cut, one profile holding the trim and both reliefs, from `t` past the wall to the bend line, extruded through the sheet and `t` past both sides.

  Segment keys name what a segment is (wall, ends, relief floors and sides, bend line), so sizes, setbacks and reliefs rename nothing they don't make or take away.
- **Two booleans.** A boolean takes one operation, so the design's "one boolean pass" is two. Every cut is subtracted at once, under the key `SheetMetalRole::Cut` derives from the call's key with no parent. Then every bend and flange is united, under the call's key. Flanges are planned and their tools listed in edge-name order, so the order given changes no bit. A boolean's refusal comes back as `Error::InvalidBoolean`, as `offset::shell`'s does, not wrapped in a `SheetMetalError::Boolean` as the design said.
- **Names.** A tool's sweep is keyed by `Name::derive(key, Role::SheetMetal(r), &[edge])` for `r` in `Bend`, `Flange` and `Cut` (role codes 15/1 to 15/3), and its `ToolKey` takes the same value. Its entities are `Placed` under that key; the base's keep their names. The design's `Trim` and `Relief` roles are one, `Cut`: a flange's trim and reliefs are one tool. The journal is the two booleans' in order, then `Created` for each new bend's inner and outer face. A flange's radius, angle, length and setbacks rename nothing (`tests/sheet_metal.rs`).
- **Refusals,** all before anything is built where planning can tell: `NoSuchEdge`, `DuplicateFlange`, `NotAFlangeEdge`, `BadSize { what: FlangeSize, edge }` (`Angle`, `Length`, `Radius`, `Setback`, `Relief`; a bend's inner arc, a straight flange, the edge left between setbacks and a relief's width at least `10 × LINEAR_RESOLUTION`), `ReliefNeeded`, and `FlangesMeet { vertex }`. Flanges meet when, on one side's plane, their footprints overlap by more than `10 × LINEAR_RESOLUTION`; the vertex is the one their edges share, else the least of their four. A footprint is the span from as far out as the bend and flange reach (`r + t + straight` past the bend line) to as far back over the base (`-cos θ × straight` past it), and each relief. After the booleans, a body that doesn't recognize, or where a planned bend's inner face is on no bend, is `NotSheetAfter { fault }`: recognition's refusal, or `NoSuchBend` naming that face. That is what a flange colliding with the rest of the body gives.
- **Recognition.** Planes `t` apart that face apart count as a pair for the sharp-corner check only where their faces overlap seen along the normal (`shape::overlap_along`, by the extents of their edges, certified by intervals, an arc by the arc and not its circle: `face_box` took the circle, so a flange's end in line with another's outer side, behind it, read as a sharp bend, #2282). A wall the material-inside trim leaves beside a set-back flange is flush with the flange's outer side, so it lies `t` from its inner side, facing away, and was read as a sharp bend. No golden hash moved.
- **Testing.** Unit tests (`sheet_metal/flange/tests.rs`: planning in the edge's frame, trims and measures, every refusal, the tools' vertices, the three reliefs, the angle the flange leaves at, a flange in every position recognized and journalled; `sheet_metal/tests.rs`'s flush wall). `tests/sheet_metal.rs` covers:
  - flats against `L₁ + L₂ - 2 (r + t) tan(θ / 2) + ba` in every position at four angles, and a hem;
  - a tray of four set-back flanges with rectangular reliefs, unfolding to the plate less its cuts plus each strip and keeping its volume at a K-factor of a half;
  - trays with obround and tear reliefs;
  - names across edits, and the order flanges are given in;
  - a flange on a flange's end;
  - the refusals;
  - a tray and a channel unfolded and refolded to what they were.

  Golden sections, the `sheet` fuzz target's flanges, benches and the bar are plan 11.D's.
- **Limits.**
  - Flanges go on edges between a side and a planar wall square to it only.
  - A setback of 0 at a concave corner leaves the other leg's material against the bend's end face, which recognition doesn't see (see Reliefs).
  - A tab or slot exactly `t` wide between two walls square to the sides reads as a sharp bend (two planes `t` apart facing apart, overlapping), so a setback leaving a tab `t` wide beside a relief is refused `NotSheetAfter`.
  - Flanges on different side planes aren't checked against each other before the booleans.

## Hardening and the bar (decided in phase 11)

The design is document 298 in the Coxswain planning project `ryucad-ryukei`; this is its plan 11.D (phase 6).

- **Names.** Design 298's `sheet` fuzz target, `tests/sheet_props.rs` and `sheet_bytes` were taken by sheet bodies (ryukei 12) before 11.D, so sheet metal's are `sheet_metal`: the `sheet_metal` fuzz target, `tests/sheet_metal_props.rs`, `tests/sheet_metal_bar.rs`, `ryukei_testkit::sheet_metal_bytes`, golden sections `sheet_metal` and `bent`, and `ryukei-bench`'s `benches/sheet_metal.rs`.
- **Which pairs unfold and refold check** (`sheet_metal::pairs`). Both still require the result to pass `check::check`, and its faces not to cross or overlap, but they check only the pairs of faces their maps could make cross (`check::check_pairs_in`, `check_intersections_in` over a filter). The body given is taken to be sound, as every operation takes it. Two kinds of pair are skipped:
  - pairs one rigid motion carries together: a flange's faces when unfolding, a group's when refolding;
  - pairs within one strip and the flanges either side of it, each of those flanges' faces lying on its own side of the strip's bend lines.

  The fold map of a strip together with the half-slabs beside its bend lines is one to one for turns up to a half: the bend's cross-section is a convex path (a line, an arc of at most `π`, a line) offset by `t` away from its centre. A strip's own faces count wherever they run, since past its bend lines the fold map is the flanges' motions; a wall square to the axis runs across. A rigid face counts as on its side when its least or greatest `x` in the strip's flat coordinates lies within `sqrt(2 ε ρ)` of the bend line (`ε` the linear resolution, `ρ` the neutral radius), where the rigid motion and the fold map differ by at most `ε`. A face on a plane, cylinder, cone or extrusion takes that `x` from its edges, an arc's exactly, since a linear function is extreme over a ruled face on its boundary. Any other face takes its box. A strip whose angle isn't in `(0, π]` (a flat map read from bytes) skips nothing. On the bar's enclosure this took unfold from 55 s to 0.24 s and refold's pair check from 348 s to 0.6 s. Results don't change: the pairs left out were checked clean before.
- **`check::check`'s projections.** An edge sample is no farther from a face's surface than from the point the face's pcurve puts there, and a corner no farther than from its fin's pcurve's start. Where that bound is within tolerance at every sample, the projection is skipped. Faults and their distances are as before: the projection still runs wherever the bound fails. Projecting onto a bent surface is a search, and it cost refold 3.5 s on the bar. No golden hash moved.
- **Seeded parts** (`ryukei_testkit::sheet_metal_bytes`). Each case is built in these steps:
  - a plate (30 to 80 mm a side, 0.5 to 2 mm thick);
  - up to four edge flanges on its walls' top or bottom edges, at 30° to 135°, each with a seeded radius, straight length, measure and position;
  - setbacks clearing what a neighbouring flange reaches, with a rectangular, obround or tear relief;
  - a K-factor or a developed length;
  - holes drilled in the plate clear of every flange, and in flanges' straight parts (placed in the flat and carried back by their flange's motion);
  - holes and slots (turned by 0°, 30° or 60°) cut across a bend line in the flat, each reaching at most 0.6 of the strip across it.

  `trip` unfolds the part, cuts the flat, refolds it, unfolds that and refolds it again. `judge` requires:
  - with no cuts, the refolded part to be the part, and the second flat the first, by names and within `1e-12` m;
  - the refolded part refolded again to be itself;
  - every body to check, check clean of crossings and mesh.

  A refusal names its step (`Refused`).
- **Testing.**
  - `tests/sheet_metal_props.rs` (release only, its own step in `full.yml`): 64 seeds, every one holding or refused as listed (5: flanges meeting, a flange running into another after the booleans, a hole drilled where the part no longer reads as sheet metal), one thread and eight alike. 45 s on davids-m4 (Apple M4, 10 cores, release).
  - `heal_props`' `sheet_metal_round_trip`: flanged parts go through `seamed` and `heal` and back to a fixed point; refolded parts come back to their faces, edges and vertices, short of the fixed point (see Limits).
  - Golden sections `sheet_metal` (a jog recognized and unfolded with its pattern and flat map, a bracket's flat cut across its bend line by a hole and a slot, refolded and unfolded again, and a tray of four set-back flanges with three kinds of relief, unfolded and refolded) and `bent` (a hole's and a slot's walls through a bend: points, derivatives, projections, the derivative bound and the NURBS form within a micron).
  - The `sheet_metal` fuzz target (`fuzz.yml`, 6 GiB): any input gives a typed refusal or a trip `judge` passes. The judge's self-intersection checks and meshes run under `fuzz_case` (`judge_within`: `FUZZ_BUDGET`, cancelled at `FUZZ_DEADLINE`, which ends the case with nothing found). A refolded part's full check takes seconds on one thread, and the fuzz hour's slowest input (`0x0f` and 95 bytes of `0xfa`) took 1,225 s under instrumentation on a loaded cox-worker-4; `fuzz_regressions.rs` replays it.
  - `cargo bench -p ryukei-bench --bench sheet_metal`: recognizing, unfolding and refolding a tray and a jog, and the tray's flat drilled across its bend lines.
- **The bar** (`tests/sheet_metal_bar.rs`, release only, its own step in `full.yml`). A plate 410 mm square and 1 mm thick is castellated into ten 30 mm tabs a side, and each tab is flanged (40 flanges). The flat is drilled with 500 holes across bend lines and 1,500 in the base, then refolded into a body of 2,826 faces. On one thread, recognizing the enclosure and unfolding it must take under 1 s, and refolding the drilled flat under 3 s. `RYUKEI_BARS=1` asserts the bars as they are, and without it they are ten times looser. On davids-m4 (Apple M4, a shared machine at a load of about 4): recognize 25 ms and unfold 0.23 s; refold 1.5 s. On cox-worker-2 (AMD Ryzen 7 9700X, 8 cores, shared at a load of 9 to 11), three runs: recognize 24 to 25 ms and unfold 0.50 to 0.51 s; refold 1.38 to 1.47 s. `RYUKEI_BARS=1 cargo test -p ryukei --release --test sheet_metal_bar -- --nocapture` runs it.
- **Limits.**
  - A cut in the flat whose corner lands within a few microns of a bend line it doesn't cross leaves imprint a chord whose middle `point_in_face` can't place, so refold is `Uncertain`. The seeded cuts keep clear of the other line for that reason.
  - A refolded part written with `heal::seamed` and healed again isn't bit for bit what the first healing gave: the first keeps the tolerances its fitted edges and bent walls' NURBS forms were written with, and the second measures them down to the resolution (issue #418). Decided in the 0.8.x burn-down (#418's option 3): the first heal is the conservative one and stays. Measuring the real gap on the NURBS faces instead (option 2) needs a certified distance to a spline, which only analytic surfaces have, so it isn't contained. `heal_props`' `sheet_metal_round_trip` holds refolded parts to `Fixed::WithinFirst`: the second heal gives the same topology, names and geometry, every edge's and vertex's tolerance within the first's.
  - NURBS walls in a strip are still refused `NotRadial` when refolding. 11.B left their certification to 11.D, and 11.D leaves it to whoever first meets one: no seeded or corpus case has one.
  - Two flanges' reliefs whose corners meet at a point make the boolean refuse `NonManifold`. 11.C's `FlangesMeet` doesn't see reliefs touching. A tray of 2 mm radius with 1 mm reliefs set back 5 mm meets exactly so (3 mm trim + 1 mm depth + 1 mm width).

## The pattern of a flat and its codec (decided in ryucad phase 16)

The design is document 346 in the Coxswain planning project `ryucad-ryukei`; this is its plan 16.B's two kernel additions, which design 346 allowed.

- **`sheet_metal::redraw(body, earlier, options)`.** The flat pattern of a body already flat, cut since it was unfolded: the faces lying in `earlier`'s plane and parallel to it, facing its viewer (a cosine within 1e-9 of 1: a wall through the plane's line faced it by rounding), walked into loops as `unfold`'s own pattern walks them (outlines first, then holes, each by its least edge name), keeping `earlier`'s frame, thickness and bend lines. ryucad's `flat.get` and DXF of a solid shown flat use it. `pattern`'s code is shared, not changed: every `unfold`'s pattern keeps its bits.
- **The codec.** `codec::encode_flat_pattern` and `decode_flat_pattern` (`ryukei.pattern.1`) beside the flat map's: the frame, thickness, bounds, each loop's segments (edge name, plane curve, run) and each bend line, a NURBS shared written once; anything that doesn't read back exactly is refused. ryucad keeps an unfold's pattern in its disk cache entry through it.
- **Testing.** `codec::tests::flat_patterns_round_trip_and_damage_is_refused`; `sheet_metal::tests`' redraw of an uncut flat (its unfold's pattern, bit for bit) and of a flat drilled across a bend line; the `flat_patterns` golden section. No other golden moved.

## Bend ends (decided in ryucad 42.A)

The design is document 1320 in the Coxswain planning project `ryucad-ryukei`; this is its plan 42.A (phase 1, issue #1465).

- **Bend ends.** An end of a flange's edge with no setback whose vertex ends one of another bend's bend-line edges is a bend end (`flange::plan::BendEnd`). The edge must bound a wall square to that bend's axis; otherwise the result is `ReliefOnBend` with room for a relief `t` wide.
- **The notch.** At a bend end the flange's cut gains a notch (`tools::notch`). It is that bend's section, from `r/2` to `r + 2t` and from `t` outside the wall to the flange's trim inside it, revolved through the bend's angle. It is subtracted with the trim in the same boolean, keyed `Name::derive(key, Cut, [edge, vertex])` (`notch_key`), segments `NOTCH_*`. The bend's end is cut back exactly as far as the base. `bend_outside` (no trim) cuts none. Before this, the tab's trim stopped at the bend's line and the union welded the tab to the bend's proud end: `NotRadial` (material outside) or `SharpBend` (material inside).
- **Reliefs at a bend end.** With a setback there, the end is no bend end: the existing relief rules apply, and a relief whose width reaches the bend is `ReliefOnBend { edge, vertex, bend, setback_nm }`. `setback_nm` is the least setback that clears it (`width + SHORTEST`, nanometres rounded up; nanometres because the error type is `Eq`).
- **Walls of two bends.** An edge where two different bends' walls meet (a tab's bend end wall against the old bend's end wall) is mapped with the flange both bends join, when it lies at or past each bend's line on that flange's side. Unfold does this in `Plan::beside_every`, refold in `regions::beside_every`. Before this, even a `bend_outside` tab beside a bend, which built, couldn't unfold (`Uncertain`). No golden moved.
- **Material beside a bend's end (#2243).** A flange cuts its base back to the bend line only along its own edge, so a chamfer there, or a notch shallower than the trim (`r + t`, or `r` with the material outside), leaves plate beside the bend's end, and the union welds the two where the bend is still inside the sheet. No flat exists: the weld would have to stay with the plate and move with the strip. Unfold refuses it as `BendBlocked { bend, face }` before anything is built, `face` the wall facing back into the bend (`unfold::beside_end`): along its edge on one of the bend's cylinders, that cylinder's face runs off on the side the wall faces, a product of two directions along the axis, so ±1. Only the bends being unfolded are asked, and recognition and `flange` don't ask, so such parts still build. `blocked_ends(body, model)` lists every such bend and wall, for a caller's hint. A setback with a relief at that end, or the corner cut back to the bend line, unfolds. Over the 802 seeded trays of #2239's review and 1,224 more with chamfers, slots and holes, every part that unfolded before the check gives the same flat.
- **Walls that run on (#2237, v0.13.4).** A flange's end wall runs on across its return's bend, which doesn't join the plate, so at a notch's inner corner no flange was joined by every bend and unfold was `Uncertain`. Bends that don't join a flange no longer rule it out: the edge must then be straight with a face of that flange at each end (`shape::ends_meet`, topology alone), and the bends that do join it are tested as before. Refold falls back to the same rule (`regions::ends_group`), since a wall across strips is known there by the first one only. No golden moved.
- **Beside a bend left folded (#2249).** A partial unfold moves a folded bend and both its flanges as one, so in `Plan::beside_every` such a bend says nothing about where an edge lies along it, and its cylinders count as its flanges' faces at the edge's ends. Before this, a bend blocked at a shallow notch (#2243) and left folded made its neighbours' unfold `Uncertain`, though nothing there had to tear. The bends being unfolded are tested as before, and a flange accepted before still is. Over the 802 seeded trays of #2239's review, 30 more partial unfolds succeed and refold to their part, and every other answer is the same to the bit.
- **`bend_ends(body, flanges, options)`** gives the flanged edges' ends that lie on bends, for a caller's hint.
- **Why `FlangesMeet` doesn't need the notch.** Design 1320 said `FlangesMeet` would learn the notch. It doesn't need to: the notch lies on another bend's strip, never on the flange's side plane, so it can't overlap a footprint `FlangesMeet` compares (question 1817 on plan 42.A).
- **Testing.** `flange/tests.rs` covers bend ends, the relief refusal, the notch in every position, and `bend_ends`. `tests/sheet_metal.rs` covers #1465's L with tabs on both ends in every position, built, recognized, unfolded and refolded to itself, and a `bend_outside` tab unfolded and refolded. The `bend_ends` golden section has the L in each position, its flat, pattern and refold.
- **Limits.** Tabs on both the web's and the leg's ends at one cap touch at their corner and fuse into one flange, so `unfold` is `BendLoop` (a closed box corner). Set one back to part them.

## Forms (decided in ryucad 42.B)

The design is document 1320 in the Coxswain planning project `ryucad-ryukei`; this is its plan 42.B (phases 2 and 3, issue #1508). The plan is document 1328.

- **API.**
  - `sheet_metal::form(key, &Body, &[FormSpec], &SheetOptions, &[Form]) -> (Body, Journal)` presses forms into a sheet-metal body that already holds `forms`.
  - A `FormSpec` has:
    - `key`, which keys its piece and names the form;
    - `frame`, whose origin lies on a flange's side, its `z` that side's outward normal and its `x` the form's length;
    - `up`;
    - `shape`, a `FormShape::LancedBridge { length, width, height, run, kerf }` or `Dimple { diameter, depth, angle, hole }`;
    - `radius`, the inner radius of its bends.
  - A `Form` is a name and its faces' names. `recognize_with`, `flange_with` and `redraw_with` take the forms in force; `recognize`, `flange` and `redraw` are the same with none. `form_renamed` carries a form through a journal.
- **Tools** (`form/tools.rs`).
  - A form's piece is the sheet's section along its die line (`form/section.rs`, ryucad's bent-section offset ported for lines: each corner bent at `r` and `r + t` about one centre, keys by role and index). A dimple's section is revolved a whole turn, touching its axis or stopping at its hole. A bridge's section (a flat lead past each root, the ramps and the top) is extruded across its width.
  - Its cut is the footprint through the sheet, `t` past both sides: a dimple's rim cylinder (`mouth + (r + t) tan((π − angle) / 4) + t`), or a bridge's rectangle (`length / 2 + (r + t) + t` long each way, `width / 2 + kerf` across).
  - The piece's rim lies on the cut's walls, face to face.
  - Sizes that can't make the shape are `BadFormSize { what: FormSize, form }`. A floor or a line its bends eat is refused by the section, as the size that ate it.
- **Booleans.** Every cut is subtracted in one boolean (key `Name::derive(key, FormCut, [])`, each tool `cut_key(form)`), and every piece is united in another (under `key`, each tool the form's own key). New roles are `SheetMetalRole::Form` and `FormCut` (15/4 and 15/5). Before anything is built:
  - **`meets`:** footprints as convex polygons in the first form's plane (a dimple's rim circumscribed by 64 sides), separating axes, refused `FormsMeet` within `SHORTEST`;
  - **`inside`:** each cut intersected with the body may keep, of the body's own faces, only its flanges' sides and their split pieces, refused `FormOffFlange { form, face }`.

  The result must recognize with the forms (renamed through the journal) and the new ones, else `NotSheetAfter`.
- **Recognition.**
  - `read(b, options, forms)` sets the forms' faces aside in every scan: cones, bend pieces, flat sides, sharp corners, the layout's free faces and walls.
  - Each form is given to the one flange whose faces border it (`SheetModel::forms`, `FormIn { name, faces, flange }`). A bend, a wall or two flanges is `FormOnBend { form, face }`.
  - `SheetModel`'s `Debug` is written by hand and writes `forms` only when there are some, so every golden that hashes a model's text kept it.
- **Unfold and the pattern.**
  - Unfold gives each form's faces its flange's region, so they move rigidly with it.
  - The pattern (and `redraw_with`) leaves out the forms' faces and any loop touching them: a form's rim is no hole. A dimple's rim borders it all round; a bridge's runs along its lances' kerf between its attached ends. The lances are drawn as ryucad's marks, not loops.
  - Refold needs nothing new: form faces lie in no strip and join their flange's group across their edges.
- **Testing.**
  - `form/tests.rs` covers:
    - sections;
    - a boss set aside and given to its flange;
    - unfolding without its rim;
    - redraw;
    - dimples (up, down, pierced) and bridges, each piece and cut sound;
    - refusals.
  - `tests/sheet_metal.rs` covers:
    - a dimple and a bridge pressed into a plate, recognized, unfolded and refolded to themselves;
    - meeting and off-flange refusals;
    - volumes (the plate less the footprint plus the piece, within `1e-12` m³);
    - names across sizes;
    - a flange beside a form.
  - The `forms` golden section holds a holed dimple down and a bridge up: the body, the model, the flat with its pattern, and the refold. No other golden moved.
- **Limits.**
  - Bridges are lanced on both sides only (a one-sided bridge needs 42.C's cheeks).
  - No form lies across a bend.
  - The kernel never finds a form from geometry alone: a form is the names it is given.

## Louvres, one-sided bridges and collars (decided in ryucad 42.C)

The design is document 1320 in the Coxswain planning project `ryucad-ryukei`; this is its plan 42.C (phase 5, issue #1508). The plan is document 1332.

- **Shapes.**
  - `FormShape::Louvre { length, width, height, kerf, open }`, `ExtrudedHole { diameter, height }`, and `LancedBridge`'s `open: Option<OpenSide>` (none: lanced on both sides, as in 42.B).
  - `OpenSide::Left` is the form's frame's `y` (`z × x`, left of its length seen from the sketched side), `Right` its `−y`. It is not called `Side`, which a flange's side already is. A form open on the right is built as the same form turned half a turn about `z`.
- **Cheeks** (`form/section.rs` `cheek`): the region between a section's far side (its drawn side up, its offset side down) and the sheet's near plane (`−t` up, `0` down), out along the walk to an `end`. The far side's segments keep their keys. 501 is the run out to `end`, 502 the wall there, 503 the run along the near plane, 504 the wall at the start. Runs of no length are left out.
- **The louvre.**
  - Its section across its width is a flat lead (`r + 2t`, the bridge's), one bend at the root `width/2` behind the centre, then an incline to `height` at `width/2` ahead (the drawn line's).
  - The hood is that section extruded `length` along `x`, closed at both ends by cheeks `t` thick. The cheeks reach `end = width/2 + t·sin θ + kerf` (`θ = atan(height / width)`, `tools::louvre_end`).
  - The cut runs `length/2 + t` each way, and from the lead's end to `end`; the sheet's wall at `end` is the lance.
  - Refusals: `height ≤ t` (its tip's underside must clear the sheet), `width ≤ t`, `length` or `kerf` below `SHORTEST`.
- **One-sided bridges.** 42.B's strip, plus a cheek `t` thick along the closed side under the whole section. The cut is a thickness wider on that side and a kerf on the open one. The two-sided path is untouched: the `forms` golden didn't move.
- **The extruded hole.**
  - An L section revolved a whole turn: in `(ρ, z)`, from the rim in along the plate, a quarter-turn bend of `r`, then the collar to `height`.
  - `diameter` is the hole's (the collar's inside): the collar's drawn line is at `diameter/2 + t` up, `diameter/2` down.
  - The rim is a thickness past the bend's root. Refused at `diameter ≤ 0` or `height ≤ t`.
  - `sheet_metal::pilot_radius(diameter, height, up, t, r, ba)` is its pilot in the blank: `ρ_b − ba − straight`. The kernel's `form` takes no allowance, so ryucad refuses a closing pilot (design 1320's departure 9, the owner's on question 1832).
- **One body a piece.** A hood or strip and its cheeks are united first (`joined`), the cheeks keyed `Name::derive(piece, Form, [k])` (1 and 2) and the union by part 3, so `form`'s unite still places one tool a form.
- **Footprints** (`meets`): a collar's rim as a dimple's; a bridge's and louvre's rectangles reach a cheek `t` on a closed side and a kerf on a lanced one.
- **Testing.**
  - `form/tests.rs` covers cheeks, each piece and cut sound both ways and both sides, refusals, the one-sided cut's extra area, footprints meeting, and the pilot's closed forms.
  - `tests/sheet_metal.rs` presses each, both ways and both sides, recognizes, unfolds to one loop and refolds, and adds volumes and names across sizes.
  - The `louvres_and_collars` golden section holds a louvre, a collar down and a bridge open on the right. No other golden moved.
- **Limits.** Planning proved every construction with a scratch test before it was written (all checked clean, recognized and unfolded). Louvres have one incline and no flat top; neither kind has a ramp option.

## Beads, offsets and flanged cut-outs (decided in ryucad 42.D)

The design is document 1320 in the Coxswain planning project `ryucad-ryukei`; this is its plan 42.D (phases 7 and 8, issue #1508). The plan is document 1340.

- **Shapes.**
  - `FormShape::Bead { width, depth, profile: BeadProfile::{Round, Flat} }` runs along a path.
  - `Offset { height, run }` and `FlangedCutout { height }` run round a closed loop.
  - `FormSpec` gains `chain: Vec<sweep::Segment>`, plane lines and arcs in the form's frame: empty for point forms, a G1 path for a bead, a closed loop for an offset or cut-out. `FormSpec` is therefore no longer `Copy`.
- **Chains** (`form/chain.rs`):
  - `offset` moves lines and makes arcs concentric.
  - `sample` gives a polyline, 64 sides a turn.
  - `counterclockwise` turns a loop to run counterclockwise.
  - `forward` runs every segment by increasing parameter. A sketch's segment walked backwards has `t0 > t1`; `tools` and the outlines call `forward` first.
  - `section_of` is `section::bent` generalized to arcs: the closed section `t` thick on one side of a drawn line.
  - `round_drawn` gives a round bead's drawn line across its width.
  - A whole circle (one segment, a whole turn) keeps one point for both ends, so the arcs rebuilt from it are whole again rather than a rounding short of a turn. Without that, an offset round a sketch's circle walked backwards was refused as a seam loop; found by the `beaded_flat` golden.
- **The bead.**
  - Its section across the width is swept along the path (`sweep::along`). Each end is closed by the half section turned half a turn about `z` (`capped`).
  - The sweep, the caps and their union are keyed `part(key, 0..3)` as a bridge's cheeks are, so `form`'s unite still places one tool per form.
  - A round bead's crown is an arc. A flat bead has a flat top and walls at 45°: design 1320 gives no angle, and 45° is the dimple's default of 90° included, halved (departure 11).
  - **The spindle rule.** A half section's arc whose centre lies off the axis, but nearer to it than its radius, would turn into a spindle and is refused as `Width`. Arcs centred on the axis (a sphere's) are fine. Planning found two problems with such spindles: their half turn's pcurves, and an `Uncertain` tangent union with a NURBS revolution.
  - A path that isn't G1 is the sweep's own refusal, `SweepError::PathNotG1` (ryucad's `path_not_g1`).
- **The offset.** Seen walking inward, its section across the loop is the sheet's lead, a ramp `run` across up (or down) `height`, then the raised plate's lead. That section is swept round the loop (`loop_path`). The raised plate inside it is a slab (`slab`) of the loop offset inward. A loop too tight for the plate inside its ramp is refused.
- **The flanged cut-out.** An extruded hole's L section is swept round the loop rather than revolved. `form_loop` is the loop offset to the pilot, which ryucad checks for closing, as it does a collar's.
- **Footprints** (`form_outline`, `path_outline`, `apart_outlines`):
  - Path and region forms compare as polylines (64 sides a turn), not certified (departure 12). Convex pairs are still separated exactly, as in 42.B.
  - A pair the polylines miss by less than a polyline's sag is refused later, by recognition (`NotSheetAfter`).
  - `form_outline` gives the reach in closed form, with no sweep. It matches the tools' float association: `0.5·width + ((r + t) + t)` for a bead, `run + ((r + t) + t)` for an offset.
- **Performance.**
  - A bead took about 25 s in release, almost all of it the union of its sweep with its round caps (#1541): each bend's cylinder against its torus, tangent along the bend's arc. Since ryukei 37 the caps are glued (`kernel-booleans.md`, Glued unites). The line-arc-line round bead, round at both ends, piece and cut, takes 0.22 s on one thread on cox-worker-3. `sheet_metal_bar`'s `a_round_beads_tools_bar` holds it within 0.5 s; on `bars.yml`'s runner it read 0.258-0.260 s.
  - For comparison: an offset round a circle takes 64 ms, a flanged cut-out 39 ms, a dimple 9 ms.
  - Design 1320 sets no time for beads; the forms bar is dimples and bridges.
- **Testing.**
  - `form/tests.rs` covers chains, sections along arcs, each piece and cut sound both ways, both bead profiles, refusals, whole circles both ways round and from any start (`chain::whole` compares within `ANGULAR_RESOLUTION`; `forward` makes one again exactly `0..2π`), and footprints meeting.
  - `tests/sheet_metal.rs` presses beads, offsets and cut-outs, recognizes, unfolds and refolds them, and checks volumes and names across sizes (release only).
  - The `beads_and_offsets` golden section holds a round bead, an offset and a flanged cut-out. No other golden moved.
  - Until ryukei 37 every test that built a round bead's tools was ignored in debug builds, where a bead took minutes. They run in debug again, each in seconds (the slowest, `a_path_forms_outline_reaches_as_its_tools_do`, 17.8 s on cox-worker-3). Only the tests that run the old traced union stay release only.
  - Seeded parts (`sheet_metal_bytes`) now press up to two dimples or bridges before the unfold, cut and refold. The trip renames each form through the journals and recognizes it again: 9 of 59 held parts are formed.
- **Limits.**
  - Open ends came in ryucad 45.A (#1538): see below. Square and ramp bead ends are 45.B's.
  - Flat beads' walls are 45° only.

## Open ends (decided in ryucad 45.A, design 1386)

- **Told, not found.** A bead's end is `BeadEnd::Open` and an offset's open stretches are `FormSpec.open` (indices of lines in its chain); the kernel never decides an end is open from shape.
- **Walls first.** `form` finds each open end's wall before building any tool: a planar face, not a side, holding the end's point within tolerance, its outward normal the end's outward direction within the angular resolution, the path square to it there. None: `FormOffFlange` naming the nearest wall square to the sides. `could_open` tries each closed end or line alone against the same rule, for ryucad's hint.
- **Building.** An open bead end has no cap: the sweep's planar end face lies in the wall. An offset's runs of ramped stretches are swept as open paths, square into the walls; its raised plate keeps to the wall along open stretches (`mixed` offsets). Each cut runs `2t` past the wall (the design said it ends in the wall's plane), so the subtract never leaves coplanar faces there and `inside` sees the wall's split pieces, which it accepts for that form alone.
- **Open faces.** The union merges a form's end faces into the wall; `forms_made` reads each merge of a form's face whose child is square to the form's side as the form's open face (`Form.open`, `FormIn.open`). A merge into a side (a lead into the top) is the plate's.
- **Recognition** keeps an open face in its flange and checks it as a wall: a plane square to the sides, each edge in the slab or bordering a form's face.
- **The flat.** A rim loop's pieces between runs bordering a form, each run bounded by open faces, are joined end to start across the form's mouth by a straight segment naming the open face: the blank's straight edge. A bead across a plate splits its side in two, so pieces join across loops.
- **Footprints** end on the wall; `form_footprint` gives the polygon and its sides on the wall.
- **Names.** An end's kind changes nothing at the other end; along the sweep only the leads, which merge with a cap's (and into the plate when pressed).
- **Timings** (release, cox-worker-2, one thread, quiet machine): `form` takes 4.4-5.3 ms for a bead open at both ends, 33 ms for a line-arc-line bead open at both ends and 30-31 ms for a strip open along the edge; a bead with one round end took 3.5-4.9 s then, which was its cap (#1541; glued since ryukei 37). ryucad's forms bar: cold 16.9 s against the kernel's 15.9 s (ratio 1.07, bar 1.5), warm `flat.get` 3 ms.
- **`FormIn`'s `Debug`** leaves out an empty `open`, so models of closed forms hash as before.

## Square and ramp ends (decided in ryucad 45.B, design 1386)

- **Kinds.** `BeadEnd::Square` closes a bead with its section mitred across the end; `BeadEnd::Ramp { run }` (flat beads only, run along the path) lets the floor rise to the sheet. A round bead's ramp, a run that isn't finite and positive, or one too short for its two bends (`(2r + t) tan(φ/2)` at least its slope) is `bad_size` `what: ramp`.
- **Square ends.** Two half-section side walls, extruded along the end's outward tangent, minus the wedge `|y| <= x`, and the half section extruded across the end and met with the wedge, united face to face (keys `part(piece, 10..13)` at the start, `20..23` at the end). One full section minus the wedge touches itself at the mitre's apex, which the kernel refuses, so it's two halves. Each end adds `4/π` of a round cap (Pappus). A square end's cut is a box to its half width past the end.
- **Ramp ends: bent prisms, not a blend.** The ramp piece (`ramp_piece`, keys `part(piece, 30..39)` at the start, `40..49` at the end) is `(A - B) ∩ box`. `A` is the region under the drawn side of the bead's bent section across, extruded along the path's tangent, met (standing up) or joined (down) with the region under the drawn side of the ramp's bent line along: floor, a bend at the kink, the ramp, a bend into the sheet, extruded across. `B` is the same under the offset sides. The bends come from `bent`, so concave bends are `r` and convex ones `r + t`, both sides of a bend sharing an axis. The sweep stops `ramp_back = (r + t) tan(φ/2) + t` short of each ramp end, and the piece, from `-ramp_back` to its reach, carries the floor's bend; the two are united face to face (`part(piece, 50)`).
- **Why not a blend.** The plan built the ramp sharp and rounded its level bend edges with one `blend`. That built or failed depending on the form's name alone (#1711): over form keys 1-32, open-ramp failed 8 of 32, square-ramp 14-16 and ramp-ramp 24, either the blend's `Degenerate` or `ToleranceTooLarge` in the square end's union onto the blended body, on identical geometry. The bent prisms build for every key, every flat pairing, up and down, at slopes from 45 down to 7 deg, so the plan's blend gaps (shallow ramps, a bead standing down ramped at both ends) went with the blend. #1711 is the kernel defect, open.
- **The kink (question 2032).** Standing up, the floor bend's inside corner is on the path's end, so the drawn kink is `t tan(φ/2)` past it (`ramp_kink`); standing down, the drawn side is the inside and the kink is on the end. A ramp end reaches `ramp_kink + run + (r + t) + t` past the path's end (`bead_end_reach`).
- **Paths ending in an arc (question 2034, #1715, ryucad 52.F).** A square or ramp end right after an arc would meet the sweep's tori tangent along the section, and the union fails `Uncertain`. So the path runs on straight first (`tools::bead_lead_out`): a line along the arc's end tangent, a sheet's thickness `t` long before a square end and `t + ramp_back` before a ramp end, keyed 93 before the start and 94 after the end. The end's pieces then meet the sweep on a straight run's cylinders and planes. `bead`, `path_outline` (the footprint) and `bead_end_axes` (measured past the lead-out) all read the same lead-out, and `bead_lead_outs` gives each end's length (`None` after a line, at a round or open end, or for another form) for ryucad's warning. The bead reaches past the drawn path there. Every golden path ends in a line, so no golden moved. A ramp's last line no longer than `ramp_back` is still `bad_size` `what: length`.
- **Footprints** are square across a square or ramp end at its reach; `form_footprint` gives them.
- **Fitting.** `bead_end_axes` gives, past each end, where its level end bends' axes cross the path's line: a square end's half section's arc centres; a ramp's floor bend at `-r tan(φ/2)` and mouth bend at `run + (r + t) tan(φ/2)`, standing up or down.
- **Names.** An end's kind changes no name at the other end: a square start keeps its faces when the end goes from square to ramp.
- **Timings** (release, cox-worker-2, one thread, median of three, another session's single-threaded test beside it): a 60 mm bead's tools (piece and cut) take 105-110 ms square at both ends, 111-119 ms square and ramped (45 or 30 deg), 113-126 ms ramped at both ends, flat or round, up or down; a round bead square at both 140-162 ms. A round end on the same bead took 3.7-3.8 s then (#1541; glued since ryukei 37). The press adds 0-20 ms.
- **Goldens.** ryukei's `bead_ends` section is new (a round bead square at both ends, a flat one standing down ramped then square, a round bead open then square beside an offset strip); nothing else moved.

## Cuts through a form's floor (decided in ryucad 65, #2244)

- **The fault.** A hole through an offset's raised plate meets only the form's faces, which recognition sets aside, so its walls joined no flange: `Disconnected` on a flat part, `NotSheet` naming a wall on a bent one.
- **What is one** (`sheet_metal::cuts`). Faces joined to each other and otherwise only to planar faces of one form, those on two parallel planes facing apart, every wall certainly in the slab between them (`slab::face_within`). The sheet itself never qualifies, since its flanges' sides don't lie between a form's two planes. The floor must be parallel to the form's flange, else `NotSheet` names a wall. A cut reaching a ramp, or stopping inside the floor, is refused as before.
- **Where it goes.** `FormIn.cuts` (left out of `Debug` when empty, so uncut models hash as before): the walls are set aside with the form and move with its flange. The caller's `Form` doesn't list them; they are found from the body each time.
- **The flat.** `pattern` and `redraw_with` draw each cut as a hole, by its edges on the floor's face the viewer sees, for forms pressed into the drawn faces. The floor is parallel to the flat, so the shape is true.
- **A form pressed over holes already there (#2639).** An offset's raised plate is the sheet under it moved straight up or down, so a hole wholly under it keeps its shape. `form` cuts such holes again through the pressed plate, in a third subtract keyed apart from the piece, so the result is what cutting after the form gives, and `cuts` finds them as above. Wholly under is decided by booleans: the footprint less the plate's place in the sheet may reach nothing but the sheet's sides, and each wall reached must certainly lie in the sheet (`slab::face_within`) and be no earlier form's. Anything else, or a boolean that fails, is `FormOffFlange` naming a wall of the hole, as before. The walls get new names, so a reference to one from after the form needs making again.
- **Not taken on.** Other forms over a hole: a dimple's floor or a flat bead's top. Under a ramp or a curve the sheet stretches, and the hole has no true shape.
