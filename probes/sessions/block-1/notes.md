# Manifold block and motor mount

## What to order (`out/`)

| File | What |
|---|---|
| `manifold-block.step`, `manifold-block.pdf` | The block, RM-001, 6061-T6, about 149 g (at 2.70 g/cm3) |
| `pocket-cover.step`, `pocket-cover.pdf` | The cover, RM-002, 6061-T6, about 9 g |

Send each PDF with its STEP file: threads and tolerances are on the drawings. The STEP models threads as tap-drill holes.

**Screws to buy:** 4 x M3x12 socket head (motor), 4 x M2.5x8 flat head, 90 deg (cover), 2 x M5 socket head (26 mm of grip under the head, so M5x35 gives 9 mm beyond the block).

## What it is

Axes: x along the 90 mm length, y across, z up from the bottom face. The block is an L: an 8 mm motor plate (x 0 to 44.5, 40 high) and a body (x 44.5 to 90, 32 high). "Top face" for the ports and the M5 heads is the body's, at z = 32. The motor bolts to the y = 0 side; supply and cable are on the x = 90 end.

| Feature | Size | Why |
|---|---|---|
| Envelope | 90 x 60 x 40 | At the limit; 40 is needed for the 31 mm bolt square |
| Supply | M5x0.8-6H, 6 deep; 4.2 drill, 42 deep | The passage is the tap drill run on: one straight hole, no cross-drilling to plug |
| Outlets | 4 x M5x0.8-6H, 6 deep, 11 mm pitch; 4.2 drill, 9 deep | In line over the supply passage. 11 mm suits fittings up to about 10 mm across |
| Motor holes | 4 x 3.4 clear, 31 mm square | **Clearance, not tapped:** a NEMA 17's own face holds the M3 threads. M3x12 through 8 mm gives 4 mm in the motor |
| Motor centre | x 21.5, z 21.3 | Keeps a 42.3 mm motor 0.15 mm above the mounting surface; it stands about 2.5 mm above the plate's top |
| Pilot | 22.1 dia, 2.2 deep | 22 x 2 nominal plus clearance, so the motor seats on its face |
| Shaft hole | 8 dia, through | 1.5 mm clear all round; the shaft comes out into open space |
| Pocket | 42 x 26, R2.5 corners, 14.5 above the cover | 1 mm a side lets the module's square corners clear the cutter radius |
| Cover | 29.7 x 55.7 x 2, in a 30 x 56 x 2 rebate | 0.15 mm gap a side. Rebate +0.1/0 and plate 0/-0.1, so it can't stand proud |
| Cover threads | 4 x M2.5x0.45-6H, 7 deep | Countersunk so the heads are flush |
| Cable slot | 10 wide, 2.5 clear above the cover | Open at the bottom for the last 3 mm to the end face: cut in the same setup, and the cable lays in |
| Mounting | 2 x 5.5 through, 10 counterbore 6 deep, 44 apart | A 5 mm head sits 1 mm below the top |
| Weight | Open corner behind the motor plate, two steps in the top, a notch underneath | 55 cm3 left of the 216 cm3 envelope |

Thinnest places: 1.5 mm beside the upper motor holes, 2 mm outside the cover rebate, 2.2 mm at the blind end of the air passage, 2.5 mm over the pocket. The air passages are nowhere near the shaft hole: it is in the motor plate, they are in the body.

## What I checked

- `ryucad check` passes on the block, the cover and a fit assembly (`fit`).
- `ryucad interference fit`: none between block, cover, a 42.3 mm motor with pilot and shaft, a square-cornered 40 x 24 x 14 module and an 8 x 1 cable. The nearest gap to the module is 0.25 mm. Screws and air fittings were checked by arithmetic, not modelled.
- `check --holes` reports 4 errors: the outlets breaking into the supply, which is intended. Its 17 warnings are edge distances under one diameter; I accepted them.
- Both STEP files imported into a scratch project (`verify/`) as one solid each, with matching volumes.
- I looked at renders of the block, a section along the air passage and the bottom of the assembly, and at both drawings. The block's PDF was rendered as a PDF; the cover's sheet was viewed only as ryucad's own render.

Not checked: strength, air leakage, JLCCNC's own rules or quote, or a real module's or motor's dimensions.

## Assumptions to confirm

- The motor's tapped holes are at least 4 mm deep (4.5 is usual).
- The module can sit with 1 mm of side play; pad it if it must not move.
- Ports take small M5 fittings that seal on the face.

## What got in the way in ryucad

- **Orange arcs in the PDF.** ryucad can't decide the visibility of the outlet edges in the top view and prints them orange (`drawing_view_uncertain`). I found no way to turn this off, so note 9 on the drawing explains it.
- **A section through a drill tip fails** ("non-manifold"). Section A-A is cut 0.1 mm off the passage centre instead.
- **A section view given `at` fails** with an `internal` error; `offset` works.
- **`check` is slow and blocks.** The first run took 190 s, and other commands on the project waited while a check ran.
- **`check --holes` can't be told** that two holes are meant to meet.
- `drawing edit --ops` doesn't take `@file`, though `sketch edit` does. How to set `general_tolerance` isn't in the help; an op with no `id` works.
- Dimension offsets are measured from the picked entity, not the view, so rows had to be worked out by script. The lint still scores the block's sheet 0, for crossing extension lines and one closed chain; no text overlaps.

## Other things to know

- `gen/` holds the scripts that wrote the ryucad batches and drawings, `img/` the renders, `chk/` check output.
- By mistake I first wrote two script files to `{DIR}`, outside this folder. I moved them here and removed that empty folder.
- Nothing was committed.
