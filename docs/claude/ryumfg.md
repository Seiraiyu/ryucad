## What ryumfg is (decided in ryumfg 0)

The design is document 1809 in the Coxswain planning project `ryucad-ryukei`; its evidence is reports 1814 and 1817.

- **What it does.** ryumfg judges whether a mechanical part can be made by a named process: sheet metal, CNC machining and additive. It serves agents first, so its answers are findings in JSON; painting them in the app comes after. Boards are ryudfm's, and tools and machines are ryucam's.
- **Where it lives.** A `ryumfg` crate depends on `ryukei` only. ryucad knows a part's holes, bends and forms from its features and passes them in as plain data. It reads the process from `manufacture.json`, and there is no second process field.
- **Certified verdicts.** Each check answers fault, clear or `cannot_say`. A bound that straddles the limit is `cannot_say`, never a guess, and a check never calls a part clear when some of it went unjudged.
- **Sources.** A check without a source doesn't ship. Each limit records its value, URL and the date read, as facts, never as copied text or tables. Handbooks and paid standards aren't used. Shops are named only for JLCCNC and JLC3DP, beside a generic profile.
- **What a limit can be.** A number, a formula (`depth / 10 + 0.5 mm`) or a table by thickness or size, which says what happens between its rows and in its gaps. Shops publish a least value and an advised one: the first is an error, the second a warning.
- **One finding per cause.** Raw results are folded by the features involved and the measured value, which does most of the work. The four printed parts agents made gave 562 raw wall findings, folded by hand into 19 causes.
- **Findings and waivers** follow ryueda's: a waiver names its finding by code, part and stable names, with a reason, and holds only while the measurement is no worse than when it was waived.
- **Intent a process must state.** `print` says powder or filament (powder needs no supports, so overhang applies to filament only). `cnc` says milled or turned (a lathe cuts fins no end mill can).
- **Left out.** Pocket, rib and boss recognition; distances from a form, which no shop's page gives; flat-bottomed holes, which cost more but aren't a fault. Molding and assembly are held.

## Cases a rule gets wrong at first

- A relief notch beside a bend's end isn't a short flange.
- A hole another hole cuts into is still a hole, not an inner corner.
- Thread depth is measured against the thread's nominal size, not its tap drill.
- A motor pilot is a flat-bottomed hole on purpose.
- A flat ceiling is the worst overhang, not a face to skip. A face on the bed isn't one.
- `inspect` gives a plane's own normal, which points into the material on some faces.

## Wall thickness

- **Definition.** Two surfaces make a wall when their outward normals are opposite within an angle and material lies between them. The thickness is the diameter of the ball touching both. The answer states the angle.
- **The angle.** The probe used 20 degrees, and allowed either answer from 15 to 20. At 10 it no longer finds a wedge of exactly 10. A 45 degree lead-in isn't a wall at 20, so a snap's thin tip needs a check of its own.
- **The margin on "clear".** The probe called a wall clear from 99 % of the limit, so one up to 1 % under the limit could pass. That is a setting of the probe, made to save time, and it breaks the rule on certified verdicts above. The product chooses its own margin and states it in the answer. "No wrong verdict" and the undecided shares here are for that 1 %. Rerun at 0.1 % and 0.001 % on all 153 rows, no separate wall had slipped through; on four rows the edge of a place already reported had. A smaller margin leaves more undecided: 12.3 % of `nist_ftc_11` at 0.1 %.
- **Method kept: opposed points on the certified mesh,** by pairs of triangles, so one face against itself (a pin) and faces that meet (a wedge) need no special case. Pieces near the limit are split and meshed finer; what is left is undecided. It gave no wrong verdict on the seeded parts and the same bytes on 1 and 8 threads.
- **Count the edges' tolerance, flat faces included.** On an imported body a mesh corner on a tolerant edge can be off its surface by that tolerance (11.8 micrometres on a flat face of `nist_ftc_07`). Leaving it out can give a wrong "thin" or a wrong "clear". It gave one wrong "thin", at the 0.001 % margin; no result at 1 % changed once it was counted.
- **It missed its speed limit:** slower than the body's own self-intersection check on 75 of 153 rows. Give it a budget in seconds instead, since on small parts that check takes hundredths of one. The time goes where walls sit close to or below the limit over large curved areas. A wall exactly at the limit can't be decided cheaply: `nist_ftc_11`'s rings are 3 mm thick, and at a 3 mm limit 8.9 % of it stays undecided.
- **Rejected:** the largest ball at every mesh point, which was never built: speed was the pairs' main miss, and the ball costs more; `measure::thin` as it is, which compares pairs of faces and reports chamfers as walls.
- **Test points go inside.** A midpoint on a thin feature's end face is on the boundary, not inside: move it inward before asking.

