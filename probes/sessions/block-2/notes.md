# Manifold and motor mount: notes

## Files to order from (`out/`)
- `block.step`: the block (BLK-001), 6061-T6, 115 g
- `cover.step`: the cover plate (BLK-002), 6061-T6, 9 g
- `block-drawing.pdf`: the block's drawing (A2, 2:1), with every thread called out

Order one of each. Threads are modelled at tap-drill size, so attach the PDF to the order.
The model is in `project/`: parts `block` and `cover`, and assembly `asm`, which adds dummy
motor, driver and cable. `block-ext` and `block-sec` exist only for the drawing; don't order them.

## What it is
Axes: x = length, y = depth from the motor face, z = up from the mounting face.
A 6 mm motor flange (x 0-42) runs into a stepped lump (x 42-90). The lump has a 32 mm high front
rib with the mounting screws and air ports, and a 19.5 mm high rear part over the electronics pocket.
Overall size 90 x 54 x 40 mm.

## Sizes and why
| Feature | Size | Why |
|---|---|---|
| Outlets | 4x M5x0.8-6H, 6 deep, drill 9.5; 10.5 pitch, y 18, top face at z 32 | room for fittings up to about 10 mm across |
| Supply | M5x0.8-6H, 7 deep, drill 8; end face x 90, y 18, z 22 | in line with the gallery, so no plugged cross-holes |
| Gallery | dia 4.0, 44.5 deep from the supply port | over the 2.5 minimum; one straight drilling, 11:1 deep (needs pecking) |
| Motor screws | 4x dia 3.4 through, 31 mm square, centre x 19, z 21.2 | M3x10 from behind: 6 mm flange, 4 mm into the motor. Check your motor's threads are at least 4.5 deep |
| Motor height | z 21.2 | a 42.3 mm motor body then stays 0.05 above the mounting plane. It overhangs the block 2.2 at the left end and 2.35 above |
| Pilot | dia 22 H8, 2.2 deep | 0.2 deeper than the 2 mm boss, so the motor seats on its face |
| Shaft hole | dia 8 through the flange | 1.5 clearance all round. It ends 23 mm (in x) short of the gallery |
| Mounting | 2x dia 5.5 through, counterbore dia 10 x 6, 35 apart | M5 heads (5 high) sit 1 below the top. M5x35 gives 9 mm below the block |
| Pocket | 42 x 26 x 16.5 from the bottom, R2.5 corners | 1 mm clearance a side lets the module's square corners clear the milled radius. 14.5 clear height above the cover for the 14 module |
| Cover | 44.6 x 39.6 x 2, in a 45 x 40 x 2 recess | 0.2 gap a side. Recess is +0.1/0 on the drawing so the cover can't stand proud |
| Cover screws | 4x M2.5x0.45-6H, 5 deep, drill 7; cover countersunk 90 deg | M2.5x6 countersunk (ISO 7046) sits flush, about 4 mm of thread |
| Cable slot | 9 x 3.5 from the bottom, pocket to end face x 90 | leaves 9 x 1.5 above the cover for the 8 x 1 cable |
| Weight | lowered rear, front notch, rear scallop, thin flange | 115 g; a solid 90 x 54 x 40 block is about 525 g |

Thinnest walls: 1.5 (sides of the cover recess), 1.6 (above the top motor holes), 1.8 (left of the
left motor holes), 2.0 (recess to front notch), 3.0 (pocket roof), about 3.4 (air passage to pocket).
Vertical inside corners are R4 or larger outside, R2.5 in the pocket, R3 in the recess.

## Checked
- `ryucad check --interference`: 0 errors. Warnings left are drawing lint only: crossing dimension
  lines, and holes in the isometric view that are called out in other views.
- Interference with motor, driver, cable and cover: none. The driver is modelled with square corners.
- Both STEP files imported back: one solid each, volumes agree with the model.
- Looked at renders from several sides, sections through the passages and pocket, and the PDF.
- By arithmetic, not analysis: walls, screw lengths and clearances. No strength, pressure or leak
  check was done. Screws aren't modelled.
- JLCCNC's own limits (wall thickness, drill depth, smallest thread) weren't looked up, as the web was
  off limits. Its quote should confirm them, the 11:1 gallery drilling above all.

## Good to know
- Outside views on the drawing leave out the gallery bore; the section and isometric show it (note 4).
- The section view has no hatching.
- There is no cover drawing. It has no threads, only the four countersinks, which are in its STEP.
- The mounting screws are both near the motor face. A heavy belt load would be the thing to check.

## What got in the way in ryucad
1. **Drawing views stall on crossing bores.** Outside views of the real block ran for minutes (234 s
   for the first four; later ones were stopped unfinished), while the isometric took 1 s. With equal
   bores, pieces were marked `drawing_view_uncertain` and drawn orange. Workaround: `block-ext`, the
   block without its gallery.
2. **The daemon is blocked meanwhile.** Exports and renders waited behind the stalled drawing, and
   `daemon stop` timed out too.
3. **Section views fail along the hole axes** (y 18): `invalid boolean: non-manifold`. Cutting at 17.8 works.
   A section can't draw a different part from its parent view, hence `block-sec` and no hatching.
4. **Stepped holes are awkward.** A second hole can't start at the same point (`hole_place_off_face`);
   making it coaxial with the first hole's wall works.
5. **Edge names include the part name**, so a copied part's fillet has to be picked again.
6. **Small things:** a counterbore spec refuses its own size override (separate fields work), and a
   dimension's `offset` is measured from a different side depending on its sign. Setting `general_tolerance`
   on a drawing isn't in the guide; I found it by trial.

`work/` holds my scripts and renders; `work/gen.py` generates the parts.
