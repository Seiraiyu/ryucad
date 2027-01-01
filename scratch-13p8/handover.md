# v0.13.8: handover (2027-01-01, before cox-worker-3's risky part at 09:00Z)

**State.** v0.13.8-pre.1 is published; release run 53029216174 and e2e 53096347750 are green. The e2e report is document 1899, passed by reviewer-2. The final tag is NOT pushed. It waits for David's answer on the two missed speed limits (interference 129.1 s against 120 s; script_burst 1.29 against 1.25) and for the coxswain's separate word.

**The final tag, on that word.** Two commands, never retried if auto mode refuses (tell the coxswain):
1. `git tag -a v0.13.8 0d432a22094f5401019b06412a44f4b40665ceb5 -m "ryucad v0.13.8"`
2. `git push origin v0.13.8`

**After it.** Checklist step 7 (`checklist.md`): the release run (same commit, so the full tests are skipped), 8 assets, latest release, PyPI 0.13.8 installs, the final e2e run. `notes-draft.md` goes under GitHub's generated list and is read back (also `cox files` set v0.13.8-notes, v1). Then the card's tag link and the README's install line. If David does not accept the misses, the notes' two speed entries change first.

**For v0.13.9.** #2816 (Smolhaj's recorded mass, ryuplm-release-2p3b) merges last, its value checked on the final picks: #2504 (#2544), #2355 (cox/release-13p9-2646), #2583, #2065.

**Where things are.** This branch: scratch-13p8/ (notes, report, checklist, results, scripts). Never merge it. Box-only copies under /home/stonelyd/rel13p7 are the published archives and raw outputs; all can be fetched or measured again.
