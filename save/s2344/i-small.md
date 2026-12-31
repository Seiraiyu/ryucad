A box a few micrometres across, half in and half out of a sphere, cylinder or torus, can come back whole, or be dropped, as a success. The same goes for one torus graze at 0.38 mm. #2504 doesn't change these.

**What a user sees.** `intersect` returns the whole box and `join` leaves the bare solid. In a smaller number, `cut` leaves the solid uncut and `intersect` is empty.

**An example.** A sphere of radius 2.46 mm and a box of 6.5 x 1.1 x 16 µm, 6.0 µm of it inside and 6.4 µm outside. `intersect` returns all of the box and `unite` the bare sphere. Both are wrong on main 0852dd04d and with #2504's fix.

**How often.** In 12,000 random boxes (0.05 µm to 1 mm, any turn; three operations each, so 36,000 results), with #2504's fix:

| Lost part's depth | intersect | unite | subtract |
|---|---|---|---|
| over 2 µm | 254 | 242 | 12 |
| 1 to 2 µm | 258 | 227 | 31 |

They come from 512 boxes. In 218 of those, the box is more than 1 µm in and more than 1 µm out; the longest such box is 88 µm, and none has a smallest side over 5.3 µm. Each was compared with a count of 216,000 points of the box against the solid's own formula. Losses under 1 µm are within the touch rule's reach (a hundred tolerances) and aren't counted here.

**Where it goes wrong, and where it doesn't.**
- Wrong: mostly boxes whose largest side is 1 to 32 µm. Five of the 512 are longer, up to 94 µm.
- Right or refused: upright cubes of 10, 20, 40 and 100 µm and 1 mm, on an edge or a corner, on a 50 mm sphere and cylinder, at depths of 1 to 5 µm.

**One larger case, left over from #2504.** A torus of radii 45.658 and 13.698 mm and a box of 0.289 x 0.248 x 0.376 mm whose edge grazes it, 1.5 µm out at most. `unite` drops the box, on main and with the fix.

**Likely cause.** From reading, not proven: every cut of the box lies within the touch rule's reach, so they are taken for touches. Nothing then divides the box, and one point speaks for all of it. `classify::contradicted` already refuses this beside cones (#2351, #2355); it doesn't look at the edges of spheres, cylinders and tori.

Exact inputs for all of these are in the comparison sets used for #2504.

🤖 Generated with [Claude Code](https://claude.com/claude-code)
