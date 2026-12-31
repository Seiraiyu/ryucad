# Handover: busy X-ray lines (#2528), 2026-12-31 07:50Z

cox-worker-5 is out of use. Nothing below needs it.

## The branch

- `xray-busy-lines` at ca82ca22a is on origin, with main merged up to 3aba1b1d3 (#2596 and #2600 included). Both merges had no conflicts, and the branch's own lines are the same before and after them.
- **No pull request yet.** Its text is `PR-2528.md` beside this file, ready except for the suite counts, which are from before the merges. Its pictures are on `xray-busy-lines-pictures` (4419e4043; never merge it). The text links them by that commit, so keep the branch.
- `XRAY_FAINT` (0.5) is the one constant for how faint a small part may get; 0.35 was the other choice.

## Tests

**No suite has run on the branch since main was merged in.** The build I started after the move was cut off by the box restarting. The figures below are from 74d9be2cd, before the box moved.

- ryucad-app: 573 library, 197 window (3 ignored), 35 scene, 18 snapshots, 3 looks: all passed.
- ryucad: 1,900 library, 169 CLI (1 ignored), 108 determinism: passed, except `git::tests::the_worktrees_that_hold_the_project`, which fails on that box only because its Git is 2.39.5.
- Clippy and fmt clean. No recorded picture or hash changed.

One debug build of `ryucad` finished on the box after the move. Treat it as suspect: use nothing from that box's `target`.

## What is left

1. On another box, check out `xray-busy-lines` and merge main if it has moved.
2. Build and test, always with `RYUCAD_REQUIRE_GPU=1`, so a missing adapter fails and doesn't skip:

       cargo build -p ryucad --bin ryucad
       cargo test -p ryucad -p ryucad-app --lib --test cli --test determinism --test window --test scene --test snapshot --test looks
       cargo clippy -p ryucad -p ryucad-app --all-targets -- -D warnings
       cargo fmt --all -- --check

   One picture or hash changing means stop and tell the coxswain: none did before.
3. Put the new counts in `PR-2528.md`, open the pull request, and tell the reviewer and the coxswain its head.

## Drawing 59.D's pictures

ryucad-59 has since said they are drawing these on a hosted runner. This is for them, or for anyone else.

- **What drew the earlier ones here:** Debian 12's own packages, `mesa-vulkan-drivers` 22.3.6-1+deb12u2 with `libllvm15` 15.0.6 and `libvulkan1` 1.3.239, installed with apt (`sh scripts/apt-install.sh mesa-vulkan-drivers`). No environment variable chose the adapter: the box has no graphics card, so lavapipe is the only one.
- **The version need not match exactly.** The tests compare within a tolerance: each channel by `CHANNEL`, and at most a share `SHARE` of the pixels (in `tests/looks.rs` and `tests/snapshot.rs`). CI compares the same pictures on its Linux runners, with whatever Mesa their Ubuntu installs. So a hosted Linux runner can draw them.
- **cox-worker-1 and cox-worker-4:** earlier notes say they run the window tests with lavapipe. I haven't checked their Mesa versions or drawn there. Before drawing, run `--test looks` and `--test snapshot` on unchanged main: if they pass, that machine can draw.
- **On a machine with a real card,** set `VK_ICD_FILENAMES` to lavapipe's file in `/usr/share/vulkan/icd.d/` (`lvp_icd.x86_64.json` on Debian 12). With `UPDATE_SNAPSHOTS=1` the tests save whatever adapter draws, without checking that it's lavapipe.
- **The recipe,** in the 59.D checkout, one test program at a time (two at once share settings and mix up the themes):

      export RYUCAD_REQUIRE_GPU=1
      cargo build -p ryucad --bin ryucad
      UPDATE_SNAPSHOTS=1 cargo test -p ryucad-app --test looks -- the_eight_edit_panels_look_as_they_did the_panel_pieces_look_as_they_did the_window_and_the_icon_sheet_look_as_they_did
      cargo test -p ryucad-app --test looks
      cargo test -p ryucad-app --test snapshot

  Without `UPDATE_SNAPSHOTS`, a picture that differs is saved beside the kept one as `<name>-lavapipe.new.png`. Commit only pictures that really changed. A picture of the model alone must not change.

## Kept elsewhere

File set `ryucad-61-keep@v2`: the timing programs' sources, their uncommitted changes as diffs, the first Intel logs, notes, and a git bundle of old local commits. The paced Intel log is in `ryucad-xray-limits-log@v2`.
