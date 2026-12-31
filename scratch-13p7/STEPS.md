# v0.13.7: what is left

State on 2026-12-31, 06:00Z. `v0.13.7-pre.1` is tagged at d85789c14a6d77e1628329ae970af0412f740131 (the head of release/0.13). Its full gate is run 52897042795, on GitHub-hosted runners only. No final tag.

1. **Gate.** `scripts/wait-jobs.sh 52897042795` reads it every 25 minutes. Report a red job with its test and cause before any rerun.
2. **Pre-release.** The same run publishes it when green, then `e2e.yml` starts by itself on macOS, Linux x64, Linux ARM and Windows. Check: 8 assets, the archives' SHA-256 against SHA256SUMS.
3. **By hand, on the published Linux x64 archive** (`B` = its folder, v0.13.6's archive beside it). The scripts have paths under /tmp/c13p7 and /tmp/c13p5 written in: change them.
   - `window/w2281.sh B projects/slow OUT 81`, run through `window/ns.sh`: the daemon is killed while the shapes load. Right: 8 meshes within a few seconds. v0.13.6 stays at 0.
   - `window/wopen.sh B projects/hole OUT 82`: right: "1 face missing" in the solid's row and in the status line. v0.13.6: only "1 unmeshed" in the row.
   - `ryucad mass cols` in projects/hole: right: reason `face_unmeshed`, the face named. v0.13.6: "geometry no measure covers". `mesh_too_large` hasn't been provoked through ryucad; unit tests cover it.
   - `ns.sh` lays Xvfb, xkbcomp, xdotool and xwd over /usr from Debian packages unpacked in a folder. On a box with them installed, run the scripts directly.
   - `scripts/round.py`, `scripts/cone.py`, `scripts/run522.sh`, `scripts/run285.sh`, `scripts/b2583.sh`: the known issues. #2504 is NOT fixed here, so its wrong results are expected, as the notes say.
   - `last-release/byhand.sh B OUT`: compare with `results/byhand-0136`. Expected differences: `mass` gives `face_unmeshed` where it gave `unsupported`, and volumes move in their last digits.
4. **Speed figures, both versions on one quiet box**, then correct the notes: `scripts/time.sh <ryucad> <project>` on projects/grid-case (notes: 8.5 s to 5.4 s) and projects/panel-case (4.9 s to 1.2 s), three runs each, alternating. Also the `check` figures (3 s to an instant, 8.7 s to 4.2 s): `scripts/check-speed.sh <v0.13.6's ryucad> <v0.13.7's ryucad>` builds their project and times both. A run on a busy box is in `results/check-speed.txt`.
5. **e2e report**, on the pattern of `last-release/e2e-report.md`, then wait for the go for the final tag.
6. **Final tag, only on that go**, at the same commit, as two commands: `git tag -a v0.13.7 d85789c14a6d77e1628329ae970af0412f740131 -m "ryucad v0.13.7"`, then `git push origin refs/tags/v0.13.7`. It skips the full gate.
7. **After it:** put `notes/notes-without-2504.md` under the generated list (`gh release edit v0.13.7 --notes-file`), read it back; check it is the latest release, 8 assets, SHA256SUMS, PyPI 0.13.7 installs, the final e2e run; link the tag, file the report, close the plan's epic; the README's install lines.

- `notes/notes-without-2504.md` is v0.13.7's. `notes/notes-with-2504.md` is only for the wording of the next patch.
- Don't merge #2544: it is for the next 0.13 patch and gets one more commit first.
