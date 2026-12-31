A regression from #2408: 13 right cuts of a cone by a box with an edge beside its tip are refused on main (12 unites, one of them also as subtract and intersect). fix-2284-2285's seeded poses found them. Part of #2353.

**Are they right?** Yes. On main before #2408 (`0787d16f2`) all 13 are built, and:
- no flat face's outline crosses itself, by a probe apart from the kernel's own check;
- `check` and `check_intersections` find nothing, and each volume is the same at chords 100, 10 and 1 um;
- what cone and box share agrees with a quadrature of the two shapes by formula to 4e-7 to 7e-4 of it, mostly within the quadrature's own error, and the volumes of unite, intersect and subtract add up.

**Cause.** #2408 refuses when it can't tell whether two sides of a flat face cross. Beside a tip (0.004 to 5 um off, or on it) the section on the box's side turns so sharply that it is a spline of several spans. The rule's shortcut takes a single conic arc only, and the general search couldn't place the corner where that curve meets the cone's base, though they meet at a clear angle.

**Change.** A proof is tried before the search. A curve lies in the hull of its control points. So if some line through the shared corner has the straight edge on it or behind it, and every control point clear past it, the two meet nowhere else.
- Clear is four times the largest tolerance of the two edges and the shared vertex.
- The curve's end is excused only where it is that vertex, and only if it leaves the line at an angle.
- All weights must be positive.
- What this doesn't prove goes to the search as before, and "can't tell" is still refused. So only refusals can change.

**Tests**
- `lost_cuts.rs`: all 11 layouts, all three operations each, with their volumes. One subtract is refused as `NonManifold`, as before #2408. A debug build runs every fourth.
- `check/marked.rs`: 600 seeded splines of several spans. Each one the proof takes is held against its own points and the search; one that comes back to the edge isn't taken.

**Runs** (cox-worker-5)
- `lost_cuts`' new test and the unit tests of `marked` pass.
- In release: ryukei's unit tests and 12 of its integration suites pass, 1,989 tests, 2 ignored (`lost_cuts`, `booleans`, `boolean_props`, `sections`, `seams`, `snug_fits`, `blend_booleans`, `general_booleans`, `tolerant_booleans`, `tolerant_boolean_props`, `fuzz_regressions`, `determinism`). No golden hash moved. Clippy is clean.
- Not run: ryukei's other suites, ryustep, ryuformats and ryucad in release, and fuzzing. This only ever turns a refusal from #2408 into a body.

**Compared, results and body bytes** (this at `23841b707`)

| set | against | results | changed |
|---|---|---|---|
| fix-2284-2285's poses: held, turned, old | main before #2408 | 43,026 | none: the 13 are back byte for byte |
| near touches | #2408 | 3,564 | none |
| the reviewer's generator | #2408 | 4,200 | none |
| round-number boxes | #2408 | 2,448 | none |

- The 40 bad unites #2408 refuses are all still refused.
- The near touches and round boxes are compared by result, not by bytes.

🤖 Generated with [Claude Code](https://claude.com/claude-code)
