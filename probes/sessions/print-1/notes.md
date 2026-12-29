# Printed sensor housing: notes

## Files

| File | What |
|---|---|
| `out/body.step`, `out/body.stl` | the body, 1 solid, 12.4 cm³ |
| `out/lid.step`, `out/lid.stl` | the lid, 1 solid, 9.1 cm³ |
| `out/housing-assembly.step` | both, closed |
| `project` | parts `body` and `lid`, assembly `housing` (closed position). `fit-check` is the same with stand-ins for the board, its parts and the battery (`ref-*`): not for printing |
| `build.py` | the script that wrote the features through `ryucad batch`; sizes are constants at its top. The features themselves hold plain numbers, not ryucad parameters |

Order one of each part, in PA12, units mm. Closed size 66.4 x 43 x 25.2 mm, plus the 10.5 mm lanyard loop and the 1 mm window rim. About 22 g at 1.0 g/cm³.

## Read before ordering

- **The switch is assumed to be 5.0 mm tall above the board, centred 12 mm from the board's centre towards the USB end, on the centreline.** The brief gives no switch. For another height, change `BRDT+5.25` (the nub's end) in `build.py`; for another place, move the tongue, pad and nub.
- The sensor is assumed 17 mm from the board's centre towards the lanyard end, and the buzzer 1.3 mm from the centre the same way, both on the centreline.
- The USB-C socket is assumed to be on top of the board, on its centreline.
- JLC3DP's limits were not looked up (no web): I worked to 1.0 mm walls, 0.3 mm fits and 0.6 mm gaps from general knowledge of PA12 powder printing. Check them against its page.
- Forces and strains below are hand calculations (E = 1700 MPa, friction 0.35), not tests. Nothing has been printed.

## Layout

The board is screwed to posts on the **lid**, not the body. The hole spacing of 54 mm leaves only 2 mm from each hole's centre to the end of a 50 mm battery, so full-height posts in the body would stop the battery going in. On the lid they also hold the button, window and grille in line with the board.

Assembly: tilt the battery about 9° and slide it under the shelf, press the other end down past two spring fingers, plug it in; screw the board to the lid from below with four M2x8 self-tappers (head no more than 2 mm high); press the lid on. To open, put a fingernail in the notch above the lanyard loop and lift that end first.

## Sizes and why

| Feature | Size | Why |
|---|---|---|
| Walls; floor and lid | 2.0; 1.6 mm | walls hold the snap pockets; floor and lid are thin for weight and ribbed |
| Outside rounding | R6 corners, R3 top and bottom | comfortable to hold, and still at least about 1.3 mm at the inside corners |
| Battery compartment | 51 x 31 mm, 7 mm high | 0.5 mm all round and 1 mm for swelling |
| Shelf and fingers | shelf 1.2 mm thick, 5.5 mm over the battery; fingers 1.0 mm thick | keep the battery off the solder joints; fingers bend about 0.7 mm (about 2 % strain). The compartment is fenced and held at both ends, not roofed all over. The gap between the fingers is for the wires |
| Board clearance | 0.5 mm above the 8 mm parts, 0.3 mm below the 2 mm ones, about 0.35 mm or more at the edges | |
| Posts | 5 mm across, 1.7 mm pilot, 8 mm deep | M2x8 gets about 6.4 mm of thread; the wall is 1.65 mm. They need a circle about 5 mm wide round each hole clear of parts |
| Snap hooks | four, 7 x 1.5 mm, about 11.5 mm long, 0.8 mm of catch | about 1.3 % strain; 45° back face, so about 10 N each to open, 40 N together, less when peeled from one end |
| Snap pockets | blind, 1.0 mm deep, 1.0 mm of wall left | nothing shows outside and no dust gets in |
| Alignment lip | 1.3 mm thick, 3 mm deep, 0.3 mm gap | on three sides (the USB end has no room); two body ribs fit slots in it and set the lid lengthways |
| Window and rim | 12 mm hole; rim 16 mm across, 1 mm high | the opening is open: no lens seat |
| Grille | 19 holes of 1.5 mm in a 11.5 mm circle | large enough to clear of powder, with about 0.9 mm or more between |
| Button | tongue 18 x 10 mm, 1.2 mm thick, 0.8 mm slot, raised pad | travel 0.5 mm: 0.25 mm gap to the switch, then about 0.25 mm of switch stroke. About 1.3 N to bend plus the switch; about 0.5 % strain. The switch itself is the stop |
| USB-C | 9.5 x 3.7 mm; its floor is 0.2 mm below the board's top face | a notch in the body closed by the lid's edge, so a socket that overhangs the board drops straight in. Only the lower corners are rounded |
| Plug recess | 13 x 7 mm, 1 mm deep, outside | brings the outer face to 1.4 mm from the board's edge, so a plug seats fully |
| Lanyard loop | 5 mm hole, 3 mm ring, 4.5 mm thick, edges rounded 1 mm | passes a 3 mm cord without chafing |
| Ribs | lid 1.2 x 1.2 mm grid joining the posts and framing the button and grille; body webs from the battery fence to the side walls | the slot and holes weaken the lid most |

## Checked

- `ryucad check`: 0 errors. One warning: four pairs of lid faces it could not measure for thin walls.
- `ryucad interference`: none in `housing` or `fit-check`. `ryucad clearance`: the smallest gaps are the ones above.
- Closing: with the lid raised 1, 2, 3, 4 and 6 mm, only the hook noses overlap the body, by 0.8 mm at most; at 9 mm it is clear. The battery tilted 9° clears the shelf and just touches the finger tips.
- Both STLs: closed, one shell each, volume matching the model. 3,000 random points on each: walls 1.0 mm or more, except edges cut at a slant (0.94 mm on the lip's lead-in) and the tips of the battery fingers (0.6 mm at the blunt end).
- Looked at renders of both parts, the assembly and sections through the hooks and the centreline.

## What got in the way in ryucad

- Edges can only be named from `inspect`, so every fillet needed a script to pick edges by position.
- The lanyard loop's fillets failed (`blend_failed`, `overflow`) until I changed their order, moved the loop up and the hole out, and made the root 1.2 mm. The error named the edge and face, but not how much room there was.
- A cylinder cut exactly tangent to a box's side is refused (`would touch itself`); 0.1 mm more fixed it.
- `check`'s "could not be measured for thin walls" gives face names but no place or reason, and there is no command for least wall thickness, so I measured the STLs.
- `render --view` takes `front_bottom_left` but not `bottom_front_left`.
- `--section` cuts the side facing the default view for only one of its two directions, so section views needed trial and error.
