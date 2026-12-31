# v0.13.7: handover from cox-worker-3, 2026-12-31 about 09:30Z

Written because the box may be power cycled. `STEPS.md` still holds the full list; this says where it stands.

**Gate:** run 52897042795 (v0.13.7-pre.1, d85789c14a6d77e1628329ae970af0412f740131). My last reading, 09:07Z: 31 of 32 jobs done, none red. The coxswain watches it now. My two procs on cox-worker-3 (`gate`, `elapsed`) are stopped; restart them with `scripts/wait-jobs.sh 52897042795` and an hourly echo.

**Done, all on v0.13.6 (its Linux x64 archive, SHA-256 checked), in `results/cox-worker-3-0136`:**
- `check.sh`: all 7 lines ok. #2286's two parts are now in `last-release/2286`.
- `mass cols` in projects/hole: `measure_failed`, reason `unsupported`, "geometry no measure covers".
- `run/known-issues.sh`: `round` equals `results/round-new.out` line for line.
- `window/w2281.sh`: blank after the daemon's kill, "meshes 0, asked 0" from 3 to 18 s (`window-w2281.png`).
- `window/wopen.sh`: "1 unmeshed" in the row, nothing in the status line (`window-hole.png`).

**Nothing has been run on v0.13.7-pre.1.** Left, once it is published:
1. `run/fetch.sh v0.13.7-pre.1`: 8 assets, SHA256SUMS, the Linux x64 archive unpacked. Then the CI e2e run.
2. On its archive: `last-release/check.sh`, `mass cols`, `run/known-issues.sh <ryucad> <out>`, `run/byhand.sh <ryucad> <out>` (compares with `results/byhand-0136`; it has only been syntax-checked), and both window scripts, one after the other: w2281 finds its daemon by the archive's path.
3. Speed, on a quiet box (ask ryueda-27, wait for "quiet"): `run/speed.sh <old> <new>` (only syntax-checked), then `scripts/check-speed.sh <old> <new>`. Correct the notes from them.
4. The e2e report, then STEPS.md's 6 and 7. The final tag needs the coxswain's go.

**Window scripts:** auto mode blocked `wopen.sh` once. David then allowed both scripts on v0.13.6 and v0.13.7-pre.1 (task 01MB5H091SE4WYJHMFV4JBSTK0): virtual screen, a copy of the small project, writing only inside ~/rel13p7, stopping only what they started. If blocked again, send the coxswain the exact command.

**Paths:** the scripts expect this folder at `/home/stonelyd/rel13p7/scratch-13p7`, with `../tmp` and `../x/shot.py` (a copy of `window/shot.py`) beside it, and `run/` at `../run`. The lavapipe driver file is `lvp_icd.json` on cox-worker-3 and `lvp_icd.x86_64.json` on cox-worker-5.
