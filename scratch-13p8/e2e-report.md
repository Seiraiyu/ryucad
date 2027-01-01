# release 13p8: v0.13.8 e2e report (CI, and by hand on Linux x64)

**Draft. Two results are still missing: the CI e2e on the four platforms, and the strict speed run.** So far v0.13.8-pre.1 passes its full tests, after one rerun of two jobs, and the checks by hand on its published Linux x64 archive found nothing wrong that v0.13.7 doesn't also have. This is a fast patch, so the e2e is CI's (`e2e.yml`, design 1606), not an agent session's. The final tag isn't pushed.

- **The tag:** `v0.13.8-pre.1` is at `0d432a22094f5401019b06412a44f4b40665ceb5`, the head of `release/0.13`: PR #2665 on top of v0.13.7. It was published 2027-01-01 04:49 UTC as a pre-release with 8 assets. The 5 archives match `SHA256SUMS`, and the Linux x64 binary reports 0.13.8-pre.1 at that commit.
- **CI e2e:** PENDING. It starts when the release run ends.
- **The release run, 53029216174:** the full tests are green on the second attempt, and the installers pass on Linux ARM, macOS and Windows. PENDING at 05:21Z: the install on ubuntu-latest and TestPyPI, both waiting for a runner.

## The two red jobs of the first attempt

Only these two jobs were rerun, on the coxswain's word. Both passed.

| Job | Test | Cause |
|---|---|---|
| devcontainer | `a_whole_circles_sides_are_probed_well_off_it` | A time limit: 349 ms against 250 ms. The kernel is the same as v0.13.7's, and main already runs this limit in release builds only (#2065). We take it for a slow machine. |
| ubuntu-latest | `ctrl_c_cancels_a_batch_and_writes_nothing` (ryueda) | A real, older weakness, filed as #2768: a cancel is lost if it arrives before the daemon has registered the request. |

**How often a Ctrl+C is lost (#2768).** Run 53063796644: debug builds of both versions on one Linux runner, 520 tries each.

| Ctrl+C after | Machine | v0.13.7 | v0.13.8 |
|---|---|---|---|
| 300 ms | quiet | 0 of 40 | 0 of 40 |
| 300 ms | loaded | 189 of 300 | 22 of 300 |
| 600 ms | loaded | 29 of 30 | 28 of 30 |
| 1 to 4 s | loaded | 0 of 120 | 0 of 120 |

- No file changed after a cancel in either version. The command says "cancel sent" after 5 s and exits.
- **Limits:** only ryueda was measured, not ryucad. No request ended at the very moment of the cancel. In 111 (v0.13.7) and 113 (v0.13.8) of the 300 loaded tries at 300 ms, the signal ended the command before it had set up its handler, so no cancel was sent.
- It isn't worse than in v0.13.7, so there is no pre.2. The release notes name it as open.

## The fixes, by hand

**The CI e2e doesn't run these.** Both columns are the published Linux x64 archives on cox-worker-3 (18 cores). Nothing else was building there, except during the #1875 row.

| Fix | v0.13.7 | v0.13.8-pre.1 |
|---|---|---|
| #2553: two loops add 25 features each to one part, one of them with `--no-daemon` | 50 answered ok, 45 kept | 50 answered ok, 50 kept, `doctor` clean |
| #2553: a write while another process holds the project | no lock | `busy` after 30.0 s, exit 4, nothing written; a read meanwhile answers at once |
| #2620: Ctrl+C on a write that is waiting | no lock | not written after the project is free |
| #2587: Ctrl+C on a rebuild that runs without the daemon | ignored: it runs to its end 2.5 s later, exit 0 | `cancelled` in 0.1 s, exit 4 |
| #1875: the daemon held still for 12 s as it starts | gives up after 5.2 s and runs in process | waits, says so, and the daemon answers at 12.1 s |
| #2588: the longest read after each of 12 edits, window open, 150 branches, 2,500 commits | 801 to 824 ms | 5 to 9 ms |
| #2574: Cancel while the window loads 64 shapes | all 64 load anyway | none load, and the window offers *Load the rest* |
| #2628: the window closed while its edit waits | not run | *Not saved yet*. Left alone, it closes once the edit is saved. *Don't close* keeps the window and the edit. *Close anyway* closes, and the edit is lost, as it warns |

The window ran on a virtual screen with software drawing.

- **Shapes and volumes are v0.13.7's.** The recorded results of the known issues, the checks by hand and the cone checks are the same, line for line, apart from times, folder names and the commit. So are #2567 (22 cases), #2641 (88 lines) and #2355 (68 of 360 whole-degree turns lose the hole, and a half turn cures all 68).
- **None of those is fixed here, as the notes say.**
- **Rebuild speed is the same,** three runs each in turn: 3.00 s in both for the plate with 400 hexagonal holes. The 200-hole panel took 0.215 s in v0.13.7 and 0.224 s here (medians).

## The strict speed run

PENDING. Run 53093206987, by ryuplm-release-2p3b, on pre.1's code plus the test list and its scripts. Started 05:15Z.

## Not run

- By hand: anything on macOS, Windows or Linux ARM.
- By hand: closing with Quit, or by logging out, on a Mac (#2628).
- By hand: Ctrl+C while a command without the daemon is already writing its files (#2587's other half).
- The notes' "56 seconds instead of 27" for Cancel comes from #2574's own model of 101 shapes, not from this check. Here the 64 shapes take 3 to 4 s, too few to show it.
- The agent e2e scripts.
- After the final tag: its own CI e2e, PyPI's 0.13.8, and that it is the latest release.

## Issues

- **Filed:** #2768, a lost Ctrl+C, older than this release. Open.
- **In this build, fixed on main only:** #2686. A write with `--no-daemon` that waits for another process says nothing until `busy` comes after 30 s. Seen again here.
- **Known issues, in the release notes:** #2504, #2293, #2337, #2396, #2641, #2567, #2355, #2354, #2343, #2351, #2353, #2352, #1950, #2420, #2254, #2195, #2583, #2686 and #2768. These are the ones we know of, not a full count.
- **Milestone v0.13.8:** no open issues; 9 are closed.
