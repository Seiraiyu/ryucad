**A wrong body still comes back.** A torus of radii 20 and 5 mm meets a plug (a 70 mm cylinder, 10 mm high) whose two flat ends touch the torus all round, and a 40 mm ball. `intersect` returns 1.67e-5 m³ where 6.8e-6 is right, 2.4 times too big, as a success. Main has done this since before #2504, and #2504's fix doesn't change it. The body is the right answer plus the whole torus, as two overlapping shells. `check` passes it. `check_intersections` flags it (`FacesOverlap`, `FacesCross`), but no boolean runs that.

The first two layouts here rest exactly on a face or touch it all round; the third is 10 nm from it. People do draw that.

## The three layouts

In metres. Tools are turned about z, tipped where it says so, and then moved. The block in the second is tipped a quarter turn about x after its turn.

1. **Torus, plug and ball.** Torus 0.02 / 0.005 at the origin. Cylinder of radius 0.035, height 0.01, at (-0.00625, -0.01875, -0.005). Sphere of radius 0.02, turned 30°, at (-0.00625, -0.00625, 0).
   - `intersect` is wrong, as above, also with the plug 3 nm up or down.
   - `cut` and `join` are right (3.0540e-6 and 6.2744e-5 m³). #2504's test `a_point_of_another_piece_refuses_nothing` pins those two only.
   - With the plug moved 10 nm to 1 µm along its axis, main refuses all three.
2. **A ring resting on a cone's base.** Cone of radius 0.005, height 0.0025 at the origin. Torus 0.0025 / 0.000625, turned 30°, at (-0.001875, 0.000625, 0.000625), so it touches the base plane z = 0. Block 0.0034375 × 0.0035 × 0.008125, turned 30°, at (1.1518837245496098e-5, 0.009062500000000001, -0.0004999194566227684).
   - `join` is right (1.6069e-7 m³). `cut` and `intersect` are refused.
   - With the ring 10 nm higher, all three build. 10 nm lower, main refuses all three.

3. **A rod 10 nm above a cone's base plane.** Block 0.04 × 0.04 × 0.01 with a corner at the origin. Rod of radius 0.00375, length 0.035, turned 180° about z and then tipped a quarter turn about y, at (0.009999999999999998, 0.0125, 0.006250009999999999). Disc of radius 0.0275, height 0.002, at (0.0025, 0.04, 0.007750000000000001). Cone of radius 0.026, height 0.0125, at (0.03249999, 0.035, 0.0025).
   - `intersect` and `join` are right on main (6.2871e-6 and 2.43685e-5 m³), and **#2504's fix refuses them**. They are the only right answers it loses in 90,000 layouts.
   - `cut` is refused on main too.
   - With the rod moved 50 nm or more up, or about 50 nm or more down, all three build, with the fix as well.

"Right" here means at the points tested (about 200,000 for the first and 700,000 for the second, by an independent check; two for the third) and by volume.

## What the first layout showed about #2504's rule

An earlier form of the rule refused all of the first layout, because its test point lay on the right face but on another piece of it. The fix now takes points from all over a closed face only where the face is in one piece. The wrong `intersect` had been refused only by that accident.

The torus's face has a piece there whose two loops are the same three arcs, run once each way. In an `intersect` it is kept beside the piece that is right, and I think that is the extra shell. That's from reading the split's loops; I haven't traced it.

## Wanted

- The `intersect` right, or refused.
- The right answers above stay, and the refused ones build where they can.

Tests that might refuse it cheaply, none tried:
- The result has more than one shell from one connected target, and one shell lies in another.
- The kept pieces of one face cover more than the face.
- The result is bigger than the target, which no `intersect` can be. Certain, but a volume costs time.

🤖 Generated with [Claude Code](https://claude.com/claude-code)
