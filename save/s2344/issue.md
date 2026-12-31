`check` and `check_intersections` both pass a body with a flat face whose own outline crosses itself. `check_intersections` compares pairs of different faces; nothing compares one face's edges with each other. The mesher notices only at some settings (`BadDomain`), so the body can't be measured or exported at one fineness and can at another, or never complains at all.

**Reproduce** (mm; the cone stands on its base at the origin, the block is given by its low corner)

- Cone r 10, h 100; block 2.8 x 0.8 x 8 at (8, -0.16, 12 mm - 50 nm); unite. Seen on #2347 at 510504930: both checks return nothing, `mass` with a 0.1 mm chord gives `InvalidMeasure(Unsupported)`.
- Cone r 10, h 50; block 1.6 x 0.8 x 4 at (6.4, -0.16, 6 mm - 50 nm); unite. Same head: both checks return nothing and it meshes at all six settings tried, but two edges of one flat face cross with no vertex there.

**Main has it too.** In a sweep of 3,564 booleans of blocks whose lid is near the height where the side's plane touches a cone highest, main (2c878866f) returns 27 such bodies that can't be measured. That count is only the ones `mass` refuses, so it is a lower bound.

**Wanted:** `check` reports a face whose edges meet anywhere but at a vertex they share, past their tolerances. #2347 is to guard its own results; this is for `check` itself, in its own PR, since existing models could start to fail it.

🤖 Generated with [Claude Code](https://claude.com/claude-code)
