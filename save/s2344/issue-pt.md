On main (0787d16f2), `intersect::point_in_body` answers `Outside` for points inside a sound body, in a sliver beside an edge.

**Input** (metres)
- cone: r 0.02, h 0.01, base centre at the origin, axis +z
- block: low corner (0.0132, -0.00016, 0.0011999949999999997), size 0.0028 x 0.0008 x 0.0007999999999999999, unrotated
- unite, the cone as target

The block's lid is 5 nm under the height its side's plane x = 0.016 touches the cone at.

**What happens.** The unite is right: 8 faces, nothing from `check` or `check_intersections`, and it adds 5.234e-15 m³ to the cone where a quadrature by formula gives 5.206e-15. Of 6,853 points inside the block, each at least 20 nm off the cone's side, 15 are answered `Outside`. For example:

| point | against the cone |
|---|---|
| (0.0159999265168, 0.000637408, 0.0019992173999999995) | 4.9 um outside it, in the block |
| (0.015999755056, -0.00013120000000000002, 0.0019992173999999995) | 0.57 um inside it, and in the block |

All 15 are within 0.82 um of the side and 0.78 um of the lid.

**Why it matters.** Booleans classify pieces with this query, so a wrong answer there could cost a result. I haven't seen one that did.

**Cause.** Not found. From reading only: `cast` takes the first direction whose crossings all look clean, and nothing checks it against a second. A ray leaving through the narrow faces beside that edge could be counted once too often or too few.

A second layout does the same on #2352's branch (not checked on main): cone r 0.1, h 0.5; block at (0.06563856936244074, -0.0007167905852718385, 0.009999979679029918), size 0.014361430637559276 x 0.0020479731007766815 x 0.08999999999999998; unite.

Found while checking #2351's refusal, where it looked like a lost corner.

🤖 Generated with [Claude Code](https://claude.com/claude-code)