## Tool access

- **Definition.** A point is reached from a direction by a flat end mill when the tool can stand within an allowance of it, cutting no deeper than that allowance, with its holder clear. The probe used 0.1 mm and a 25 mm holder.
- **Method kept: a grid, then one exact position.** A grid of heights, an upper and a lower bound per cell, settles most of the surface and proves what is blocked. For each piece left, the tool is stood against it and that one position is tested exactly against nearby triangles, which proves it reached. Faces that surely point away are blocked by their angle.
- **Rejected:** the grid alone, which needs 0.05 mm cells and is too costly on large parts; rays, which can only prove a face blocked.
- **It missed its speed limit:** 8 of the 10 NIST parts took more than 5 seconds. Times are elapsed, on four threads of a shared box (cox-worker-4). The agents' blocks and covers, up to 90 mm, took 1 to 3.2 seconds with about 1 % undecided. The NIST parts, up to 800 mm, took 1.9 to 125 seconds (5.7 to 232 CPU seconds in all) with 0.6 to 7.7 % undecided.
- **Where the time goes.** Curved faces become hundreds of thin triangles, and blocked strips try every position before giving up. Work face by face and remember positions already tried.

## Seeded parts and the agent round

- **`crates/ryucad/tests/corpus/mfg-parts`** holds eight pairs of parts: each `-bad` one breaks a limit by a known amount, and its `-good` twin has the same features at sound sizes. `mfg_parts.py` builds them through the CLI.
- **`mfg-parts.truth.json`** gives what each measures. Its numbers must hold for the part itself, not only for the script's sizes: check a new row with `inspect`, `sheet` and `flat`. A `-good` part must have no unlisted fault.
- **`the_seeded_faults_name_what_the_project_has`** (`cargo test -p ryucad --test corpus the_seeded`) checks that the file names parts and features that exist, that twins carry the same checks, and that every fault is in a `-bad` part.
- **`scripts/mfg-round`** prepares a folder for one agent session: an empty project, a `ryucad` that logs its calls, the skills and a brief that names the shop and process but never mentions manufacturing limits. Read each transcript before counting its session.

## Limits, verdicts and hole rules (decided in ryumfg 1.A)

The design is document 1820, the plan 1823.

- **Who does what.** `ryumfg` holds limits (`limit`), verdicts (`verdict`), plain facts (`hole`), rules by process (`rules`) and folding (`fold`). ryucad's `mfg` holds the rest: `formula` lowers a profile's text to a limit, `profile` reads and overlays profiles, `facts` measures the part, `request` answers `mfg.check` and `mfg.profiles`. ryumfg names no shop.
- **The catalogue** (`crates/ryumfg/catalogue.json`) is the 42 checks with each published limit, its page and the day it was read. Nothing reads it at run time. `no_limit_ships_without_its_catalogue_row` holds every built-in limit to its row, so a changed limit changes both. It calls the depth rule `hole_depth_ratio`.
- **Formulas are bounded, so they are restricted:** sums, `min`, `max` and a multiple of a variable, in which a larger variable never lowers the limit. Anything else is `invalid_document` when the profile is read. `Expr::root` gives the tree without exposing the parser's own types.
- **A table** says what happens between its rows (`next_up` or `cannot_say`). A `null` row is a gap the page leaves, and the answer there is `cannot_say`.
- **At a limit is clear,** to the kernel's linear resolution. The answer gives it as `allowance_m`.
- **A profile replaces its base check by check,** never limit by limit, and each limit remembers which profile it is from. JLCCNC publishes no hole depth and no smallest drill, so those come from `generic`, as warnings that name it.
- **Generic limits are always advice.** JLCCNC words its thread limits as advice and its corner radius as the least it makes, so breaking that one fails the command. `request::against` takes a profile of the caller's, which is how other failing paths are tested.

