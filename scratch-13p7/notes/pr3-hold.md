**On hold: not in v0.13.7.** This refuses a correct unite with no touching shapes, and putting that right needs a kernel change. It moves to the next 0.13 patch. It also waits for main's fix (#2523).

The fix for #2504 on release/0.13. Combining a small box with a sphere could return the whole box, the bare sphere or an empty body, with no error, when an edge of the box all but touched the surface.

**This is half of main's fix.** It refuses these cuts and doesn't build them. Main builds many of them, through its second look at a boolean, which 0.13 doesn't have.

- **What changes:** where a cut ends inside a piece's face, the kernel looks at points on both sides of it, and refuses if one is certified on the other side of the cutting body and would have been treated differently from the rest of the piece.
- **Files:** ryukei's `boolean/classify.rs`, `divide.rs`, `mod.rs` and `select.rs`, two lines in `intersect/mod.rs`, and the kernel-booleans guide. The rest is tests; `drawing/section.rs` in ryucad changes in its test module only.
- **Commits:** the five of `cox/pick-2504-0.13` (98f7895cc..1200cd229), cherry-picked onto d85789c14 without conflicts. The changed lines are the same as on that branch.
- **Goldens:** no golden file changes.
- **Tests so far, by fix-2344:** hosted 0.13 suites at 13bd9bb23 (ryukei, ryustep with ryuformats, ryucad's library) passed, except one tolerant drill test, which the last commit changes. On that commit, `lost_cuts` (20) and `tolerant_booleans` (16) pass locally.
- **On this branch, Linux x64:**
  - Both sphere poses through `ryucad`: all six operations are refused with `boolean_failed`. With the box moved 0.001 or 0.01 mm either way, all three operations build and their volumes agree.
  - The known-issue cases in the release notes (342 operations, most of them boxes near a cone's side), against the published v0.13.6: 21 that were wrong are now refused, and the 235 that were right are still right. 3 needle-thin cones are still wrong (#2355), and 37 joins still leave a faulty body that `check` reports (#2353).
  - In release: `lost_cuts`, `booleans`, `snug_fits`, `boolean_props`, `tolerant_boolean_props` and `blend_booleans` pass. In debug: ryukei's `determinism` and ryucad's drawing library tests pass.

🤖 Generated with [Claude Code](https://claude.com/claude-code)
