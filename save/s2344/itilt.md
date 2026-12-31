A drill that crosses an edge of a tolerant box at a shallow angle should cut it. ryukei loses the cut across the side face, so the result is wrong or, with #2523, refused. This issue is for building it.

**Seen only through the kernel**, with a box from the test helper `tolerant_with`. It has not been reproduced through STEP or ryucad (see below).

## Reproduce

`a_shallow_drill_across_a_tolerant_edge` in `crates/ryukei/tests/tolerant_booleans.rs`:

- a 10 mm box whose edges and vertices the helper moves off its faces by 1, 10 or 30 µm, with tolerances up to 2.3, 23 and 70 µm;
- a cylinder of radius 2 mm, 30 mm long, starting at (-10, 1, 10) mm, along x, turned about z by the tilt. It runs along the top edge at y = 0 and breaks through that side face over part of its length.

At tilts of 3, 4, 4.5, 5, 5.3 and 5.6 degrees:

| Box | main cbb25adfe | #2523 |
|---|---|---|
| exact | right | right |
| 1 µm and 10 µm (12 cases) | subtract returns the box uncut, no error | refused, `Uncertain` |
| 30 µm (5 cases; the sixth, 5.6 degrees, was already refused) | subtract returns an empty body, no error | refused, `Uncertain` |

Intersect is wrong in the same 17 cases. Unite is refused for the first 12, and returns only the cylinder for the other 5. At -8 to 2 and at 7 to 10 degrees every box is cut right; at 6 degrees all are but the 30 µm one, refused with `ToleranceTooLarge`.

Right volumes, from exact chords on the exact box: at 3 degrees 6.1348e-8 m³ is drilled out, at 5 degrees 6.3033e-8, at 7 degrees 6.3304e-8.

## Cause, as far as looked at

At 5 degrees with the 30 µm box, the cuts on the rod's side stop on either side of the box's corner, about 1 mm apart: the cut across the side face is missing. The rod's side is then one piece, inside the box and outside it, and one point decides for all of it. Why that cut is lost has not been looked into.

## How often it would bite

Rarely, on what was tried:

- **The same boxes through STEP.** Written by ryustep and read back, they come in with tolerances up to 0.47, 4.6 and 14 µm. Subtract, intersect and unite at 3, 4, 5 and 5.5 degrees all build, with the right volumes.
- **The committed corpus** (the ten NIST files and the OCCT files). 7 bodies have edges above the default tolerance, all of them NIST's. Only one, CTC 03, has such edges that are straight and between two planes: 4 edges, the worst at 15 nm. A drill at 5 degrees was tried along each, to either side, and all 8 cut.
- **Not tried:** drills across the curved tolerant edges, which are the rest of them (60 edges on CTC 05, 56 on FTC 07), and the pinned corpus.

🤖 Generated with [Claude Code](https://claude.com/claude-code)
