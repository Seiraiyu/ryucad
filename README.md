# ryucad <sub>(竜 <i>ryū</i> — dragon)</sub>

[![Latest release](https://img.shields.io/github/v/release/Seiraiyu/ryucad?sort=semver&label=release)](https://github.com/Seiraiyu/ryucad/releases/latest)
[![CI](https://github.com/Seiraiyu/ryucad/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/Seiraiyu/ryucad/actions/workflows/ci.yml)
[![Rust 1.99](https://img.shields.io/badge/rust-1.99-orange?logo=rust)](rust-toolchain.toml)
[![Platforms](https://img.shields.io/badge/platforms-Linux%20%7C%20macOS%20%7C%20Windows-blue)](#install)
[![License: Apache-2.0](https://img.shields.io/badge/license-Apache--2.0-blue)](LICENSE)
[![Downloads](https://img.shields.io/github/downloads/Seiraiyu/ryucad/total)](https://github.com/Seiraiyu/ryucad/releases)

**CAD for AI agents to drive.** Agents model through a CLI and a JSON-RPC session, and people watch, point and judge in a live viewer. Underneath is **ryukei**, a B-rep kernel written from scratch in Rust for large assemblies and identical results on every platform.

<p align="center">
  <img src="assets/hero.gif" alt="An agent works on a two-stage gearbox through the ryucad CLI: it reads the mates, gives the gears bronze, weighs the assembly, cuts and explodes it, rounds the housing's corners, compares the change with Git's HEAD, and exports STEP, 3MF and USDZ. Every model frame is a ryucad render">
</p>

An agent works on a gearbox in the GIF above. Every step is a CLI command, and every model frame is `ryucad render`.

## Why ryucad

- **Agents model, people watch.** Every operation is a command or a JSON-RPC request with structured errors and stable codes.
- **A model is a folder of text files in Git.** Each feature is one JSON file, and ryucad's drivers diff and merge them by value.
- **References survive edits.** Faces and edges have stable names, so a rebuild never moves a reference to the wrong edge.
- **Built for scale and agreement.** ryukei keeps topology in flat arrays, runs in parallel, and gives bit-identical results on every OS and CPU.
- **Built because OCCT wasn't enough.** FreeCAD's kernel couldn't handle large assemblies, so ryukei is tested head to head against OCCT and NVIDIA's SMLib.

## Install

Each release has prebuilt binaries for Linux (x86_64, aarch64), macOS (Apple silicon) and Windows (x64): the `ryucad` command and the desktop app, `ryucad-app`. The installers verify checksums and install into `~/.ryucad/bin`. They also add that folder to your PATH, register the Git drivers, and let the desktop open project folders in the app. To update, run the installer again.

```sh
# Linux, macOS and WSL
curl -fsSL https://github.com/Seiraiyu/ryucad/releases/latest/download/install.sh | sh
```

```powershell
# Windows (PowerShell)
irm https://github.com/Seiraiyu/ryucad/releases/latest/download/install.ps1 | iex
```

`RYUCAD_VERSION=v0.10.0` picks a version and `RYUCAD_HOME` a folder other than `~/.ryucad`. `RYUCAD_NO_MODIFY_PATH=1` leaves your shell profile, Git's config and the desktop alone, and `RYUCAD_NO_APP=1` installs only the command. The Python client is `pip install ryucad`, which needs `ryucad` installed.

<details>
<summary>Uninstall</summary>

Run `ryucad daemon stop --all` and delete `~/.ryucad` (`%USERPROFILE%\.ryucad` on Windows). Remove the PATH line the installer added (marked `# added by the ryucad installer`), or the entry in your Windows user PATH. `git config --global --remove-section diff.ryucad` and `merge.ryucad` remove the Git drivers. Then remove what lets the desktop open projects:

- **Linux:** `~/.local/share/applications/ryucad.desktop` and `~/.local/share/mime/packages/ryucad.xml`, then run `update-mime-database ~/.local/share/mime`.
- **macOS:** `~/Applications/ryucad.app`.
- **Windows:** the keys `HKCU\Software\Classes\Directory\shell\ryucad` and `HKCU\Software\Classes\Directory\Background\shell\ryucad`.

</details>

## A first session

```sh
mkdir bracket && cd bracket && git init
ryucad init --unit mm                     # in a Git repo: also the diff and merge drivers and the hooks
ryucad part create plate
ryucad param set plate "w=80 mm" "h=50 mm" "t=6 mm"
ryucad feature add plate box --id base --param x=w --param y=h --param z=t
ryucad inspect plate                      # its faces, edges and vertices by stable name
ryucad feature add plate fillet --id round --radius "4 mm" --edge plate/base/<edge name from inspect>
ryucad render plate --out plate.png
ryucad open                               # watch it in the app
ryucad check && git add -A && git commit -m plate
```

Every command prints one JSON document, `{"ok", "result" | "error", "warnings"}`, and its errors have stable codes. `--help` on any command lists its flags, and `ryucad daemon --help` explains the JSON-RPC session.

## What it does

- **Parts:** sketches with a constraint solver, then extrudes, revolves, sweeps, lofts, holes, patterns, fillets, chamfers, shells, offsets, sheet metal, surfaces, and direct edits. Parameters and equations carry units.
- **Assemblies:** mates solved with each body's freedom reported, along with exploded views, section planes and interference. 1,000 mates solve in 36 ms when their poses hold, and the 10,000-part benchmark (100,000 occurrences) answers through a daemon over a warm cache in 6.5 to 6.8 s (Intel Core Ultra 5 250K Plus).
- **Measure and mass:** every value is exact or carries a certified bound.
- **Exchange:** STEP AP203, AP214 and AP242 both ways, plus STL, 3MF and USD with the exact B-rep. Drawings export as PDF, SVG and DXF.
- **Git:** any revision is rebuilt, `ryucad diff --model` compares face by face, and merges go by value. `ryucad worktree add` gives each agent its own branch and daemon.
- **PDM:** part numbers, revisions, releases, BOMs and where-used, kept in the same repository. Hosted review is at [review.seiraiyu.com](https://review.seiraiyu.com), the paid service.

### The app

<p align="center">
  <img src="assets/app.gif" alt="The ryucad-app window on macOS following the same agent: the gearbox in its tiles, cut by the agent's section plane, exploded, and the housing's change compared with HEAD, with toasts and an activity feed that name the agent and offer Undo">
</p>

`ryucad-app` is a viewer that follows the agent. Above, it follows the same session on a Mac, and nobody touches it. People select, measure, comment and undo there. Everything the app does is also a command, and the app writes nothing of its own.

## More in this repo

Each of these shares ryucad's files, sessions and CLI conventions, and has its own release line and installers.

- **ryueda** is electronics CAD for agents. It covers libraries with KiCad and Altium import, schematics, and boards of any layer count, placed, routed and checked by command. It exports Gerber, IPC-2581, and a PCBA that ryucad imports as an assembly.
- **ryuplm** is product lifecycle management beside PDM. It covers catalogues of items in Git, part numbers, AMLs, BOMs across ryucad and ryueda, ECOs, compliance and cost, and imports from any spreadsheet.
- **ryudfm** is design for manufacturing for boards. It reads ODB++ exactly and inspects it. It hasn't been released yet.

```sh
# Linux, macOS and WSL
curl -fsSL https://github.com/Seiraiyu/ryucad/releases/download/ryueda-v0.3.0/install-ryueda.sh | sh
curl -fsSL https://github.com/Seiraiyu/ryucad/releases/download/ryuplm-v0.2.0/install-ryuplm.sh | sh
```

```powershell
# Windows (PowerShell)
irm https://github.com/Seiraiyu/ryucad/releases/download/ryueda-v0.3.0/install-ryueda.ps1 | iex
irm https://github.com/Seiraiyu/ryucad/releases/download/ryuplm-v0.2.0/install-ryuplm.ps1 | iex
```

`RYUEDA_*` and `RYUPLM_*` variables (`VERSION`, `HOME`, `NO_MODIFY_PATH`, `NO_APP`) work as ryucad's do, and each product installs into its own `~/.ryueda` or `~/.ryuplm`.

## How it is built

| Layer | Crates | What it is |
|---|---|---|
| Kernel | `ryukei`, `ryu-math` | The B-rep kernel: analytic and NURBS geometry, certified intersections, booleans, blends, sweeps, lofts, offsets, healing, sheet metal, measurement, tessellation |
| Exchange | `ryustep`, `ryu-part21`, `ryuformats` | STEP both ways, plus STL, 3MF and USD |
| Solvers | `ryusketch`, `ryumate` | The sketch solver and the mate solver, which report freedom and redundancy |
| Application | `ryucad`, `ryucad-doc`, `ryu-doc`, `ryu-session` | Projects, the agent CLI, the session daemon, recompute and caching, Git integration |
| App | `ryucad-app` | The live viewer |
| PDM and PLM | `ryupdm`, `ryuplm` | Releases, BOMs and where-used; items, numbers and ECOs |
| Electronics | `ryueda`, `ryusch`, `ryudfm`, `ryu-board`, `ryu-copper` | Electronics CAD, schematics and board DFM |
| Testing | `ryukei-testkit`, `ryukei-bench`, `step-hunt`, `fuzz/` | Seeded property tests, golden hashes on every platform, fuzzing, corpora of real files, and comparisons with OCCT and SMLib |

The default build has no C++ dependency. OCCT and SMLib are used only behind `ryukei-bench`'s features.
