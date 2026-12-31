# release 13p7: v0.13.7 e2e report (CI, and by hand on Linux x64)

**Result: v0.13.7-pre.1 passes the CI e2e on all four platforms, and the checks by hand on its published Linux x64 archive found nothing new wrong.** This is a fast patch, so the e2e is CI's (`e2e.yml`, design 1606), not an agent session's. The final tag isn't pushed; this report covers the pre-release only.

- **The tag:** `v0.13.7-pre.1` is at `d85789c14a6d77e1628329ae970af0412f740131`, the head of `release/0.13`: PR #2531 (the fixes) and PR #2536 (#2533) on top of v0.13.6. It was published 2026-12-31 09:49 UTC as a pre-release with 8 assets. The 5 archives match `SHA256SUMS`, and all 8 downloaded files match the digests GitHub gives.
- **CI e2e:** each runner installed the tag with the release's own installer, then ran the smoke script and `scripts/e2e/ryucad`.

| Platform | v0.13.7-pre.1, run 52945929879 |
|---|---|
| ubuntu-latest (x64) | passed |
| ubuntu-24.04-arm | passed |
| macos-latest (ARM) | passed |
| windows-latest (x64) | passed |
| summary | passed |

- **The gate:** release run 52897042795 ran the full tests at that commit: all 42 jobs green on the first attempt, the installer and Python package jobs among them. PyPI has 0.13.7rc1.

## The fixes, by hand

**The CI e2e doesn't run these.** Both columns are the published Linux x64 archives on cox-worker-3 (Core Ultra 5 250K Plus, 18 cores).

| Fix | v0.13.6 | v0.13.7-pre.1 |
|---|---|---|
| #2424, the issue's cone and block: `mass` after `unite` | -1,161 cm³ ± 1,231 | 70.200 cm³ ± 0.00004 |
| #2424, the same after `subtract` | -1,231 cm³ ± 1,232 | 0.000276 cm³ ± 0.000006 |
| #2360: `render` and `mesh` of a body with a face that can't be drawn | no warning | the missing face is named |
| #2419: the same body in the window | "1 unmeshed" in the solid's row, nothing in the status line | "1 face missing" in the row and in the status line |
| #2459: `mass` of the same body | reason `unsupported`, "geometry no measure covers" | reason `face_unmeshed`, the face named |
| #2281: the daemon killed while the window loads 8 shapes | 0 shapes after 18 s | all 8 at the first look, 3 s after the kill |

The window ran on a virtual screen with software drawing.

- **v0.13.6's own fixes still hold:** #2344, #2327 and #2286, all 7 lines of the check script.
- **Known issues, against v0.13.6's recorded results** (431 lines in 10 files): 5 files are the same. In the other 5, 56 volumes move by at most 0.00009 mm³, and 37 joins that fail `mass` now say `face_unmeshed` instead of `unsupported` (#2459). Nothing else differs.
- **#2504 isn't fixed here, as the notes say.** All 49 poses of a box beside a sphere, a cylinder or a torus give v0.13.6's results line for line. In the 7 poses that all but touch, `join` and `intersect` are wrong (on the 3 tori, by the whole torus) and `cut` is refused. In the 42 with the box moved by 0.0001 to 0.01 mm, all three operations are right.
- **#2641, a hole lost at a cone's tip, is in this build and in v0.13.6 alike.** With the hole's wall 5 nm from the tip, `subtract` returned the whole cone in all 11 poses tried; `rebuild` and `check` pass with only `feature_no_effect`. In the issue's own pose `intersect` fails with `body_emptied` and `unite` with `boolean_failed`. Moved 0.1 mm sideways, 19 of 22 are right and 3 are refused, never both ways for one pose. Moved 0.001 or 0.01 mm, 26 of 44 are refused and 18 are right. Right means the cut volume agrees with a separate numerical integral to 0.02%.
- **#2567's torus, plug and ball: also in both.** `intersect` in one step gives 16,685 mm³ where 6,816 is right. `rebuild` and STL export succeed; `check` fails with `faces_intersect`. With the plug moved 0.01 mm along its axis it is right.
- **#2553, an edit lost when `--no-daemon` runs beside a daemon,** happens here: 50 adds from two loops, 47 answered ok, 39 listed. `doctor` reports features missing from the list as `orphan_feature`. v0.13.6 does the same: 48 answered ok, 41 listed.
- **The bored ring (#2583)** still leaves a face that can't be meshed; `render` now says so.

## Speed

Both published archives in turn, three runs each, an empty cache, no daemon, on a box with no other heavy work. Medians, on four threads:

| | v0.13.6 | v0.13.7-pre.1 |
|---|---|---|
| Rebuild of a plate with 400 hexagonal holes (#2450) | 3.99 s, 7.6 s of CPU | 3.16 s, 4.2 s of CPU |
| Rebuild of an `offset` form with nearly touching corners (#2449) | 1.97 s | 0.40 s |
| `check` of a small empty part beside a coloured 200-hole panel (#2452) | 1.41 s | 0.01 s |
| `check` of that panel (#2451) | 4.70 s | 2.66 s |

- On all 18 cores the plate goes from 3.16 s to 2.92 s only, with half the CPU time (8.9 s to 4.4 s), and the form from 1.75 s to 0.20 s.
- The plate's and the form's volumes are the same in both versions.
- **The draft notes gave larger times from another box** (for the plate, 8.5 s to 5.4 s). They now give the four-thread figures above, and "45% less CPU time" where they said "less than half".

## Not run

- By hand: anything on macOS, Windows or Linux ARM.
- By hand: #2533, the crash on Save motion. A window test repeats the crash, and it is in the gate.
- By hand: the `mass_uncertain` warning. No part tried here gave it; the #2424 part now weighs right, so it doesn't warn.
- By hand: `measure_failed` for a mesh that would be too large (#2459's other half). Unit tests cover it.
- The strict `scale_bar`, and the agent e2e scripts.
- After the final tag: its own CI e2e, PyPI's 0.13.7, and that it is the latest release.

## Issues

- **No new bug was found, so none was filed.** #2641, #2567 and #2553 were added to the known issues after the first review of this report.
- **Known issues, in the release notes:** #2504, #2641, #2567, #2293, #2337, #2396, #2353, #2355, #2354, #2343, #2351, #2352, #1950, #2420, #2254, #2195, #2588, #2574, #2587, #2553 and #2583. **These are the ones we know of, not a full count.** `check`, or a look at the result and its volume, catches most of the wrong shapes among them, but not all: #2641 passes `check` with only a `feature_no_effect` warning. #2504, #2351, #2353, #2354 and #2355 can also give a wrong body with no error, as in v0.13.6.
- **Milestone v0.13.7 (#41):** no open issues; all 5 are closed. One of them, #2405 (imported fan blades with missing faces), is fixed on main only: this release names those faces but doesn't draw them, as the notes say.
