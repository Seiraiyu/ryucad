## Base and edge flanges (decided in ryucad phase 16)

The design is document 346 in the Coxswain planning project `ryucad-ryukei`; this is its plan 16.A (phases 1 to 3).

- **Files.** `base_flange` (`sketch`, `loops`, `thickness`, `reverse`, a bent section's `depth` and `symmetric`, and the solid's settings: `radius`, `allowance` `{k_factor}` or `{deduction}`, `relief` `{kind, width?, depth?}`, `none` written as nothing) and `flange` (`target`, `edges` each a reference or `{edge, side}`, `angle` in `(0, 180 deg]`, `length`, `measured` `outer_mould` written as nothing, `inner_mould` or `tangent`, `position` `material_inside` written as nothing, `material_outside` or `bend_outside`, `radius` and `relief` the founder's unless written, `setback` 0 unless written, `ends` `{vertex, setback?, relief?}`), feature format 11, `doc::sheet_metal`.
- **Base flanges.** Always found a solid (`combine()` is `new`). Without `depth`, the sketch's closed loops extruded by the thickness under the feature's `OpKey`, named as the same extrude. With it, the sketch's one open chain walked from its end first in natural order, the material on its left (`reverse`: right), offset exactly into a closed profile (`sheet_metal::section`): each sharp corner between two lines takes arcs of `r` and `r + t` (the inner radius where it falls), each arc keeps its centre, arcs meet what they join tangentially (within `1e-9` rad); keys `ryucad.sheet\0<part>\0<entity>\0inner|outer`, `…\0<vertex>\0corner_inner|corner_outer`, `…\0<point>\0end`, `…\0<first point>\0loop`, so sizes rename nothing. Either must recognize (`ryukei::sheet_metal::recognize`, the default tolerance) at its own thickness (`thickness_mismatch`, ryucad's reason, not a kernel variant, else; a plate narrower than its thickness is usually refused by recognition itself first, as `sharp_bend`).
- **Edge flanges.** Act on their target as a shell does: edges, sides and end vertices resolved by stable name; an end vertex sets the setback and relief at whichever end of each listed edge it is (an agent can't see an edge's direction); radius and relief from the founder's file unless given (`invalid_param` at `/radius` when no base flange founded the solid). One `ryukei::sheet_metal::flange` call; the request's cancel is checked before and after it (the kernel's sheet metal calls take no `Work`). Origins `{feature, flange_of: <edge>, part: bend | flange | cut}`. The input hash adds the founder's `radius` and `relief` by value. A new angle, length or radius renames nothing; a setback cuts the base anew, so the base's cut faces and the bend's end walls take new names, while the bend's cylinders and the flange's sides keep theirs.
- **Corners with reliefs (#1464, v0.12.1).** Two flanges meeting at a corner clear when each end's setback passes R + t, plus the relief's width and depth when it has one: a relief belongs to the flange's footprint. `flanges_meet` names the first corner found, and the others set back the same way meet alike. Its hint says so (it named only R + t before). A second flange feature's `relief` reaches every end it sets back, so splitting four flanges into two features asks for no relief.
- **Refusals.** `sheet_metal_failed` (new code): `reason` (the `SheetMetalError` variant in snake case; `not_sheet_after` with `fault`, `bad_size` with `what`), `kernel`, `entities` (role, reference, kind, origin, or a name), `hint` for `bend_loop`, `bend_blocked`, `relief_needed`, `flanges_meet`, `not_a_flange_edge` and what isn't sheet metal. Kept in the disk cache as other kernels' refusals are (`failure_kept`). A flange's boolean is `boolean_failed`.
- **The report.** `sheet.get` (`ryucad sheet <part> [<solid>] [--rev]`, `schema: 1`): thickness, tolerance, `state` (`folded` in 16.A), `tree`, `cycle`, flanges' sides and bends (least inner face as `bend`, faces, radius, angle, direction, flanges, `developed_m` from the founder's allowance, `null` with a note where it can't be: no base flange, a deduction at a half turn). A solid that isn't sheet metal is `sheet_metal_failed`.
- **Protocol and CLI.** `feature.add`/`edit` take `allowance`, `relief`, `length` (or an extent of only a length: `--length`), `measured`, `position`, `setback`, `ends`, `sides`, and a base flange's `depth` (or a hole's blind depth: `--depth`); CLI `--k-factor`, `--deduction`, `--relief`, `--relief-width`, `--relief-depth`, `--measured`, `--position`, `--setback`, `--side EDGE=FACE`, `--end-setback VERTEX=LENGTH`, `--end-relief VERTEX=KIND[,WIDTH[,DEPTH]]`, `--no-ends`. A flange's target is the part's one solid, else its one sheet metal solid.
- **Git.** Textconv a line a field (`allowance = k_factor 0.44`, `relief = obround 1 mm × 1.5 mm`, `edges = … (side …)`, `ends[<vertex>] = setback 5 mm, relief tear 0.5 mm`); merges per key, `allowance` and `relief` one value each, `edges` and `ends` arrays; renumbering rewrites `sketch`, `target` and every reference.
- **Testing.** `doc::sheet_metal` and `sheet_metal` unit tests (sections against their areas, refusals, resolution, the founder's hash), `tests/sheet_metal.rs` (plates, an L, a U and a Z against their sections, an L flange against its closed form, a tray bit for bit the kernel's own call, names across every size with a hole on a flange, refusals, the report), `sheet_metal_from_the_cli` both ways, `sheet_metal_recomputes_as_from_nothing`, the `sheet_metal` and `sheet_metal_report` golden sections, the `feature` fuzz target's seeds and the `merge` target's `0xf0` mode.

## Unfold, refold and the flat pattern (decided in ryucad phase 16)

The design is document 346 in the Coxswain planning project `ryucad-ryukei`; this is its plan 16.B (phases 4 to 6).

- **Files.** `unfold` (`target`, `fixed` a side face of the flange held still, `only` the bends to unfold each by any of its inner or outer faces, `allowance` the founder's unless written, `bends` overrides `{bend, k_factor | deduction | allowance}`) and `refold` (`target`, `unfold` an earlier unfold of it with no refold between, `only` bends its unfold unfolded), feature format 14, `doc::sheet_metal::UNFOLD_FORMAT`; base flanges and flanges stay 11. Both act on their target; the request names an unfold's fixed face `fixed_face` (CLI `--fixed-face`), since `fixed` is an instance's.
- **Allowances.** `sheet_metal::allowance`: a K-factor as it is; an allowance as the developed length; a deduction `bd` as `2 (r + t) tan(θ / 2) - bd`, refused at a half turn (`invalid_param` naming the bend, hinting at its `allowance`) and where it eats the bend's whole length. `sheet.get`'s developed lengths come from the same function, bit for bit. A solid no base flange founded must give its unfold's `allowance`; folded, its `flat.get` and DXF give every bend its own.
- **Building.** An unfold recognizes its target, resolves `fixed`, `only` and overrides through the `SheetModel` (a face that isn't one is `invalid_param` at its pointer), and calls `ryukei::sheet_metal::unfold` under its `OpKey`; its `Made` carries a `rebuild::Flat` (the unfold, the kernel's `FlatMap` and `FlatPattern`, each unfolded bend's faces, whether it was partial), in memory and in the disk cache entry after the import report, written only when there is one, so no other entry's bytes moved. Its input hash adds its founder's allowance by value. A refold reads its unfold's `Flat` and calls `refold` on the solid as the chain left it; a name its target had keeps its origin, a face it split its parent's, and a new edge lying in the plane through a folded bend's axis at either of its ends is `{feature, bend_line_of: <bend>}`. A cut made in the flat across a bend line already splits its walls at the bend lines (the boolean keeps them), so its refold makes no new edge there and every name keeps the cut's origin. The request's cancel is checked before and after each kernel call. A bend loop's `bend_loop` refusal hints at a rip: a thin cut that opens the loop, then unfold again (the tests slit a flat wall of a closed tube). Writes check an unfold or refold whatever it references (`check_references`), so a refold of what isn't an unfold is refused when written.
- **States.** `sheet.get`'s `state` is `flat` while a whole unfold of the solid is in force (no refold of it since), `partly` while a partial one is or after a partial refold, else `folded` (`sheet_metal::unfold::in_force`).
- **The flat pattern** (`sheet_metal::flat`). Of a solid as shown: while an unfold is in force, `ryukei::sheet_metal::redraw` of the shown body through that unfold's pattern (cuts made in the flat show; the bend lines are the unfold's), and `fixed` or `bends` given then is `invalid_param`; otherwise the shown body recognized and unfolded whole in memory, nothing written. The session keeps the last 16 by the shown body's hash, the founder's allowance and each override by value (the bits they evaluate to: an allowance shapes no folded body, so a parameter it reads changes no hash), and `fixed`. `flat.get` (`ryucad flat <part> [<solid>] [--rev] [--fixed REF] [--bend REF=FORM:VALUE]`, `schema: 1`; `--bend` is read by the same parser as `feature add … unfold --bend`, `cli::bend_override`): the frame, box, loops (each segment's kind, its exact data in millimetres, its edge reference and a polyline at the display quality's chord) and bend lines with their notes.
- **Never less than the solid (#2246).** `flat::of`, the one way to a flat, refuses a solid missing what a failing feature makes: `export_failed`, with `failing` as a STEP export lists it. So `flat.get`, the DXF, `render --flat`, `mesh.get`'s flat, `forms.list`, a drawing with a flat view of it and a manufacturing package all refuse. The failing features counted (`missing::from_solid`) are those of the solid's chain and what the chain reads, any other naming the solid, and any whose file can't say what it acts on; and, since an insert shows its source as far as it built and doesn't fail, the same of every inserted solid read, at any depth and at the revision its insert names, each by its own part. A failure in another solid leaves the flat alone (STEP refuses the whole part). DXF takes no `skip_failing`, and the window offers none for it.
- **DXF.** `ryuformats::dxf`: ASCII AutoCAD R2000 (`AC1015`), built in memory, the same pattern the same bytes. `LINE`, `ARC` (counterclockwise; a clockwise segment written from its end), `CIRCLE`, `ELLIPSE`, `SPLINE` (knots, weights and control points as written), `TEXT`; layers `OUTLINE` (7), `INNER` (1), `BEND_UP` (2, `DASHED`), `BEND_DOWN` (4, `DASHED`), `BEND_NOTES` (7); notes `UP 90%%d R1 K0.44` (`BA<length>` for a developed length) 2.5 mm high above each line's middle; `$INSUNITS` and `$MEASUREMENT` from the unit (`mm`, or `in`); numbers as the shortest text that reads back. `export` takes `format: dxf` (or `.dxf`) with `solid`, `unit`, `notes`, `fixed` and `bends`; an assembly is `invalid_param`. The test reader is `crates/ryuformats/tests/common/dxf.rs`; `ryukei-bench`'s `dxf` test reads every DXF the tests write with ezdxf (devcontainer), audits it and checks each loop's area and bend line.
- **Renders.** `render --flat [SOLID]` draws a solid's flat body seen along its pattern frame's `z`, its `y` up, its bend lines dashed in `render::BEND_UP` and `BEND_DOWN` and, with `labels`, their notes, as the app's flat view will (16.C). `compare`, `frame` and `view` don't apply (`invalid_param`), nor a `section` or `explode` the request names; a participant's own planes and explode are left out.
- **Git.** Textconv one line a field: `fixed = plate/<hex>`, `only = f1/<hex>, f1/<hex>`, `allowance = k_factor 0.44`, `bends[f1/<hex>] = deduction 2.2 mm`, `unfold = u1`. Merges per key, an unfold's `allowance`, `only` and `bends` one value each. Renumbering rewrites `target`, a refold's `unfold` and every reference. `diff --model` gives an unfold whose result differs `flat: {from, to}`, each `{bends, box_m}`.
- **The bar.** ryukei's sheet metal bar enclosure (40 flanges, 2,000 holes) built through ryucad features and exported as DXF, on one thread (`tests/sheet_metal_flat_bar.rs`, release, `RYUCAD_BARS=1`, else ten times looser): rebuilt cold in 10.20 s against the kernel's own 6.86 s (1.49 times; bar 1.5 until #703, now 1.75: the rebuild also solves 2,200 fixed sketch points, builds the base flange and drills in two booleans against the kernel's one, and measured 1.56 times on bc2, quiet, 1.60 to 1.62 on cox-worker-2, and 1.62 and 1.66 on bc2 at load 5.7 and 4.2, 2026-12-15), the DXF in 0.017 s (bar 0.5 s), on bc2 (cox-worker-3: Intel Core Ultra 5 250K Plus, 18 threads, load average 0.9 to 1.5, 2026-11-08). The holes are sketched 1 mm above the sheet, as the kernel's own cylinders run from below it to above: with their tops flush on the sheet the 1,500-hole feature took 19 s against 7 s and the rebuild 3.3 times the kernel's (the flush-tool cost of #77, on sheet metal). The refolded drilled enclosure's DXF is exported too (its flat unfolded again, bar 2 s): 0.47 to 0.73 s on cox-worker-2 (AMD Ryzen 7 9700X, shared, load 5 to 12, 2026-11-11), #606 fixed on main by then.
- **Testing.** `doc::sheet_metal`, `sheet_metal::allowance`, `unfold`, `flat` and `report` unit tests; `ryuformats::dxf` against its reader; `tests/sheet_metal.rs` (a tray unfolded and refolded, a slot across a bend line in the flat refolded and checked clean, a partial unfold, deductions against the K-factors they equal, a closed tube's `bend_loop` and the rip that clears it, names across edits, `sheet.get` and `flat.get` of each); `unfold_and_refold_from_the_cli` and `flat_patterns_from_the_cli` both ways (with `export --format dxf` and `render --flat`); `unfold_cut_and_refold_recompute_as_from_nothing`; the `sheet_metal_flat` golden section (bodies, `sheet.get`, `flat.get`, DXF bytes and `render --flat`, one thread and four); the `feature` fuzz target's unfold and refold seeds over `w`, a bent section in its base; the `merge` target's `0xee` mode; the `export` target's DXF of seeded flats (`0xd5`).
- **Limits.** No gauge or bend tables, no automatic rips. A hole centred on a bend-line edge cut in the flat doesn't unfold either (the boolean is `uncertain`). Bend directions are the kernel's, seen from the side it draws: the golden tray's four read `down`. A cut whose corner lands within microns of a bend line it doesn't cross is refused `uncertain` at the refold (the kernel's limit). Bend-line origins are found from the geometry, since the kernel's imprint names can't be traced back to their bend from outside it.

## Flanges at a bend's end (decided in ryucad 42.A)

The design is document 1320 in the Coxswain planning project `ryucad-ryukei`; this is its plan 42.A (phase 1, issue #1465).

- **Behaviour.** A flange on an edge that ends on another bend's line (a tab on the end of a bent web) builds: the kernel notches that bend's end as deep as the flange trims the base (see `kernel-sheet-metal.md`, Bend ends). The notch's faces have the origin `{feature, flange_of: <edge>, part: bend_end}`. Nothing in the file changes; feature format 11 still.
- **Refusals.** `relief_on_bend` (`edge`, `vertex`, `bend`; `setback` in millimetres rounded up to the hundredth; the hint gives `--end-setback <vertex>=<setback>mm` or the automatic notch). A flange's `not_sheet_after` whose edges end on bends (`ryukei::sheet_metal::bend_ends`) gets a hint naming those ends and both remedies.
- **Blocked bend ends (#2243).** `flat` and `unfold` refuse plate left beside a flange's bend end as `bend_blocked`. The hint (`sheet_metal::unfold_refusal`) names the flange, every blocked end's vertex on it (`ryukei::sheet_metal::blocked_ends`; the refusal itself names one), and the two remedies: a setback with a relief at each, or the corners cut back to the bend line, with that depth (`r + t`, or `r` with the material outside). It says to set the ends in one edit and lists those the flange sets already, since `feature.edit` replaces all of `ends`: done one at a time, each edit would undo the last. It gives no setback or relief sizes: #2245's review found that fixed ones leave a post as wide as the sheet is thick on some small corners (`not_sheet_after`), or reach a neighbouring flange of a larger radius. Nor does it give the depth where a flange runs another way: cut to one flange's depth first, a 6 mm chamfer at 2 mm and R2 keeps a post as wide as the sheet is thick, which breaks the other flange, while one cut to both depths unfolds. A bend no flange feature made gets a general hint.
- **Testing.** `sheet_metal/tests.rs` covers the reason, setback and hints. `tests/sheet_metal.rs` (`tabs_on_an_ls_web_ends_notch_its_bend`) builds #1465's own L (20 mm web and leg, 1.5 mm, R1.5, 445.8 mm) with 16 mm tabs on both web ends. It checks the volume against the closed form (trim, notch, bend and straight), a `bend_end` face, three bends in `sheet.get`, and an unfold with three bend lines in `flat.get`.

## Forms (decided in ryucad 42.B)

The design is document 1320 in the Coxswain planning project `ryucad-ryukei`; this is its plan 42.B (phases 2 to 4, issue #1508). The plan is document 1328.

- **The file.** `form` (`doc::form`, feature format 29) holds:
  - `target`, `sketch` and `points` (sketch point IDs);
  - `shape`, either `lanced_bridge` (`length`, `width`, `height`, `ramp` `{angle}` or `{length}`, and `kerf`, 0.1 mm unless written) or `dimple` (`diameter`, `depth`, `angle`, 90° unless written, and `hole_diameter`);
  - `rotation`, which turns every place's length from the sketch's `x`;
  - `direction`, `up` written as nothing, or `down`;
  - `radius`, the founder's unless written.

  The shape is `shape`, not `kind`, because `kind` is every file's header. There is one `rotation` per feature, because points are plain IDs to the protocol and renumbering. The owner accepted both on question 1824.

  A pattern of forms keeps its own format: a file's format is worked out from that file alone (writes, the merge driver, validation, canonical round trips), and a pattern's file doesn't say what its seeds are. Its seed form's file, at 29, is what stops a ryucad from before forms reading the part (`an_older_reader_refuses_a_formed_part_through_its_seed`). This is design 1320's seventh departure, the owner's call in the review of #1521.
- **Building.**
  - One kernel `form` call per feature or pattern, under its `OpKey`. Each place is keyed `ryucad.form\0<part>\0<feature>\0<point>`; a pattern's instance takes the pattern's instance key.
  - Origins are `{feature, form_at: <point>, part: form | cut}`, and a pattern's add `seed` and `instance`.
  - A solid's forms are read from its faces' origins whenever they're needed (`form::site_refs`: the piece's faces grouped by place). Nothing goes in `Made` or the disk cache. Every feature that keeps names keeps forms: unfold, refold, patterns and splits.
  - A mirror's copy (`{feature: m, mirror_of}`) carries its source face's form origin in `form`, so the copy holds the forms too, each keyed under the mirror (`p/m/d/p1`), as far as a chain of mirrors goes (`form::form_origin`).
  - Flanges, unfolds, flats and the sheet report recognize with them.
- **Patterns.**
  - A pattern repeats forms linearly or circularly, never mixed with other seeds. Mirror and fill patterns are refused `invalid_param`.
  - An instance the kernel refuses as off its flange or meeting another form is skipped with `feature_no_effect`. With every instance skipped, the result is `operation_no_effect`.
- **Frames and marks.**
  - A form's frame comes from its own faces (`form::frame_of`): a dimple's axis from its cone and tori, and a bridge's middle from its vertices across its bends' axes and along its length. It stands up or down as seen from the plane it is measured on.
  - Marks (`FlatOf::marks`) are drawn in the pattern's frame from the file's sizes:
    - a dimple's rim circle and pierced hole;
    - a bridge's footprint and two lances on the kerf's centre;
    - a note: `BRIDGE 25×6×5 UP` or `DIMPLE ⌀12 ↧2.5 90° DOWN ⌀3 HOLE`.
- **Where marks show.**
  - **`flat.get`** gives `forms` (`ref`, `shape`, `direction`, `note`, `centre_mm`, `outline_mm`, `lances_mm`) and each pierced hole as a loop `{outer: false, form}`.
  - **DXF** (`ryuformats::dxf::write_with`) adds the layers `LANCE`, `FORMS` (dashed) and `FORM_NOTES`, only when there are marks, so a flat without forms keeps its bytes.
  - **`render --flat`** draws outlines dashed (`render::FORM`), lances and holes solid (`render::LANCE`), and with `labels` the notes.
- **The reading.** `forms.list` / `ryucad forms PART [SOLID] [--csv] [--rev]` gives each form's:
  - `ref`, `feature`, `shape`, `direction` and `note`;
  - `centre_mm` and `axis` on the folded solid;
  - `flange` and `faces`;
  - `clearances_mm`: the least distances in the flat to a bend line, the outline, a hole and another form, measured between polylines at the display chord (`chord_mm`), `null` where there are none.
- **Git and the app.**
  - Textconv flattens a form one line a field.
  - The merge driver takes `ramp` as one value.
  - Renumbering follows `sketch`, `target` and `points`.
  - The app shows a form with its own glyph and panel (#1510, ryucad 44.E; ryucad-app.md, Sheet metal in the app).
- **A fix on the way.** `sketch.edit` reached an `unreachable!` for a base flange's sketch (the arm listing what sweeps and holes name). Base flanges and forms are in it now.
- **Testing.**
  - The `formed_flat` golden section (ryucad's `rebuild.txt`) holds a plate with a pierced dimple and a patterned bridge: its rebuild, sheet report, flat, forms list, CSV and DXF, each the same on one thread and four.
  - `tests/forms.rs` covers:
    - a dimple and a bridge;
    - a formed plate flanged, unfolded and flattened;
    - a pattern;
    - marks in `flat.get` and DXF;
    - `forms.list` against the closed-form rim;
    - #1508's acceptance tests 1 (ten bridges, twenty lances), 3 (a bridge pressed down clashes in `interference` and `check`, not once deleted) and 4 (a size edit, a moved point, a delete back to the plate's faces);
    - a base flange's sketch edit;
    - a mirror's copy keeping its forms.
  - Unit tests cover the file, `Feature::Form`, the CLI's flags, frames, textconv, merge and renumbering.
  - The fuzz seed `feature/4b8ad0ca…` has its regression test.

## Louvres, extruded holes and one-sided bridges (decided in ryucad 42.C)

The design is document 1320 in the Coxswain planning project `ryucad-ryukei`; this is its plan 42.C (phases 5 and 6, issue #1508). The plan is document 1332.

- **The file.**
  - `shape` gains `louvre` (`length`, `width`, `height`, `kerf`, `open_side`) and `extruded_hole` (`diameter`, `height`).
  - A bridge takes `open_side` too. Written as nothing, it is lanced on both sides.
  - Still format 29: forms weren't released before 42.C, so no format moved.
  - The field is `open_side` (`--open-side left|right`), not `open`, which is already a shell's open faces in the protocol and the CLI: design 1320's departure 8, the owner's on question 1832. A louvre must say it.
- **The pilot.** `form::pilot` uses `ryukei::sheet_metal::pilot_radius` with the founder's allowance for a quarter turn (`K` 0.5 without a founder, or where its deduction doesn't apply). A pilot that closes up is refused before pressing as the kernel's `BadFormSize { Height }` (`sheet_metal_failed`, `reason: bad_form_size`, `what: height`). A pattern needs no check of its own: its seed was refused first.
- **Frames** (`form::frame_of`, which no longer takes a radius).
  - A louvre's and a one-sided bridge's frame has its `y` towards its lanced side, whichever side the file says.
  - A louvre's bends run along its length. Its centre is `louvre_end` back from its cheeks' walls on its tip's side; its lead's ends lie on the cut's walls, so they are no faces of its own.
  - A one-sided bridge's strip is the span every bend face covers. The far sides' cylinders run on over its cheek; the near sides' don't.
  - Two-sided bridges and round forms keep 42.B's arithmetic: `formed_flat` didn't move.
- **Marks.**
  - A louvre: its footprint, one lance on the kerf's centre at `end − kerf/2` between its cheeks, and `LOUVRE 20×6×3 UP`.
  - An extruded hole: its rim circle, its pilot as a flat cut (a loop `{outer: false, form}` in `flat.get`, `INNER` in DXF), and `EXTRUDED HOLE ⌀8×4 UP`.
  - A one-sided bridge: its footprint and one lance. Its note is a bridge's.
- **Testing.**
  - `tests/forms.rs` covers the closing pilot, marks and the pilot's radius against the closed form, and a louvre, a one-sided bridge and a collar listed with their centres and patterned.
  - The `louvred_flat` golden section shares `flat_of_forms` with `formed_flat`, factored without moving it.
  - The fuzz seeds `feature/ebada010…` (a louvre) and `feature/188060c7…` (an extruded hole) are pinned.

## Beads, offsets and flanged cut-outs (decided in ryucad 42.D)

The design is document 1320 in the Coxswain planning project `ryucad-ryukei`; this is its plan 42.D (phases 7 and 8, issue #1508). The plan is document 1340.

- **The file.**
  - `shape` gains `bead` (`width`, `depth`, `profile` `round` or `flat`, written only when flat), `offset` (`height`, `ramp`) and `flanged_cutout` (`height`).
  - A bead names its sketch entities in `path`, in order. An offset or cut-out names its loops in `loops`, one form per loop.
  - `points` and `rotation` are for point forms only. Still format 29.
  - In a request (`feature.add`, `feature.edit`), `path` is one string, `"l1,a1,l2"`, as the CLI's `--path` gives it. In the file it is a list. `--profile` is new; `--loops` is reused.
- **Places** (`form::places`) give each place's id, frame and chain.
  - A bead's chain is its entities' segments (`profile::segment`) joined end to end, each reversed where needed, at the place named by the path's first entity.
  - A loop's chain is the outer loop of its profile, at the place named by that entity.
  - A path that turns a corner is the kernel's `PathNotG1`, mapped to `sheet_metal_failed` with `reason: path_not_g1` and a hint to round the corners with tangent arcs.
- **Patterns** repeat path and region forms as they do point forms: the chain moves with the frame.
- **Where a form is now** (`motion_of` → `Fit`, a rigid motion or a mirror). It is fitted to its faces' axes: those of tori, spheres, cones and cylinders whose axes are parallel to the side's normal. `turned_about` gives a bead's path ends and every arc centre. forms.list puts a bead's centre at the exact middle of its path by length (`chain_middle`), and a region's at the centre of its outline's box.
- **Marks.** A bead draws its footprint and its path (`FormMark.path`, on FORMS in DXF); an offset its footprint; a cut-out its footprint and its pilot as a flat cut. Notes read `BEAD 6×2 R UP`, `OFFSET 3 DOWN`, `FLANGED CUT-OUT 3 UP`.
- **Acceptance 2.** A 300 mm bead along three entities, on a 400 × 100 mm plate, is one form with one note and its path, beside a flanged cut-out (`tests/forms.rs`).
- **Git.** Renumbering renames ids under `/path` as under `/loops`. Textconv and merges carry both, and `merge`'s fuzz target has a form mode (`0xe2`).
- **Performance.** A bead took about 25 s to rebuild in release, almost all of it the kernel's tangent union of its end caps (#1541). Since ryukei 37 the caps are glued: acceptance 2's 300 mm bead on a 400 × 100 mm plate rebuilds cold on one thread in 0.74 s on cox-worker-3. `forms_bar`'s `the_300_mm_bead_bar` holds it within 3 s; on `bars.yml`'s runner it read 0.846-0.851 s. Offsets and cut-outs take tens of milliseconds.
- **Tests in debug.** In CI's debug build, ryucad's tests that built a bead took 80–160 s against nextest's 300 s timeout, so they were ignored in debug. Since ryukei 37 they run in debug again, in 0.4 to 19.4 s each on cox-worker-3. `full.yml` still runs them in release too (`--test forms --test form_drawings`), with the forms bar.
- **Goldens.**
  - The `beaded_flat` section (sharing `flat_of_forms` with `formed_flat` and `louvred_flat`) holds an offset round a circle, a flanged cut-out and, since ryukei 37, a round bead along a line, round at both ends, flattened.
  - `flat_of_forms` takes its extra sketch ops as `extra`; the name no longer shadows the plate sketch's `ops`.
  - No other golden moved.
- **Fuzzing.**
  - The feature seeds for a bead, an offset and a flanged cut-out on `w` are refused typed, because `t` holds only a point.
  - The merge has a seed for its form mode.
  - sheet_metal has one seed, 36, which presses a form. It is one rather than two because under ASan every formed seed takes minutes (36: 95 s; 33: 481 s), and the nightly runs for 600 s.
- **The forms bar** (`tests/forms_bar.rs`, `RYUCAD_BARS=1` for the strict bars, release only). A 400 × 300 × 2 mm plate with 200 dimples and 100 lanced bridges, each from a seed patterned. On one thread, the part rebuilt cold must take at most 1.5 times the kernel's own two `form` calls on the same specs, and a warm `flat.get` at most 0.5 s.

  | Machine | ryucad cold | kernel | ratio (≤ 1.5) | warm flat.get (≤ 0.5 s) |
  |---|---|---|---|---|
  | cox-worker-1, load 8 (loose) | 72.47 s | 67.44 s | 1.07 | 0.009 s |
  | cox-worker-5 (Core Ultra 7 265KF), run 1, load 1.8 | 16.35 s | 15.11 s | 1.08 | 0.003 s |
  | cox-worker-5, run 2, load 1.8 | 16.35 s | 15.11 s | 1.08 | 0.003 s |
  | cox-worker-5, run 3, load 1.7 | 16.35 s | 14.88 s | 1.10 | 0.003 s |

  The cold time is measured on every run: a session opened in-process has no disk cache (only the daemon attaches one), so it rebuilds every feature. Its repeat to the hundredth is a deterministic one-thread workload; the bar now prints milliseconds.

## Open ends (decided in ryucad 45.A, design 1386)

- **The file.** A bead's `ends` (`[start, end]`, each `round` or `open`; written only when not round at both) and an offset's `open_along` (entities of its loops on a flange's edge; written only when it has some) are feature format 32 (`form::ENDS_FORMAT`; 43.C took 31); a form without them stays 29. `--ends KIND[,KIND]` (one kind for both) and `--open-along E5[,E6]`; `feature.add`/`edit` take `ends` and `open_along` as comma-separated text or a list. A bead's `ends` shares `FeatureFields.ends` with a flange's (a list of `{vertex, …}`): the form reads it as kinds.
- **The spec.** `ends` maps to `BeadEnd`; the path's start is its first entity's free end. `open_along` maps to chain indices by entity key; an entity on none of the loops is `invalid_param` at `/open_along/<i>`.
- **Origins.** An open face is `{feature, form_at, part: open_end}`; `site_refs` puts such faces in `Form.open`, the rest in `faces`, so every later feature recognizes the wall. Patterns' instances and mirrors' copies carry the part. Forms open on one wall share its face, which has one origin: the first place's, the others' keys in `also` (carried through the operation's splits and merges from the target's open faces), and `site_refs` gives the face to each of them.
- **Fitting.** A form with open ends is fitted to its vertical axes and to each mouth's middle on its open faces (the path's end, or an open stretch's middle); a straight bead open at both ends has only its mouths.
- **Marks.** `FormMark.open` lists the footprint's sides on the blank's edge, which the DXF, renders and `flat.get` (`open_sides`) leave undrawn; `flat.get` adds `ends` and `open_along` when not the defaults. The note is unchanged.
- **`forms.list`** gives `ends` and `open` when not the defaults; `clearances_mm.edge` leaves out the outline's segments on the lines the form is open through (the flat's own open faces name them).
- **Hints.** A closed end or ramped line lying on a wall square to the path is refused `form_off_flange` as before, its hint the flag that opens it (`--ends open,round`, `--open-along s1`). A strip drawn along the edge usually has square corners there, which the ramp can't turn: it is refused `path_not_g1` before the edge is reached, and that refusal gets the `--open-along` hint too.
- **Git.** `ends` and `open_along` merge as one value each; renumbering follows `open_along`'s entities; textconv writes them as lists.
- **Goldens.** ryukei's `open_ends` and ryucad's `open_flat` sections are new; nothing else moved.

## Square and ramp ends (decided in ryucad 45.B, design 1386)

- **The file.** `End` gains `square` and `ramp`; a bead's `ramp` (`{angle}` or `{length}`, as an offset's) is there exactly when an end is a ramp, else `invalid_param` at `/ramp`. Still feature format 32 (`ENDS_FORMAT`): no release held 45.A's format when 45.B merged, so its kinds needed none of their own.
- **The spec.** A ramp's run is the depth over the angle's tangent, or its length; an angle of 90 deg or more runs no way and the kernel refuses it as the form's ramp.
- **The CLI.** `--ends KIND[,KIND]` takes round, open, square or ramp; a ramp end takes `--ramp-angle` or `--ramp-length`. Editing a bead's ends to hold no ramp drops its `ramp`, and an empty `--ramp-angle` or `--ramp-length` (`{"angle": ""}`) clears it. A square or ramp end after an arc is led out instead (see below; until ryucad 52.F it was refused).
- **Fitting.** A square or ramp end has no vertical axis: `turned_about` names the points past it where its level end bends' middles lie (`ryukei::sheet_metal::bead_end_axes`), and `motion_of` puts a vertical line through each level cylinder's middle along its axis. A fit's height follows the axis it found; callers project onto the side.
- **Marks, lists and Git.** `flat.get`, `forms.list` and marks write the new kinds as they write `open`; the outline is square across the end. `ends` and `ramp` merge as one value each; textconv writes `ends = ramp, open` and `ramp.angle = 30 deg`.
- **Goldens.** ryucad's `bead_ends_flat` section is new; nothing else moved.

## Bead ends after an arc (decided in ryucad 52.F, design 1524, #1715)

- **Behaviour.** A bead's square or ramp end right after an arc builds: the kernel runs the path on straight along the arc's end tangent before the end (a sheet's thickness, and a ramp's back besides; see `kernel-sheet-metal.md`, Paths ending in an arc). So the bead reaches past the drawn path there. The file is unchanged; format 32 still.
- **The warning.** `bead_end_led_out` (question 2142), one per led-out end, from `ryukei::sheet_metal::bead_lead_outs` (`form::led_out`). Its details are `part`, `feature`, `form` (the place), `end` (`start` or `end`), and `length_m` with its `length` in the project's unit. A pattern's instance's warning adds its `seed` and `instance`. `form::arc_end_hint` is gone with the refusal: no `length` refusal tells a path to end in a line now.
- **Testing.** ryukei's `square_and_ramp_ends_close_a_path_ending_in_an_arc` covers round and flat square ends and flat ramps, up and down, with the arc at either end. Each case is sound and inside its footprint's box, and `a_lead_out_is_a_thickness_and_a_ramps_back` checks each length. ryucad's `a_square_end_after_an_arc_is_led_out_and_warned` (`tests/forms.rs`, release only like the other beads) checks the warning and its `2 mm`. `a_length_refusal_away_from_an_arc_has_no_line_hint` still holds. No golden moved.
