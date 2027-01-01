# release 13p8: v0.13.8 e2e report (CI, and by hand on Linux x64)

**Result: v0.13.8-pre.1's fixes work, but the strict speed run missed two speed limits, and shipping with them waits for the owner.**

- **The overlap check** (interference from nothing, 10,000 parts): 129.1 s, limit 120 s.
- **`script_burst`** (a script beside an open window): 1.29 times as long in the strict speed run, limit 1.25. Repeated, it passed 4 of 5 runs, as v0.13.7 did. During the repeats the runner was loaded by something we don't know. In the strict speed run itself the test started at a load of 2.5, but right after our own build of it (#2815 changes that).

A third miss in that run isn't a speed: a recorded mass is out of date, and v0.13.7 misses it in the same way.

Otherwise, v0.13.8-pre.1 passes its full tests, after one rerun of two jobs, and the CI e2e on all four platforms. The checks by hand on its published Linux x64 archive found one small new fault, in a wait v0.13.7 doesn't have: #2686, a message that is missing. This is a fast patch, so the e2e is CI's (`e2e.yml`, design 1606), not an agent session's. The final tag isn't pushed.

- **The tag:** `v0.13.8-pre.1` is at `0d432a22094f5401019b06412a44f4b40665ceb5`, the head of `release/0.13`: PR #2665 on top of v0.13.7. It was published 2027-01-01 04:49 UTC as a pre-release with 8 assets. The 5 archives match `SHA256SUMS`, and the Linux x64 binary reports 0.13.8-pre.1 at that commit.
- **CI e2e:** run 53096347750 passed. Each runner installed the tag with the release's own installer, found its version in fresh shells, then ran the smoke script and `scripts/e2e`.

| Platform | v0.13.8-pre.1 |
|---|---|
| ubuntu-latest (x64) | passed |
| ubuntu-24.04-arm | passed |
| macos-latest (ARM) | passed |
| windows-latest (x64) | passed |
| summary job | passed |

- **The release run, 53029216174, is green** on its second attempt: full tests, installers on all four platforms, TestPyPI and PyPI, which has 0.13.8rc1 as a pre-release (job 164417648907), as for earlier release candidates.

## The two red jobs of the first attempt

Only these two jobs were rerun, on the coxswain's word. Both passed.

| Job | Test | Cause |
|---|---|---|
| devcontainer | `a_whole_circles_sides_are_probed_well_off_it` | A time limit: 349 ms against 250 ms. The kernel is the same as v0.13.7's, and main already runs this limit in release builds only (#2065). We take it for a slow machine. |
| ubuntu-latest | `ctrl_c_cancels_a_batch_and_writes_nothing` (ryueda) | A real, older weakness, filed as #2768: a cancel is lost if it arrives before the daemon has registered the request. |

