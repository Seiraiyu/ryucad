# release 13p6: v0.13.6 e2e report (CI)

**Result: every CI e2e job for v0.13.6 passed on all four platforms, as did v0.13.6-pre.1's.** This is a fast patch, so the e2e is CI's (`e2e.yml`, design 1606), not an agent session's.

- **The tags:** `v0.13.6-pre.1` and `v0.13.6` are both at `fdb1c0a4977a34e928c33f8f1c06a75cb7f5b289`, the squash of PR #2406 on `release/0.13`, whose tree equals the tested head db0e06b3c's. v0.13.6 was published 2026-12-30 19:54 UTC with 8 assets (the 5 archives match `SHA256SUMS`), and is the latest release.
- **CI e2e:** each runner installed the tag with the release's own installer, then ran the smoke script and `scripts/e2e/ryucad`.

| Platform | v0.13.6, run 52828365397 | v0.13.6-pre.1, run 52796232536 |
|---|---|---|
| ubuntu-latest (x64) | passed | passed |
| ubuntu-24.04-arm | passed | passed |
| macos-latest (ARM) | passed | passed |
| windows-latest (x64) | passed | passed |
| summary | passed | passed |

- **The gate:** release run 52749611898 (pre.1) ran `full.yml` at that commit: all 42 jobs green on the first attempt. Windows' debug tests now run in three parts.
- **The fixes, by hand:** **the CI e2e doesn't run them.** On a Linux x64 box, pre.1's Linux x64 binary passes the checks for #2344, #2327 and #2286, which v0.13.5 fails. The 84 cone-tip cuts and the known issues' own cuts (#2351, #2352, #2353, #2355) behave as the notes say. The published v0.13.6 Linux x64 archive (its SHA-256 checked) gives the same results in all 11 comparisons. Not done: these checks on macOS, Windows or Linux ARM.
- **Cones, against v0.13.5 (#2395):** 9,638 recorded, 2,304 turned and 2,400 held-out cone poses, three booleans each: no right result lost, no new mesh fault, 46 results newly built. 144 results v0.13.5 built are refused now, all wrong there.
- **Voron assemblies** (52691580866): 381, 328 and 1,293 parts build, as pinned, and go through STEP and back.
- **Release-only list on Linux x64** (52691739426): 117 of 118 commands pass. The one failed test is `smolhaj_body_5_weighs_in_bit_for_bit` (#2168), with v0.13.4's values.
- **Strict `scale_bar`** (52698056434, 3 runs each): interference from nothing 122 to 134 s, **over the 120 s bar**; v0.13.5 took 150 to 157 s. The owner chose to ship with it (#2414, v0.14.0). After one move 0.5 s (32 to 35 s), peak memory 4,647 to 4,669 MiB (about 7,340; bar 4,710).
- **The release run:** 52818587231 (v0.13.6) is green on the first attempt. It skipped the full tests by design, because pre.1's stand for the same commit. Auto mode blocked the first push of the final tag; the owner then approved it in the member's session.
- **Installers:** the release run's install jobs passed on all four platforms.
- **PyPI:** 0.13.6 is up, wheel and sdist, and `pip install ryucad==0.13.6` works in a fresh environment on Linux.
- **Known issues, in the release notes:** #2293, #2337, #2396, #2355, #2354, #2343, #2351, #2353, #2352, #2414, #1950, #2420, #2254 and #2195. The serious ones are silent: #2351, #2353 and #2355 can give a wrong body with no error, as in v0.13.5.
- **Milestone v0.13.6 (#37):** no open issues; all 11 are closed.
- **Not run here:** the agent e2e scripts.
