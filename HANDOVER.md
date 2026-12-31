# Handover, 2026-12-31: #2544, #2546 and what follows

cox-worker-5 rebooted twice and `/tmp` was cleared both times. **No result computed there since the move is on this
branch**, so none needs marking. What ran after the move (two kernel builds and perhaps the start of the aimed run) is lost;
redo it. The aimed results in `save/a13` were all computed before the move.

## 1. The aimed layouts on 0.13 (judges #2544's narrower rule)

15,000 layouts, three operations each. C is release/0.13 at d85789c14, D is 3d257d7d4 (`scratch/pick-2504-0.13.7`).

- **Done:** C 9,659, D 9,713. **Left:** C 5,341, D 5,287; the exact seeds are in `save/a13/left-C0..5` and `left-D0..5`.
- **So far, not judged:** of 28,695 results on both, 28,516 are the same and 179 went from built to refused. None went from
  refused to built, and no body changed otherwise.
- **To judge:** each refusal must replace a wrong body, unless it lies within about 0.1 µm of touching. A right body refused
  at a larger gap breaks the bar: show the coxswain before pushing. A few right ones refused at about 15 nm are expected,
  as on main.

Resume, from a checkout of the repo (about 25 minutes on 6 cores after the builds; `JOBS` sets the cores, 4 by default):

    git worktree add /tmp/scr-2353 scratch/compare-sets
    git worktree add --detach /tmp/pick-2504 3d257d7d4; git worktree add --detach /tmp/base-013 d85789c14
    mkdir -p /tmp/s2344/j2; cd /tmp/scr-2353; cp save/s2344/* /tmp/s2344/; cp -r save/j2/. sets/j2 sets/zz_j2*.rs sets/judges/zz_j2*.rs save/a13 /tmp/s2344/j2/
    bash /tmp/s2344/resume13.sh

It ends with `AIM13-DONE`. In `/tmp/s2344/j2/a13`: `keys` lists the rows that differ, `j-*` is the first judging and `k-*` the
fine mesh's, for rows the first calls LOOK or RIGHT. `WRONG` on C is what a refusal should replace. Where the judges
disagree, look at an exact point by hand (`point_in_body` is wrong beside slivers, #2416).
Build the two kernels in separate target folders, as the script does, and check that the binaries differ.

## 2. Hosted suites for 3d257d7d4

- **Run 52912108739:** passed so far: ryukei (lib and 1 to 5), ryustep and formats, ryucad lib, 2 and 3. "ryucad bars" and
  "ryucad corpus" were still running when this was written.
- **"ryucad 1" failed on my setup, not on the kernel:** I had added `answer_peak`, which needs `--features bench`, so cargo
  refused the command and none of the job's tests ran.
- **Run 52923364845** runs that job again, and `answer_peak` with its feature. It was queued.
- The suites on the box never finished: 29 of ryukei's test files had passed at the last count, none failed. The hosted run
  covers all of them. `scale_bar` (needs bench) was not run.

## 3. Then #2544

When 1 is judged and 2 is green (#2523, the third condition, is merged as 420a1f36c):

1. Push 3d257d7d4 to `cox/release-13p7-2504`: a fast-forward from 108e6f514. Never force.
2. Give release-13p5 the commit and this agreed note: "A box that slightly overlaps a sphere, cylinder or torus no longer
   makes the whole solid disappear, or comes back whole when it should be cut: such a cut is now refused with an error. Not
   covered: overlaps or overhangs under about 2 µm, which may still be treated as touching (#2592), and boxes only a few
   micrometres across (#2522). One layout, 37 nm from touching, still loses the solid (#2580)."
3. Tell the coxswain and the reviewer. For the PR text: on 24,000 boxes 880 results went from built to refused, all 880 wrong
   before, and whole solids lost fell from 566 to 2 (that was on the older base, 98f7895cc).
4. The three Vorons, the OCCT race, timing and fuzz: hosted, from a scratch commit, once the coxswain says v0.13.7's gate has
   ended. `scratch/2504-suites` has the jobs. Never dispatch on the PR's own head.

## 4. #2546

`cox/fix-2546-volume-checks`, e58aa5841. Tests and test kit only. No PR yet.

- **Done before the move:** the debug run of its nine files, clippy, fmt, `release_only`; the swap of the issue run again (40 of 45
  tests now fail on both swaps, the other five pass on uncut, rightly); both strip tests fail on cbb25adfe. The debug run
  came before e58aa5841, which only replaces four `f64` maths calls by `ryukei::math`'s.
- **Left:** a release run of the nine files on that head (the last one was void: an older kernel in the build folder), then the PR, with
  the text in `save/s2344/pr2546.md`:

      cargo test --release -p ryukei --no-fail-fast --test lost_cuts --test tolerant_booleans --test seams --test booleans --test boolean_props --test thin --test snug_fits --test mirror --test fuzz_regressions

## 5. After those

- **#2500:** waits for #2355 (fix-2284-2285's). `scratch/2356-main-merge` (321d2b10f) is its merge with main, not built or
  tested. Take main in once #2355 is merged, rerun everything, push once.
- **#2522:** paused, `scratch/2522-wip`. **PR B** (the `check` half of #2353): `cox/fix-2344-check`; see also
  `scratch/save-fix-2353-outline-near-tip` and `scratch/save-fix-2344-lost-cut`.
- fix-2284-2285 may use this branch's `sets/` for #2355 (`sets/README.md`). That form of the workflow has not run yet.
