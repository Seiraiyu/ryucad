Part of #2353: booleans no longer return these bodies. `check` itself still passes them; that is a separate change.

A post joined to a cone could come out with a flat face whose outline crosses itself, reported as a success. Such a body can't be measured, or meshes only at some chords.

**Cause.** The post's lid sits within about 0.1 um of the height where its side's plane touches the cone highest. The two section curves then cross close to a corner, with no vertex there. #2347 refuses these, but only in cuts where the fixed samples had missed a curve. Here the samples found every curve, so nothing looked.

**Change**
- In every other boolean, the flat faces beside an edge where another operand meets a cone are held to the outline rule: edges that have parted and cross again are refused as `Uncertain`. There is no new error code.
- Edges that leave a shared vertex along the same line are now told apart from edges that cross. Before, the rule couldn't answer for them.
- Edges that turn across each other while still within tolerance (#2357's pinched spikes) are let be in these cuts. Refusing them cost right unites. Cuts #2347 already watches keep the whole rule.

**Results against main** (`ffc190d4e`; the branch at `d4c3eb123`)

| set | results | changed |
|---|---|---|
| near touches | 3,564 | 34 bad unites now refused |
| the reviewer's generator (graze, touch, near, steep) | 4,200 | 6 bad unites now refused |
| round-number boxes | 2,448 | none |
| #2342's poses | 28,914 | none, same bytes |
| grids through the binary, boxes against cones | 19,680 | none; no wrong answer |

Nothing right on main is refused in any of them, inside the 0.1 um band or out.

**Every newly refused result** (all unites; mm; cone on its base at the origin, block by size and low corner; the offset moves the block up)

| cone | block | offset, nm | main's body |
|---|---|---|---|
| r 10 h 50 | 3 x 1 x 14 at (3, -0.35, 21) | -25 | outline crosses |
| | | -30, -35 | can't be measured |
| r 10 h 50 | 2.8 x 0.8 x 4 at (8, -0.16, 6) | -25 | outline crosses |
| | | -30 to -50, by 5 | can't be measured |
| r 10 h 100 | 3 x 1 x 28 at (3, -0.35, 42) | -20, -25 | outline crosses |
| | | -30 to -55, by 5 | can't be measured |
| r 10 h 100 | 2.8 x 0.8 x 8 at (8, -0.16, 12) | -20, -25 | outline crosses |
| | | -30 to -95, by 5 | can't be measured |
| r 50 h 100 | 3 x 1 x 28 at (15, -0.35, 42) | -20 | outline crosses |

The other six are from the reviewer's generator:

| id | cone | block | main's body |
|---|---|---|---|
| near101 | r 10 h 20 | 2.1 x 4.4 x 2 at (5, -0.88, 7.99998) | outline crosses |
| steep1 | r 10 h 100 | 3 x 1 x 28 at (3, -0.35, 41.99998) | outline crosses |
| steep101 | r 10 h 100 | 1.839 x 0.323 x 45 at (5, -0.113, 4.99998) | outline crosses |
| steep2 | r 10 h 100 | 2.8 x 0.8 x 8 at (8, -0.16, 11.99995) | can't be measured |
| steep10 | r 50 h 1000 | 22.656 x 11.199 x 280 at (15, -2.240, 419.9999) | can't be measured |
| steep71 | r 50 h 500 | 8.521 x 6.666 x 85 at (-1.021, -2.333, 339.99999) | volume right, but the faces cross |

#2352's fix, in its own PR next, makes the right body for all 40.

**Pinched spikes (#2357), counted apart.** This refuses no more of them than main does. An earlier version did refuse two right ones (seeds 1083 and 1841, the second 0.87 um off its axis, outside the band), so the rule was narrowed.

**Crosses itself, still returned.** Seed 1819's unite: a cone r 1.75, h 35.5 and a 170 x 160 x 16 mm block, 3.8 nm off the axis. The outline dips 1.5 nm across itself, 0.93 um from a corner. Main returns the same body, byte for byte. Since #2369 it meshes and measures at every chord tried (1 mm to 1 um); before that, v0.13.5 and v0.13.6 included, it doesn't mesh at 10 um or finer. Its outline looks like the two right ones above, so a rule that caught it would refuse them. Exact input: https://github.com/Seiraiyu/ryucad/issues/2353#issuecomment-8212990728

**Can't be measured at default options, still returned.** The reviewer's layout: a cone r 2, h 20 and a 0.084 x 0.994 x 9 mm block. This refuses its unite, which main returns. Its subtract and intersect come back as on main: `mass` fails at default options, but works at every chord set (1 mm to 1 um), the volumes add up, and the mesh has no faults at 100, 10 or 1 um. #2352's fix makes the unite right and leaves the other two as they are. The exact input is on #2353.

**Not from this change.** Main gained #2359 and #2369 after #2347 merged. Between #2347 and today's main, 128 results of the probe sets differ. They are on both sides of the comparison above, so none is counted there.

**Cost.** The first version made a hundred pockets in one cone 43% slower. A line meets a line or conic twice at most, which settles most pairs without a search. Now: one box 9.7 ms (main 9.8), a hundred pockets 275 to 278 ms (main 275 to 280), 1,000 countersinks no difference.

**Tests**
- `lost_cuts.rs`: a crossed outline is refused in any cone cut; edges tangent at a vertex aren't called crossed; a turn within tolerance is kept where no curve was missed. Each fails without its rule.
- `check/marked.rs`: 600 seeded curves hold the twice-at-most shortcut.

**Runs**
- Linux hosted runners, the release suites of ryukei, ryustep, ryuformats and ryucad in 16 parts, the three pinned Voron assemblies included, at `d4c3eb123`: 15 parts pass (https://github.com/Seiraiyu/ryucad/actions/runs/52682256381), and the 16th after the comment below (https://github.com/Seiraiyu/ryucad/actions/runs/52690209579).
- Not in those parts: ryucad's `answer_peak` and `scale_bar`, which need its `bench` feature. Not run.
- The one test those parts skip, `offset_past_curvature_stops_soon_after_its_cancel`, passes on cox-worker-5.
- Fuzzing (boolean, general, self_union, intersect, tolerant) at `d4c3eb123` passes: https://github.com/Seiraiyu/ryucad/actions/runs/52682259032
- After `d4c3eb123`, two commits change only `docs/claude/kernel-booleans.md` and a comment in a unit test. The comment is one `every_free_meter_says_why` asks for: that test failed at `d4c3eb123`, in one of the 16 parts, which was run again at `32d745e96`.
- `7733f16e8` merges today's main, which had thinned the same test file (#2376). On it, in release: `lost_cuts` 18 of 18, `booleans` 37 passed and 1 ignored, clippy clean.
- Not run by me: macOS and Windows, which this PR's CI covers.

🤖 Generated with [Claude Code](https://claude.com/claude-code)


