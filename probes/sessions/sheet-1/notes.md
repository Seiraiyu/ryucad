# Wall-mounted controller enclosure: notes

## Files to order (`out/`)

| File | What |
|---|---|
| `base.step`, `cover.step` | the two folded parts |
| `base-flat.dxf`, `cover-flat.dxf` | flat patterns, mm; layers OUTLINE, INNER, BEND_DOWN, BEND_NOTES |
| `enclosure.step` | both parts closed, for reference |

Order one of each: **5052 aluminium (modelled as H32), 1.5 mm, inside bend radius 1.5 mm**. Press-in nuts are not modelled in the order files. Either order them fitted or press them yourself:

- 4 x M3 in the **bottom**, nut body on the **outside** (underneath)
- 4 x M3 in the **end walls**, nut body on the **inside**

Use nuts made for 1.5 mm or thinner aluminium. Also needed: 4 M3x5 screws for the cover (M3x6 would reach the board space), 4 male-female M3x6 standoffs with a stud of about 4 mm, board screws, 2 M4 wall screws.

## What it is

Axes: x along the 100 mm board side, y towards the wall, z up. z = 0 is the underside of the base.

- **Base** (3 bends): bottom, both short ends, and the back. The back lies flat on the wall and runs on past the ends as two flat M4 tabs, so the tabs need no bends, and the nuts and lip under the bottom never touch the wall.
- **Cover** (4 bends): top, front, a lip along the front's long edge that hooks under the base, and two short end flanges outside the base's ends for the four side screws.
- **Fitting the cover:** hold it 8.5 mm forward, lower it, push it back so the lip goes under the base, then fit the screws. It comes off the same way with the box on the wall.
- **Mount it with the vents up** and the bottom level. It sticks out 77.7 mm from the wall.

## Sizes and why

| Size | Value | Why |
|---|---|---|
| Body, closed | 112 x 77.7 x 36 mm (140 mm over the tabs) | contents plus the gaps below |
| Sheet, radius | 1.5 mm, R1.5 | stiff at this size, takes M3 press-in nuts; radius equals thickness |
| K-factor | 0.42 | my estimate for R/t = 1; affects only the DXF |
| Height inside | board top at 9.1, parts to 31.1, cover inside at 32.5 | 1.4 mm over the tallest part |
| Board to end walls | 2.7 mm | room for the 2 mm side nuts, and 3.1 mm from nut hole to bend |
| Board to back / front | 2.7 / 2.0 mm | nut hole to bend at the back; nut to sheet edge at the front (5.5 mm from centre) |
| Board nut holes | 4.2 mm, 92 x 62 mm | brief |
| Cover nut holes / screw holes | 4.2 / 3.4 mm, at z = 26 | above the USB plug, 5 mm from the wall's top edge to nut centre |
| Gaps, base to cover | 0.3 mm ends and back top, 0.5 mm front edge and over the lip | bend tolerance |
| Lip | 80 mm long, 10 mm deep, 7.5 mm under the base | long enough to bend; ends short of the front nuts |
| USB-C opening | 9.5 x 3.7 mm, R1 corners, centre z 10.75, y -15 | 1.65 mm above the board, for a connector on its top face |
| Cable hole | 12 mm, centre z 15.5, y 6 | its lowest point is 0.4 mm above the board's top, so the cable clears the edge |
| Notch in the cover's right flange | 28.5 x 4 mm | clears a cable grommet up to 16 mm across, also while the cover slides |
| Vents | 12 slots, 2.5 x 26 mm: 764 mm2 | brief asks for 600 |
| Wall tabs | 14 mm past the body, 16 mm high, 4.5 mm holes 126 mm apart | room for a 9 mm head and a driver |

## What I checked

- `ryucad check` with holes and interference: passes, no errors. It leaves 8 warnings that a hole is closer than one diameter to an edge or bend. The gaps are 2.9 to 3.3 mm, about two sheet thicknesses, which I accepted to keep the box small.
- Closed parts: no overlap, nearest approach 0.3 mm.
- Fit: a `fit` assembly adds the board, a 100 x 70 x 22 block for its parts, standoffs, nuts, screw heads and both plugs (`contents`, not for ordering). Nothing overlaps.
- Fitting the cover: no overlap at 12 positions along the path above, with the plugs and grommet in place.
- Both STEP files import back as 1.5 mm sheet with 3 and 4 bends, with volumes within 0.02 %.
- DXFs: in mm, one outline each, every hole present. I looked at the flat patterns, both parts and the assembly, and a section.
- Weight: base 63 g, cover 55 g.

## Not confirmed: check before paying

- **JLCCNC's own limits** (radius for 1.5 mm 5052, shortest flange, hole-to-bend distance, bend tolerance). I had no web access, so these sizes follow general sheet-metal practice. The tightest are the 9 mm flange at the cable notch, the 10 mm lip, and the 2.9 to 3.3 mm hole gaps. If they bend to another radius or K-factor, they should unfold the STEP themselves rather than cut the DXF.
- **Where the USB connector sits.** The brief doesn't say. I assumed the board's top face, y = -15. The wall's outer face is 4.2 mm from the board edge, so the connector must overhang, or the plug won't go fully in. If it enters the opening, the board has to go in tilted.
- **The nut's size.** I assumed a body 2 mm high and 6.3 mm across.

Small openings remain at the bend corners and at the ends of the lip. This is not a sealed box.

## What got in the way in ryucad

- The sheet-metal guide covers one flange. It doesn't show closed corners, reliefs or DXF export: `export.md` doesn't list DXF at all; I found it in `export --help`.
- A flange can't be made wider than its edge. To close the corners I joined flat extrudes onto the walls. That worked, and they unfolded correctly.
- After such a join, the wall's bottom edge stays split where the pieces meet, so the lip's edge was 105 mm long and not 112.
- Edges can only be picked by name, so I wrote a script to find them by position.
- `feature types` lists `flange` while the guide says `edge_flange`, and it gives field names with no explanation. It also refuses to run before `init`.
- `check --holes` calls a 5 mm deep hole in 1.5 mm sheet an error, though it goes through. Its suggested `through_all` would have drilled the cable hole through the far wall as well, so I made that one a short cut.
- `fasteners` pairs the holes in the two opposite ends as one 110 mm joint, so it couldn't check the side screws. I worked out their length by hand.

`work/build.py` rebuilds the whole model through the command line.
