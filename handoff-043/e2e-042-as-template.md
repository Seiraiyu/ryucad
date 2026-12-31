# ryueda v0.4.2 e2e report

Flavour: `desktop`, run in CI (`e2e.yml`). Result: **pass on macOS, Windows, Linux x64 and Linux ARM.** The runs found no bugs. Every check in the tables used the published `ryueda-v0.4.2` (commit `4350071144dc`), installed by its own installer.

## What ran

| Run | What | Result |
|---|---|---|
| [52769556278](https://github.com/Seiraiyu/ryucad/actions/runs/52769556278) | The automatic e2e after the release | `e2e ryueda ryueda-v0.4.2 at 4350071144dc — PASS` |
| [52767583765](https://github.com/Seiraiyu/ryucad/actions/runs/52767583765) | The same, with nine more repro scripts | `e2e ryueda ryueda-v0.4.2 at 4350071144dc — PASS` |

v0.4.2's tagged commit has only 3 of the 12 scripts. The second run came from a scratch branch, since deleted, that added v0.4.1's three (on main) and this patch's six (PR #2455). `ryueda-v0.4.2-pre.1`, at the same commit, passed the same pair of runs first: [52749618992](https://github.com/Seiraiyu/ryucad/actions/runs/52749618992) and [52749582600](https://github.com/Seiraiyu/ryucad/actions/runs/52749582600). Its full gate, [52693156390](https://github.com/Seiraiyu/ryucad/actions/runs/52693156390), passed at the first attempt.

## Per platform

| Check | macos-latest | windows-latest | ubuntu-latest (x64) | ubuntu-24.04-arm |
|---|---|---|---|---|
| Installer | ok | ok | ok | ok |
| Version in a fresh shell | 0.4.2 | 0.4.2 | 0.4.2 | 0.4.2 |
| Installed skills carry the version | ok | ok | ok | ok |
| `scripts/smoke-ryueda.sh` | 182 ok | 182 ok | 182 ok | 182 ok |
| App's offscreen frame | Metal, Apple Paravirtual device | Dx12, Microsoft Basic Render Driver | Vulkan, llvmpipe | Vulkan, llvmpipe |
| Repro scripts, automatic run | 3/3 | 3/3 | 3/3 | 3/3 |
| Repro scripts, second run | 12/12 | 12/12 | 12/12 | 12/12 |

This patch's six scripts, and what the published v0.4.1 does with them on Linux x64:

| Script | Holds | v0.4.1 |
|---|---|---|
| `2334-own-short.sh` | A short you draw on an imported board isn't recorded as the source's | fails |
| `2340-own-things-in-block.sh` | An import updates after you add a part and a net to its block | fails |
| `2209-in-pour-tiles.sh` | An `in_pour` rule reaches copper that crosses the pour's tiles | fails |
| `2323-void-vias.sh` | A daemon names a void's vias as a fresh check does | fails |
| `2345-long-contour.sh` | A 40,000-side pour loads in 5 s or less | fails, 17 s |
| `2264-many-changes.sh` | A daemon sees ten checkouts of 3,000 files, and ten daemons start and stop | passes |

The last covers #2264, #1778 and #2312, which happen only on Windows and only sometimes. Its pass on Windows is supporting evidence, not proof. ryu-session's own watcher tests, which the gate ran on Windows, are the proof.

By hand, on the published Linux x64 binary: the archives match SHA256SUMS, the installer from the public address installs 0.4.2, and v0.4.1's checks (old releases, any folder, own `role`) give the same results. On pre.1's Linux x64 binary only: a board and design released by v0.4.1 under an `in_pour` rule stay valid, and `release check --results` warns `release_result_changed`, as the notes say.

## What was not covered

- **The window by hand.** Only its offscreen frame was drawn, on software or virtual adapters. This patch changes nothing the window draws.
- **Real graphics hardware**, and any OS version other than the CI runners'.
- **Upgrading over an installed older version.** The runners start clean.
- **A BeagleBone-sized board.** The 57 s to about 1 s in the notes is #2346's own measurement; here only the made-up contour ran.

## Issues

None found by these runs. The strict timing bars still miss two limits, as v0.4.1 does (#1112, #2136). Known faults that ship in v0.4.2, all in its release notes: #2381, #2392, #2393, #2394, #1913, #2183, #2210, #2214 and #2164.