**Holes**

- **Depth is measured on the finished body,** from where the drilled wall begins to where it ends along its axis, with its edges' tolerance. `holes::list` gives the depth from where the hole was placed, which is too long once a later cut takes its top. A hole crossed by another keeps its whole depth. Its ends come from its exact edges when every curve known only within a bound lies between them (`facts::ends`): the wall's own extent is good to 1e-4 of its size, about a micrometre, which left a crossed hole exactly at a limit unsaid.
- **A thread runs from the top of the wall that is left to its depth.** The plain length below it is judged only when there is material past the drill's point.
- **A hole no feature made** (an import's, a circle cut) is a group of touching inward cylinders on one axis, one circuit of whose outline goes right round it. Its thread is unknown, and the answer counts such holes instead of judging them.
- **Walls on one axis are taken together** (`facts::opened`). A bore slit through both sides is two arcs of less than half a turn each, and the first version called such a part clear. If the arcs of one axis and radius don't fit in half a turn, or line up with a whole bore of their size, the answer is `cannot_say`. If they fit, they are a rounded corner or a slot's end.
- **Arc slots aren't holes** (`Passed::Curved`). The outer sides of curved slots about one centre go most of the way round it too. A wall is let go when there is material between most of it and its axis, proven by where the line between them crosses the body's faces (`facts::crossed`), any of them: a ring fitted against the wall closes it as surely as a post. Only whether the wall itself is there at that height is asked of the wall's own faces. A line that can't be settled counts as clear of material. Probing at set radii missed a thin ring round a centre bore.
- **A wall no rule measures is `cannot_say`:** a taper under 60 degrees (its half-angle under 30), or a free-form surface that is straight along an axis and round, or has more than half a turn on one circle (a bore and its keyway on one face). Free-form faces are judged by their normals on a coarse mesh (`walls::fitted`), and one that can't be meshed is `cannot_say` too. A cone of 60 degrees or more is a drill's point, a countersink or a chamfer.
- **Text goes by its shape, never by its feature,** since an import has none, nor by its depth, since a shallow slit bore is as deep. Three rules let it go. `NotRound`: no circle holds more than half a turn of the wall within 0.2% of its radius, as one does a drilled wall. `Recess`: a whole round free-form pocket with a flat floor, shallower than it is wide, such as a dot or the inside of a raised `o`; a bore cut open isn't whole. The same pocket as a true cylinder is judged as a hole. `Curved`: the outside of an engraved bowl, with the letter's middle behind it. In Inter, JetBrains Mono and DejaVu Sans no letter's side reaches half a turn of a true circle.
- **What text can still leave unsaid:** a raised `C`, `G` or `c` of a font whose bowls are true circles (URW Gothic). Its inside is a round wall, open at one side, with nothing in it: the same shape as a slit bore. The message of a `cannot_say` names its faces, so an agent can see that it is lettering.
- **Only proof lets a wall go without a word** (`Passed::said`): a hole feature made it, a cone as wide as a drill's point, a ball, a ring that bends too much over its own length, a wall that turns under three degrees with all it touches, or material between it and its axis. The other reasons (half a turn or less, not round, not straight, a recess) don't prove that no drill made it, so every rule counts them in `not_judged`, touching walls as one place (`Holes::counted`). Three reviews in a row found a shape that a silent reason let through. A part's verdict is still `clear` over them.
- **Walls let go are looked at together first** (`facts::rings`, `walls::ring`). A bore just off round, two merged bores or an oval may be one spline face, several, or cylinder arcs on different axes. If touching walls go more than half a turn round, facing each other, as deep as they are wide, and their widest radius is within 1.35 of the narrowest, the answer is `cannot_say`. Depth alone never decides: shallow lettering and deep pockets far from round are counted.
- **Every inward curved wall is accounted for.** It is a hole's, or `unsure`, or in `Holes::passed` with the rule that let it go (`Passed`). `tests/mfg_walls.rs` holds seeded bores, whole and slit, round and 0.5 to 10% off it, and the committed STEP files to that, and checks each cylinder passed over as a corner by probing the solid around its axis. The NIST parts run in release only, in full.yml. A new reason to pass a wall over needs its own `Passed` value.
- **The thread rule counts walls that may be holes** in its `not_judged`, so it isn't `clear` over them.
- **Walls of one size in line with nothing between them** may be one drilling or several. Each one's depth then runs from its own length to the whole span, so it is `cannot_say` only where that matters. This is only for walls no feature made.
- **A solid missing what a failing feature makes** is `cannot_say`, naming the feature, and none of its holes are judged. So are sheet bodies and field bodies.

**Findings**

- **Faults fold** by rule, features, limit and measured values, each place held to its group's first place, so a chain of tiny steps can't join two sizes. `cannot_say` folds by rule and reason.
- **An ID** covers the code, part and names, and the length judged where a hole has two (thread and plain). For `cannot_say` it covers the rule and reason as well.
- **A part that states no process** gets `mfg_intent_missing`, whose fixes are requests to send as they are. A part that reads as a bent sheet is offered `sheet_metal` first; the test is `manufacture::bent`, the one `manufacture package` uses. Nothing is assumed.

**`manufacture.json`**

- **`method`** is `milled` or `turned` for `cnc`, `powder` or `filament` for `print`. A file with one is format 2; a file without stays format 1, byte for byte.
- **Changing the process** under a method that doesn't fit is refused: clear it, or give both in one request. A merge can still leave a bad pair, which `doctor` and `check` report as `invalid_document`. They say when the file is too new or doesn't parse, too.

## Corners and slots (decided in ryumfg 1.B)

The plan is document 1850.

**What a corner is**

- **An inner edge** is straight and sharp (a concave edge, `measure::edge_bend`) or straight and rounded (an inward cylinder of at most half a turn, smooth with the wall on either side, not a hole's). Pieces on one line with nothing between them are one, and the depth runs over all of them, through to the corner itself where a floor's fillet is in between.
- **A corner is where three inner edges meet,** or an inner edge of an opening right through. A mill leaves its radius on the edge it moves along, and the two others are made by its end. So one edge has to pass, and a floor's fillet isn't a fault. The spike's rule took every inward partial cylinder for a corner and called 20 to 66 of them faulty on nine of the ten NIST parts.
- **Access is a line of sight** from the edge's middle out of the part, both ways. It is told from the finished body, so an opening from another feature counts.
- **An opening right through** is found on the outline of the body cut across the edge: it is one when that outline goes round open space. The outline is traced from where the body's edges cross the plane, joined up face by face (`rings::Rings`), and the body itself is cut only where the trace can't say (a corner on the plane, a face it can't follow). A cut of a whole motor takes a second and there were hundreds. That cut has a fixed budget (`CUT`); after one that goes past it the body isn't cut again, and what the trace left untold is `cannot_say`, naming its faces. Every face on the way round has to agree which side the solid is on, and `the_trace_says_what_the_cut_says` holds the trace to the cut.
- **Edges that run alike are cut at shared heights** (`At::levels`), as far from the body's own corners as they can be.
- **Lines of sight are exact, but asked only of the faces near the line** (`facts::Skin`): a mesh rules the others out, grown by its chord, twice the loosest edge and the resolution, since a face may be that far from its triangles. A face that doesn't mesh is always asked.
- **What is in no corner** (a step's edge, a boss's foot, a curved inner edge) is counted in `not_judged`, and `inner_edge_radius` in `not_covered` says that no rule judges it.

**What it says**

- A corner is told by the edge that came closest, and of edges as close as each other by the first in space (`rules::before`), so an answer doesn't change when an import names the edges anew. One a tool may or may not reach is `cannot_say` unless another edge passes.
- **Closed at every end and sharp along all three edges is an error under every profile** (question 2644). No profile's limit is behind it, so `Raw::impossible` carries it. Any rounded edge makes it `cannot_say`: a T-slot cutter is wider than its shank and makes corners no straight tool reaches.

**What a slot is**

- **A gap** is two places on one body's faces, nearer than the limit, whose outward normals are at least 120 degrees apart, with the straight way between them within 60 degrees of both normals (`gaps::FACING`, `gaps::GLANCING`). Neither design 1820 nor plan 1850 gives an angle. The 120 degrees are the kernel's (`measure::thin`); the coxswain approved the 60, which errs towards reporting. A room of 2 degrees lies outside that limit, where the plan had the plain angle: a place found at 118 and 62 or better is reported with the angles measured (`Gap::lean`), a pair is let go only on proof that nowhere on it reaches 120 and 60, and what is still open is `cannot_say`. Hexagons and dovetails sit at exactly 120 and 60, and a certified bound can't settle a face lying on the limit. Two faces that only pass each other, such as neighbours in one plane or a step's two walls, are no slot. Pairs whose sides touch are one gap, told by its narrowest.
- **How wide it is there** is a tool's diameter, not the way across: the length of the way over the cosine of its angle with a side's normal is the largest ball that touches that side there with the other place not inside it. A tool has to cut both sides, so the width is the lesser of the two, by the normal nearest the way across (`gaps::across`; the coxswain's correction: the first version took the greater, which let real slots go). Design 1820 calls it the narrowest gap between two faces. The two differ across a slot's round end, where the way is a chord: a 3.4 mm slot with a full round end isn't a 2.9 mm gap, since a 3.4 mm tool cuts it. Where the two faces are nearest the distance itself counts too. A pair is let go only when the certified lower bound of its width, with how far either normal may turn counted against it, is over the limit (`gaps::Ask`). The finding gives the width it was judged by, and the distance when it is less (`Gap::straight`).
- **A wall hollower than the tool** can't be touched by it whatever stands opposite, so a pair with a wall hollow at radius r is asked about only under 0.98 of 2r (`Side::hollow`): a flat side of a 3.4 mm slot against the 1.2 mm round across from it is 3.12 mm by the rule above, which is the corner's doing and its radius's to judge. The 0.98 is because every way across a slot's round end is exactly 2r wide: one split into two faces would otherwise report itself, or sit on the limit where no bound settles it. The radius is the largest on the face, so that the limit is lowered least; a saddle or a torus is hollow more one way than the other, and a ball touches it by the tighter. Cylinders, cones, spheres, tori and pipes only; a free-form round, or a face not hollow all over, keeps the full limit. What faces the hollow from farther usually shows against the walls the hollow goes on to, which are asked about with the full limit, but it needn't: two hollows that face each other with nothing flat beside them don't. So such a pair joins a slot only when that slot is found and shares an edge with both its sides, and is counted in `not_judged` otherwise.
- **The mesh tells first, and only what is left is measured** (`gaps::At::gaps`). Every two faces whose boxes are near enough are held to their meshes. Either a place where they face each other is found, checked to be on both faces with the faces' own normals (`Side::faced`, `Side::pinch`), or it is proven that they only pass each other. The plan had `measure::thin` measure every near pair first: 155 s on the Stealthburner's body, nearly all of it for walls that meet at an angle.
- **The proof cuts pieces on the face itself** (`Side::cut`): each half's corners lie on the surface, and `Surface::derivative_bound` over its own parameters bounds how far its normal turns, so the bounds tighten with every cut. A piece keeps its parent's rates, since bounding the derivatives again at each cut took minutes, and holds its own certified distance from the face rather than the mesh's. On the face's rim it is cut at the middle of the edge there, and how far the face goes on past it comes from the edge curve's own bound (`Rim`); a chord's 0.1 mm there left hundreds of pairs untold. A finer mesh alone didn't help, since small pieces lose the mesh's own promise about their turn.
- **Two faces may face each other somewhere other than where they are nearest.** The width given for such a place is an upper bound, so the message says "at most". The narrowest pairs of each slot are then measured by the kernel.
- **The limit departs from design 1820** (question 2643), which gave 2 mm under both profiles. That is the smallest tool in a table on JLCCNC's page, not a slot limit, and the page's own 0.5 mm corner needs a smaller cutter. The generic 3.175 mm is SendCutSend's smallest machined cutout, as advice, and JLCCNC falls back to it. `no_limit_cites_a_page_for_a_tools_size` keeps tool sizes out.
- **At the limit is clear** between flat sides, to within the resolution. Two rounds across from each other in a slot a few hundredths of a millimetre over the limit, or at it, may be `cannot_say`: every chord between them is nearly as wide as the slot, and the proof runs out of its cuts (`gaps::CUTS`).
- **Two faces that go straight one way are asked by their cross-section first** (`Side::asked`): walls and the rounds along them. The way across is no shorter than it is there and goes no farther along either normal, so what the cross-section hasn't, the faces haven't. A 0.33 mm slot 22 mm long with a round at each side of its floor ran out of 262,144 cuts otherwise, every one along the slot.
- **Nothing dear is done where it can't change the answer** (`gaps::At::measured`): a pair that can't be told beside a slot already found joins it, and how near its faces may be is the lower end of the slot's width; and the kernel measures a pair only when the mesh hasn't shown already that where they are nearest they don't face each other.
- **A piece is cut where it tells most** (`Piece::worst`): along the way its normal turns, or goes along either normal or the way across. Cutting the longest side first spent it all on the height of a wall.
- **Left out:** a hole's own walls; two walls that close in on one rounded corner, which its radius judges (counted in `not_judged`). A slot's round end joins sides that run alongside each other, so it stays a slot. Walls that meet in a sharp line have no width and are the corner rule's.
- **A pair is let go only by proof**, and one that can't be told either way is measured where it is nearest; what that can't settle is `cannot_say`. A free-form face is held against itself the same way.
- **A triangle too small for the mesh's own angle test** takes its turn from `Surface::derivative_bound`. Every triangle of a small free-form fillet is like that, and giving up on them left 67 places on three NIST parts as `cannot_say`; none of them faced anything.
- **The search goes by groups** (`gaps::Node`): a box and a cone of normals for each, so whole groups are let go at once. Listing every near pair took 91 s on `nist_ftc_07`; this takes milliseconds. `groups_let_go_only_what_every_pair_lets_go` holds it to testing every pair.
- **Only the faces asked about are meshed** (`mesh::tessellate_faces_with`), and the free-form ones once for the hole rules and the slot rule.
- **Sides that aren't parallel planes or on one axis** are measured on a mesh, to about a micrometre either way, so a slot within that of its limit is `cannot_say`.

**Both**

- **They are for milled parts.** A turned part is `not_applicable`. A part that says no method is clear when it would be clear milled, else `cannot_say` once for both rules, with the request that says each method.
- **How many places nobody judged stands beside every verdict:** `not_judged` in the part's row, and in the message.
- **A session keeps what it measured** (`facts::Cache`), by the solid's body, its name prefix, the slot limit, and what the holes' features say. Nothing in it can go stale, and the oldest of 1,024 goes first. `tests/mfg_bar.rs` holds a first check to 1 s and a repeat to 50 ms.

**Held on real parts**

- **The NIST files carry the same raised lettering,** so five of them show the same 14 sharp corners and five show the same slots of 2.99 to 3.16 mm between letters. The counts are right.
- **`mfg-nist.txt` and `mfg-switchwire.txt`** (`crates/ryucad/tests/corpus`) record what the whole check says of each part of the NIST files and of the pinned Voron Switchwire: verdicts, counts and reasons, no geometry (the Voron files are GPL-3.0). A changed line fails until the table is written again with `UPDATE_MANIFEST=1` and reviewed.
- **The Switchwire's check stops after ten minutes** (`RYUCAD_MFG_CAP`, in seconds), because `devcontainer-assemblies` has little time to spare. Parts it didn't reach are named as `not reached`, which is neither a pass nor a change, and they keep their lines.
- **Many Voron parts are printed or bought.** Judging them as `cnc` holds the geometry code and says nothing about the parts.
