# v0.13.8: from PR to release

Nothing is tagged without the coxswain's word.

1. **Merge. Done 2026-12-31.** #2665 is on `release/0.13` as `0d432a22094f5401019b06412a44f4b40665ceb5`, the same tree as its reviewed head 56eab8e8a (CI 27/27, Mac run 52987046174, review passed). Nothing else goes into `release/0.13` before v0.13.8 is final. Epic 27118 is closed.
2. **Pre-release.** On the word: tag `v0.13.8-pre.1` at `0d432a22094f5401019b06412a44f4b40665ceb5`. Only after ryuplm v0.2.3's gate (52969539869) is over. The release run does the full gate, then publishes, then e2e.yml runs on Mac, Linux x64, Linux ARM and Windows. A red job: its test and cause before any rerun.
   - When the gate rerun (53029216174, attempt 2) is green: tell the coxswain **and ryuplm-release-2p3b**, who then does the strict speed run on pre.1's code with their one-command run (#2780). Its result goes in the e2e report, before the final tag.
3. **Assets.** 8 assets; the 5 archives match SHA256SUMS; `ryucad --version` gives 0.13.8-pre.1 and the tag's commit.
4. **By hand on the Linux x64 archive, v0.13.7's beside it.** On cox-worker-3: not between 08:00 and 12:00Z on 2027-01-01 (the box may be power-cycled); finish by 07:30Z or start after 12:00Z.
   - #2553: two loops adding 25 features each to one part, one through the daemon and one with `--no-daemon`: 50 in the part, `doctor` clean. v0.13.7 loses some.
   - `busy`: another process holds the project past 30 s: exit 4, `pid` and `method` named, nothing written, reads answered meanwhile.
   - #2587: no daemon reachable, Ctrl+C on a long command: cancelled, files unchanged. During the write: finishes.
   - #2620: Ctrl+C on a write that is waiting: not there after the lock frees.
   - #1875: a slow daemon start: the command waits and doesn't say `ran in process`.
   - #2588: edit with a window open in a clone with many branches: the time of another request, both versions.
   - #2574, #2628 in the window (Xvfb): Cancel while shapes load; close with a write waiting, both choices. The picture of *Not saved yet*.
   - The kernel didn't change: `last-release/byhand.sh` and `scripts/check.sh` give the same shapes and volumes as v0.13.7.
   - Known issues in the notes: `run/k2355-user.py`, `scripts/round.py`, `run/k2567.py`, `run/overlap2641.py` still give what the notes say.
   - **Scripts, each run on v0.13.7 and on a debug build of the picks on 2026-12-31, all right:** `run/cli138.py <ryucad> projects/grid-case`; `run/wclose.sh <bin> <out> <display> wait|stay|leave`; `run/wcancel.sh <bin> <project> <out> <display> cancel|none` (64 bodies for a release build: `v0.13.8/slow64`, the 8-body `slow` for a debug one); `run/wbranches.sh <bin> <out> <display>`; `run/k2355-360.py`. The figures in the notes from debug builds are measured again on pre.1.
5. **Notes.** Every figure in `notes-draft.md` measured before v0.13.8 is checked again on pre.1 or named as older.
6. **e2e report**, reviewed. It carries the Ctrl+C table (`ctrlc/r1/table.txt`, run 53063796644, #2768) and its limits: ryueda only, and no request that ended in the moment of the cancel. Then wait for the go.
7. **Final tag** `v0.13.8` on the go, at the same commit. Notes under the generated list and read back; latest; 8 assets; PyPI install; the final e2e run; the card's tag; the README's install line; epic 27118 closed.

**Smolhaj figures (from ryuplm-release-2p3b), for the report.** v0.13.8-pre.1 on the quiet runner (cpp-v3-runner-3, run 53093206987): volume 2.142340501647174e-6 ± 3.8340781540240637e-8 m³, area 0.002160448098681901 ± 5.225879978971496e-5 m², 19.22 s. Recorded in the test: 2.1423404921823934e-6 ± 3.834075368398429e-8 m³. To come: both versions on ubuntu-latest. v0.13.7 is measured on that one machine only.

**For v0.13.9.** PR #2816 (draft, ryuplm-release-2p3b, on release/0.13) records Smolhaj's mass again (#2389). It merges last: once #2504 (#2544), #2355 (cox/release-13p9-2646), #2583 and #2065 are all in, send ryuplm-release-2p3b that commit, or pass the request on to whoever makes the picks. Nothing merges before v0.13.8's final tag.
