# Handover: ryueda #2618 and #2543 (2026-12-31, before cox-worker-3's power cycle)

Never merge this branch. Paths are relative to $HOME.

## #2618: an agent's write drawn within 300 ms
RTX 5060, cox-worker-3 quiet, 3 runs of 10 writes each, order changed each round (`ten1.txt`, `tensum.py`):

| version | median | worst | over 300 ms |
|---|---|---|---|
| main 3aba1b1d3 | 464 | 494 | 30/30 |
| #2624 (73791b545) | 315 | 365 | 23/30 |
| main + #2604 #2615 #2617 #2624 (667baea0d) | 298 | 320 | 14/30 |

- Builds: run 52933120524, artifacts frames-tenmain, -tenpr, -tenship, kept 3 days. Scripts: `ten.py` (the test), `ten.yml`, `ten.sh`.
- `prof-ten`: one profiled run of the last version. `timings.json`: the daemon's timings by request, from a second run.
- #2624 merges as it is ("For #2618").

Second PR, NOT STARTED (no code written). Three separate commits on top of #2624, aim worst < 270 ms:
1. `history.log` (44 ms under the daemon's lock) and `activity.log` (~12 ms, nearly all publish) are served before `board.scene`. history.log goes over the window's second connection and takes the lock while the first is still on activity.log.
   Plan: work history out in `server::prepare`, off the lock; under the lock use it only if `session.files()` is still the same Arc after the refresh, else work it out again. No request passes another. Test: an answer after a write already answered has that write.
   OPEN: why it costs 44 ms here, where the board is in no Git repository and it should fail at once. Not explained yet; find out first.
2. `publish_boards` works out lint `Sums::of` and compares all findings after every request (publish is 8-12 ms each, not yet split by part).
   Plan: skip when the BoardCheck is the same one as last told (Weak::ptr_eq) and `lint::prefs` is equal. `Lints` has no PartialEq yet. Test: a rules file edited outside the session is still told.
3. `scene.gather` (23 ms, one thread) in `board/scene.rs` `owners_with`.
Scene stages, medians in ms: gather 23, token 15, flatten 14, puts 14, publish 12, hash 11, overlays 8, drawn 7, nets 5, lint 3, keep 3; request 140.
Then build and time each cut, and v0.4.4's pick branch when ryueda-release-4p3 sends its commit. If the cuts don't get there, the table goes to the coxswain for David.

## #2543: Show on macOS
Run 52934807879 (branch scratch/ryueda-2543-mac, `mac.yml`, `norest.py`): main 42b74b820 against 1fb21fe27, 68 runs a side, two Macs. It goes on without the box; nothing watches it once the box is down, so its result must be looked up.
- Branch clean and main failing at about the old rate (19/66 and 17/66): close #2543 by hand with the figures. #2617 is merged.
- One failure on the branch: tell the coxswain at once.
- Main clean too: it proves nothing; #2543 stays open.

## Later
Library list (#2610, mine). Clean-up of scratch branches and worktrees.
