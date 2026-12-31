The fixes for ryucad v0.13.8, picked from main in main's order onto `release/0.13`. Roadmap release 13p8.

| On main | Issues | Lines that differ from main's commit |
|---|---|---|
| #2599 | #2588 | none |
| #2621 | #2613, #2614 | none |
| #2564 | #1875, #1878 | none |
| #2597 | #2553, #2572 | 23, seven conflicts, below |
| #2627 | #2620 | none |
| #2619 | #2587 | 9, one conflict in a test, below |
| #2576 | #2574 | none |
| #2636 | #2628 | one button and two pictures, below |

`release/0.13` with #2652 is merged in.

## What users will notice

- A command that starts the daemon waits up to 60 s for it while it is alive (it was 5 s, after which the command ran by itself).
- One process writes to a project at a time. A write waits up to 30 s for another process's, then answers the new error `busy` (exit code 4) and writes nothing.
- A window closed, or a project left, just after an edit waits for the edit to be saved. After 2 s it says *Not saved yet* and lets the person choose. On a Mac this covers Quit too.

## Conflicts, and what was kept

In each, 0.13's own text stays, plus only what the pick adds or needs.

**#2597**
1. `ryu-doc/src/error.rs`, the codes: added `AmbiguousRef` (0.13 lacked it, and #2572 needs it) and `Busy`. Main's neighbouring codes, which 0.13 has no use for, are left out.
2. `ryu-doc/src/error.rs`, their text: the same two.
3. `ryu-doc/src/error/details.rs`, with its golden `details.txt`: the details of those two.
4. `ryueda/tests/cli.rs`: only `two_processes_editing_a_block_lose_nothing`.
5. `ryuplm/src/load.rs`: only `fn only`. Main's `apply_writes`, `undo` and `item_mut` belong to other work; the new test uses `items.get_mut` in place of `item_mut`.
6. `docs/claude/shared-crates.md`: the write lock's bullet, not the one about #2566.
7. `python/src/ryucad/_codes.py`: `AMBIGUOUS_REF` and `BUSY`.

Also by hand, after CI's first run: `Busy`'s details declare `method`, which every code may already carry, to say what it holds there. Main's test `the_table_is_well_formed` allows that since #2047, which isn't on 0.13, and 0.13's own refused it. This takes main's version of that one test and its comment. Nothing else of #2047 is taken, and no golden changes.

**#2619**
- `ryueda/tests/cli.rs`: 0.13's `ryueda batch` doesn't print its progress (#2135), so `cancelled_batch` keeps 0.13's 300 ms wait and its skip when the batch has already finished. The held test beside it, `ctrl_c_on_a_batch_run_in_process`, is main's unchanged and doesn't depend on timing.

**#2636**
- Five files conflicted, `ui/app.rs` in the three apps and `tests/window.rs` in ryucad-app and ryueda-app, only because 0.13 lacks what main has beside its lines: the link opener (#1967) and newer window tests. All of #2636's own lines are in, and none of the others.
- `ryu-app/src/closing.rs` drew *Don't close* with `ryu_app::buttons`, which is main's new look (#2457) and isn't for 0.13. Here it is filled as 0.13's own Apply button is.
- `closing-light` and `closing-dark`, the message's pictures in ryuplm-app, are redrawn in 0.13's look.
- This PR's CI runs only library tests on a Mac, so the closing and Quit tests are run there by a throwaway workflow, linked in a comment.

## Known difference from main

#2571 (#2566) isn't on this branch, so ryueda here doesn't count four requests as writes: `title_block.put`, `title_block.remove`, `style.title_block.set` and `style.lock`. They don't take the new lock. This line releases ryucad only, whose list of writes #2571 didn't change.

## Checks

Only `ryu-doc`'s tests were run locally (all pass): this PR's CI is the build and test of the picks together. The ones to read are #2597's `two_processes_adding_features_lose_none` (two processes write 25 features each to one part at the same time, one through the daemon and one without it, and all 50 must be there), `two_processes_editing_a_board_never_write_from_one_revision`, `two_processes_editing_a_block_lose_nothing` and `a_write_kept_waiting_is_busy_and_a_read_is_not`.

🤖 Generated with [Claude Code](https://claude.com/claude-code)
