# Printed sensor housing: notes

## To order (JLC3DP, nylon PA12, MJF or SLS)

One each of `out/housing-body.stl` and `out/housing-lid.stl` (or the `.step` files). Units are mm.
`out/housing-assembly.step` shows both parts closed; it is for reference, not for ordering.

| | Size (mm) | Volume |
|---|---|---|
| Body | 74 x 41 x 20 with the lanyard loop | 12.5 cm3 |
| Lid | 65 x 41 x 18 with its hooks | 6.7 cm3 |
| Closed | 74 x 41 x 26 (25 without the window rim) | 19.4 g at 1.01 g/cm3 |

## Please confirm before ordering

These depend on parts the brief doesn't describe. I assumed:

1. **Switch:** its top is 5.0 mm above the board, at x = -12.5, y = 0 from the board's centre (12.5 mm from
   the centre towards the lanyard, on the centre line). It clicks after about 0.25 mm.
   For another height, change the plunger's length.
2. **USB-C:** the socket sits on top of the board, centred on the end edge, so the opening's centre is 1.6 mm
   above the board's top face. A mid-mount socket needs a lower opening (`USBZ`).
3. **Sensor and buzzer:** on the centre line, at x = +19 (window) and x = +3 (grille), towards the USB end.
4. **Battery:** 50 x 30 x 6 mm is its largest size. There is 0.3 mm spare at each end between the posts, 0.4 mm
   at each side (at the clips) and 0.5 mm above. A cell that is oversize in length won't drop in.

## What I built, and why

- **Stack, from the underside:** floor 1.6, battery 6, gap 0.5, clip hooks 1.1, gap 0.4, room for parts 2, board 1.6
  (11.6 to 13.2), parts 8, gap 0.8 to the lid's ribs, lid 1.6.
- **Walls:** 1.8 sides, 1.6 floor and lid. Least by design: 1.0 behind the hook catches, USB recess and opening notch;
  0.85 at the flat of each post.
- **Snap hooks (4):** on the lid, 7 wide, 1.6 thick, about 10 long. They bend 0.6 mm going in, about 1.4% strain.
  The catch faces are at 45 degrees, so the lid pulls off without a tool; the catches are blind, so nothing shows outside.
  Estimated pull is about 50 N for all four at once, less when peeled from one end.
- **Opening notch:** 14 x 1.2, 0.8 deep, for a thumbnail, above the lanyard loop.
- **Locating lip:** 1.2 thick, 2.5 deep, 0.25 gap, along both long sides and round the corners.
- **Posts (4):** 5 mm diameter at 54 x 26, with 1.7 mm holes 5.2 deep, for M2 x 6 self-tapping screws. The battery is
  50 long and the posts are 54 apart, so each post has a flat on its battery side.
- **Battery compartment:** low walls all round and four spring clips over the battery's long edges. Gaps in both end
  walls let the wires out. There is no solid floor between battery and board; the clips keep them apart.
- **Window:** 12 mm open hole, rim 16 mm outside, 1 mm proud. No lens or seal.
- **Grille:** 19 holes, 1.6 diameter, 2.8 apart.
- **Button:** tongue 9 wide, 17.6 long, thinned to 1.2 at its root, 0.8 slot. The plunger has 0.25 mm of free travel, then
  0.25 mm on the switch. A shelf under the tip stops overtravel; its gap is 0.7 because the tip moves further than the
  plunger. The tongue needs an estimated 1.5 N, plus the switch.
- **USB-C:** 9.5 x 3.7 opening, with a 13 x 7.2 recess 0.8 deep outside so the plug's body can go in fully.
- **Lanyard:** 4 x 7 slot with 3 mm of material around it, edges rounded 1 mm. A doubled 3 mm cord passes.
- **Ribs:** lid underside, side walls, behind the loop, and from each post to the walls.
- **Outside edges:** 6 mm corners, 2.5 mm top and bottom rounds, 0.3 mm chamfers at the joint.

## Checked

- `ryucad check`: no errors, both parts and assemblies.
- `ryucad interference`: none in the closed assembly `housing`, and none in `fit-check`, which adds solid stand-ins for the
  battery and for the board with its full 8 mm and 2 mm part heights. The stand-in board has room cut out for the posts and
  the switch.
- Lid lifted 0.5 mm: it clashes only at the hooks, so they do hold it.
- Both STL files: closed meshes, volumes matching the model.
- Wall thickness, sampled at 1,200 points a part on the STL. This found a knife edge at the lip's ends, now fixed. What is
  left under 1.0 mm is the post flats and the edges of the clip hooks.
- Renders and two sections looked at.

**Not checked:** strains and forces are hand estimates (1,800 MPa, friction 0.3), not simulated or tested. JLC3DP's current
design rules weren't looked up (no web), so compare the 0.85 mm post flats, 1.0 mm walls and 0.25 mm gaps with them. `ryucad check --holes`
never finished (below).

## What got in the way in ryucad

- **`check housing-body --holes` didn't finish** in 45 s on a busy machine, for four plain holes. Run with `--interference` over
  the project it held up the daemon for about four minutes: exports, a clearance and a render queued behind it until I
  cancelled it.
- **Picking edges is laborious:** by name only, so my script filtered `inspect`. Selecting "every edge at this height" also
  catches vertical and tangent ones, and one such edge fails the whole fillet.
- **`fillet` failures on the lanyard loop** named an edge or face by its hash only ("blending at 21ff55eb... is not supported"),
  so I had to guess where it was.
- **No wall thickness or minimum gap check** for printing; I wrote one on the STL.
- **`render --section zx`** cuts away the side facing the back, so `--view front` shows an uncut part until you add `flip`.
- The guides steer larger builds to the Python client; `ryucad batch` with `part.ensure` did the same job well.

## Files

`project/` is the model: `housing-body`, `housing-lid`, `housing` (the assembly), plus `ref-board`, `ref-battery` and
`fit-check`, which are only for checking. `work/gen.py` holds every size and rebuilds the parts
(`bash work/go.sh`); `work/r/` holds the renders and check results.