**How often a Ctrl+C is lost (#2768).** Run 53063796644: debug builds of both versions on one Linux runner, 520 tries each. The table leaves out 30 tries a version at 100 ms, in which the signal ended the command before it had set up its handler, so no cancel was sent.

| Ctrl+C after | Machine | v0.13.7 | v0.13.8 |
|---|---|---|---|
| 300 ms | quiet | 0 of 40 | 0 of 40 |
| 300 ms | loaded | 189 of 189 | 22 of 187 |
| 600 ms | loaded | 29 of 30 | 28 of 30 |
| 1 to 4 s | loaded | 0 of 120 | 0 of 120 |

- No file changed after a cancel in either version. The command says "cancel sent" after 5 s and exits.
- **The loaded 300 ms row** counts only tries that got as far as handling the signal. There were 300 a version; in 111 (v0.13.7) and 113 (v0.13.8) the signal ended the command earlier. In 165 of v0.13.8's 187 the command stopped before it reached the daemon and wrote nothing.
- **Limits:** v0.13.8 does better in that row only. At 600 ms both versions lose nearly every cancel. Only ryueda was measured, in debug builds, not ryucad. No request ended at the very moment of the cancel.
- It isn't worse than in v0.13.7, so there is no pre.2. The release notes name it as open.

## The fixes, by hand

**The CI e2e doesn't run these.** Both columns are the published Linux x64 archives on cox-worker-3 (18 cores). Nothing else was building there, except during the #1875 row. The load average still read 78 as the window checks began, because other builds had stopped a minute before, and 12 falling to 9 during the rebuild times below.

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

- **Shapes and volumes are v0.13.7's.** The recorded results of the known issues, the checks by hand and the cone checks are the same as v0.13.7's, line for line, apart from times, folder names and the commit. (The log's DIFFERS lines for k2352, k2353, moved, near and refused compare with v0.13.6; those five files are byte for byte v0.13.7's.) So are #2567 (22 cases), #2641 (88 lines) and #2355 (68 of 360 whole-degree turns lose the hole, and a half turn cures all 68).
- **None of those is fixed here, as the notes say.**
- **Rebuild speed: no slowdown that we can measure.**
  - The plate with 400 hexagonal holes took 3.00 s in both versions (medians of three runs, in turn).
  - The 200-hole panel was about 4% slower in all three pairs: 0.215, 0.215 and 0.215 s in v0.13.7, 0.223, 0.224 and 0.228 s here, with the same CPU time.
  - **That didn't repeat.** 40 more pairs, in changing order on an idle machine, gave medians of 213.4 ms and 214.4 ms, and v0.13.8 was the slower in 23 of 40. Three small commands took the same time in both versions.
  - No speed limit covers this panel.

## The strict speed run

**Failed, with three misses.** Run 53093206987, by ryuplm-release-2p3b, 05:15 to 05:54Z: pre.1's code plus the test list and its scripts. The comparison with OCCT passes. On the quiet runner 28 of 31 rows pass.

| Miss | Measured | Limit | What is known |
|---|---|---|---|
| `scale_bar`: interference from nothing, 10,000 parts | 129.1 s | 120 s | Known, #2414. The fix, #2511, is on main and not on this line. ryuplm-release-2p3b gives 122 to 134 s for v0.13.6's code. v0.13.7 wasn't measured. The load average was 39 when this step began, left by our own step before it |
| ryustep `smolhaj_body_5_weighs_in_bit_for_bit` | volume 2.142340501647e-6 m³ | 2.142340492182e-6 m³, exactly | Not a time: that took 19.2 s, limit 30 s. **The recorded value is out of date, and was in v0.13.7 too** (#2389). v0.13.7 gives the same volume, area and bounds to the last bit (run 53097576201, on ubuntu-latest; v0.13.8-pre.1 measured there and on the quiet runner). The value is 4 parts in a billion above the recorded one, far inside its bound of ± 3.83e-8 m³. Main recorded it again in #2411 |
| ryucad-app `script_burst`: one process a call, with a window open | 1.29 times as long (1.29, 1.35 and 0.67) | 1.25 | The miss stands, but one run can't judge this test on that machine: see the repeats below |

**`script_burst` repeated** (run 53097576201, the same runner, 06:26 to 06:37Z, strict). Each figure is the time with a window open over the time with none. Each of the five runs is judged on the median of its three rounds.

| Version | One session: the five medians | One process a call: the five medians | Runs that missed a limit |
|---|---|---|---|
| v0.13.8-pre.1 | 0.71, 0.54, 1.07, 0.91, 0.86 | 0.90, 0.87, **1.42**, 0.97, 0.81 | 1 of 5 |
| v0.13.7 | 0.76, **1.37**, 0.86, 0.99, 0.67 | 0.90, 0.97, 1.02, 0.87, 0.92 | 1 of 5 |
| main 6e58badd9 | **1.49**, 0.64, 0.55, 0.60, 0.66 | 0.91, **1.41**, 0.93, 0.99, 0.94 | 2 of 5 |

- Over all 15 rounds the medians are 0.89 and 0.93 for v0.13.8-pre.1, and 0.88 and 0.91 for v0.13.7. Single rounds go from 0.31 to 2.65 for v0.13.8-pre.1 and from 0.32 to 2.58 for v0.13.7.
- **The machine wasn't quiet:** the load average at the start of a run went from 6 to 58, from an unknown source. Three warm-up runs before them, one a version, all passed. So this shows no slowdown, but it can't rule out a small one.
- One of main's two bad runs stopped at another check of the same test (how often the daemon may publish).
- On an idle hosted machine main gave 0.96 and 0.95 (run 53097721609). v0.13.8 wasn't run there.

**Decisions:** the coxswain ships v0.13.8 with the Smolhaj miss as it is. The two missed speed limits wait for the owner, who has the question. The final tag comes after the owner's answer, this report's review and the coxswain's word.

## Not run

- By hand: anything on macOS, Windows or Linux ARM.
- By hand: closing with Quit, or by logging out, on a Mac (#2628).
- By hand: Ctrl+C while a command without the daemon is already writing its files (#2587's other half).
- The notes' "56 seconds instead of 27" for Cancel comes from #2574's own model of 101 shapes, not from this check. Here the 64 shapes take 3 to 4 s, too few to show it.
- The agent e2e scripts.
- After the final tag: its own CI e2e, PyPI's 0.13.8, and that it is the latest release.

## Issues

- **Filed:** #2768, a lost Ctrl+C, older than this release. Open.
- **New in this build, fixed on main only:** #2686. A write with `--no-daemon` that waits for another process says nothing until `busy` comes after 30 s. v0.13.7 doesn't wait at all. Seen again here, and added to the known issues in the draft notes.
- **Known issues, in the release notes:** #2504, #2293, #2337, #2396, #2641, #2567, #2355, #2354, #2343, #2351, #2353, #2352, #1950, #2420, #2254, #2195, #2583, #2686 and #2768. These are the ones we know of, not a full count.
- **Milestone v0.13.8:** no open issues; 9 are closed.
