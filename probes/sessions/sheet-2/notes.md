# Controller enclosure, 5052 aluminium, 1.5 mm

## What to order

| Part | Files in `out/` | Flat size | Bends | Press-in nuts |
|---|---|---|---|---|
| Base (ENC-01) | `base.step`, `base.dxf` | 166.8 x 124.4 mm | 3 | 8 x M3 |
| Cover (ENC-02) | `cover.step`, `cover.dxf` | 115.8 x 135.8 mm | 4 | none |

Material 5052-H32, 1.5 mm, every bend 90 degrees with a 1.5 mm inside radius.
In the DXF (mm), cut `OUTLINE` and `INNER`. `BEND_DOWN` and `BEND_NOTES` are
bend lines and text, not cuts.

The model is in `project/`: parts `base` and `cover`, and the closed assembly
`enclosure`. `contents` and `fitcheck` are only for checking: a stand-in board,
its parts, standoffs and nuts. Don't order those.

## How it goes together

- The back of the base lies flat on the wall. The floor and board are
  horizontal, and the two M4 tabs stand up from the back.
- The base has the floor, the back and both ends. The cover has the top, the
  front (with the openings and the lip) and a skirt over the top of each end.
- The cover slides on from the front. Its lip goes under the floor as it slides,
  then two M3 screws in each end hold it.
- Press the four floor nuts in from below, and the four end nuts in from inside,
  so that the screws pull them into the sheet.
- M3 x 6 cover screws suit: they end about 1 mm past the nuts.
- Use a short stud on the standoffs. A 6 mm stud sticks out about 3 mm below
  the nut head, which nothing in the enclosure touches.

## Sizes

Outside, closed: 114 x 77.8 x 36 mm; 53 mm high with the wall tabs.

| Size | Value | Why |
|---|---|---|
| Sheet | 1.5 mm | Stiff, and thick enough for M3 press-in nuts |
| Bend radius, K-factor | 1.5 mm, 0.44 | One thickness suits 5052; K is an ordinary estimate |
| Board to the ends and back | 3.5 mm | Keeps the nut holes 5.4 mm from the inside of the walls, clear of the bends; also leaves room for the end nuts and screw tips |
| Board to the front wall | 1.3 mm | No floor bend here, so the USB connector can be close; nut centres stay at least 4.8 mm from the edge |
| Above the tallest part | 1.4 mm | Allows for standoff, board and bend tolerance |
| Gaps between the parts | 0.5 mm at the ends and lip, 0.3 mm front and back | Lets the cover slide on with normal bend error |
| End walls | 31 mm high | Any higher and they hit the inside radius of the cover's bends |
| Floor front edge | cut back 1.2 mm above the lip | Same reason, for the lip's bend |
| Lip | 9 mm long, 83 mm wide | Long enough to bend, 6 mm under the floor, clear of the nuts |
| Cover skirts | 13.5 mm | Keeps the screw holes off the bend and the edge |
| Cover screw holes | 3.6 mm | M3 with extra room for bend error |
| Wall tabs | 16 mm wide, 4.5 mm hole, centre 10 mm above the box | M4 clearance; needs a driver that reaches over the 78 mm deep box |
| USB-C opening | 9.5 x 3.7 mm, corners 0.5 mm, centre 1.65 mm above the board | Centre height of a typical connector on top of the board |
| Cable hole | 12 mm, bottom edge 0.4 mm above the board | The cable passes over the board, not into its edge |
| Vents | 10 slots, 3 x 30 mm | 881 mm2 in total; 600 needed |

The USB opening is 26.5 mm and the cable hole 71.5 mm from the board's left
edge, seen from the front. The brief gave no positions, so I chose these.

## Checked

- `ryucad check --interference`: no errors or findings.
- Base and cover don't touch when closed; the smallest gap is 0.3 mm.
- With the stand-in contents (tallest part taken as covering the whole board):
  no overlaps closed, or with the cover 1, 3, 6, 9 and 20 mm forward.
- Both STEP files read back in ryucad as one solid each.
- Both DXFs: closed outlines, right hole counts, no overlapping flanges.
- Looked at renders of both parts and the assembly from several sides, and at
  drawings made from the DXF files.

## Confirm before ordering

- **JLCCNC's own limits and bend table.** I had no web access. The hole, edge
  and flange distances follow common sheet-metal rules, not their published
  ones. If their bend allowance differs, their flat should come from the STEP.
- **USB and cable positions** against the real board. For a plug to seat fully,
  the connector should overhang the board by about 1.3 to 2.8 mm.
- **The nut's data sheet** for 1.5 mm sheet and a 4.2 mm hole.

Known compromises: there are small relief openings, about 1.5 x 3.5 mm, at the
corners, so it isn't sealed. The cable runs through the cover, so unplug it
inside before taking the cover right off.

## What got in the way in ryucad

- **Sheet metal wrongly refused.** With the back wall's side edge in the same
  plane as the end wall's outer face, `flange` or `sheet` failed with "a corner
  with no radius". There was no such corner. Making the back wall 0.2 mm
  narrower each side fixed it; the message doesn't suggest that.
- **`feature add` succeeds when the feature doesn't build.** I only saw the
  failed flange when a later command failed.
- **No corner help.** I drew the corner reliefs by hand, and joined extra
  strips to the end walls to close the back corners.
- **DXF export of flat patterns is hard to find.** `ryucad export part --out
  part.dxf` works, but the export guide and the `--format` help don't list it.
- **No picture of a flat pattern.** `unfold` left the sheet standing on edge,
  so the standard views were no use. I drew the DXF outside ryucad instead.
- **No picking by position.** I needed a script to find edges for flanges and
  fillets by their midpoints.

The scripts that made the model with the `ryucad` command are in `work/`
(`build.sh` runs them; it doesn't set the material or part numbers).
