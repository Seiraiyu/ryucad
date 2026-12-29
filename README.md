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

**For agents.** `ryucad docs` prints the workflow, recipes, errors and pitfalls, and `ryucad skills install` installs them as agent skills (the installers do it for you). For a build of more than a few features, use the Python client (`pip install ryucad`, then `ryucad docs python`).

## What it does

- **Parts:** sketches with a constraint solver, then extrudes, revolves, sweeps, lofts, holes, patterns, fillets, chamfers, shells, offsets, sheet metal, surfaces, and direct edits. Parameters and equations carry units.
- **Assemblies:** mates with each body's freedom reported, exploded views, sections and interference. 1,000 mates in 36 ms; 10,000 parts answer in under 7 s from a warm cache (Intel Core Ultra 5 250K Plus).
- **Measure and mass:** every value is exact or carries a certified bound.
- **Exchange:** STEP in (AP203, AP214, AP242) and out (AP214, AP242), plus STL, 3MF and USD with the exact B-rep. Drawings export as PDF, SVG and DXF.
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
curl -fsSL https://github.com/Seiraiyu/ryucad/releases/download/ryueda-v0.4.1/install-ryueda.sh | sh
curl -fsSL https://github.com/Seiraiyu/ryucad/releases/download/ryuplm-v0.2.1/install-ryuplm.sh | sh
```

```powershell
# Windows (PowerShell)
irm https://github.com/Seiraiyu/ryucad/releases/download/ryueda-v0.4.1/install-ryueda.ps1 | iex
irm https://github.com/Seiraiyu/ryucad/releases/download/ryuplm-v0.2.1/install-ryuplm.ps1 | iex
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

## Where it stands

### Releases

| Release | Date | What it brought |
|---|---|---|
| [v0.1.0](https://github.com/Seiraiyu/ryucad/releases/tag/v0.1.0) | 2026-10-16 | The kernel's foundations: portable math, exact predicates, flat-array topology with stable names, NURBS and certified tessellation. Projects of feature files, the agent CLI and the daemon |
| [v0.2.0](https://github.com/Seiraiyu/ryucad/releases/tag/v0.2.0) – [v0.2.2](https://github.com/Seiraiyu/ryucad/releases/tag/v0.2.2) | 2026-10-18 – 19 | The live session (participants, activity and undo, renders, `doctor`) and the desktop app; extrude and revolve |
| [v0.3.0](https://github.com/Seiraiyu/ryucad/releases/tag/v0.3.0), [v0.3.1](https://github.com/Seiraiyu/ryucad/releases/tag/v0.3.1) | 2026-10-20 – 21 | Certified intersections and booleans; pipes, fillets and chamfers; parameters, the sketch solver, references by stable name, incremental recompute |
| [v0.4.0](https://github.com/Seiraiyu/ryucad/releases/tag/v0.4.0) | 2026-10-22 | Blend corners. Git-native work: any revision rebuilt, `git diff` as values, the merge driver, the app's compare view and conflict panel |
| [v0.5.0](https://github.com/Seiraiyu/ryucad/releases/tag/v0.5.0), [v0.5.1](https://github.com/Seiraiyu/ryucad/releases/tag/v0.5.1) | 2026-10-26 | Solids, holes and patterns as features; STEP bodies both ways and healing; assemblies, mates and the disk cache; local PDM releases and the commit guard |
| [v0.6.0](https://github.com/Seiraiyu/ryucad/releases/tag/v0.6.0) | 2026-10-27 | Intersections of every surface, sweeps along paths and lofts, interference, and STEP import and re-import of parts and assemblies |
| [v0.7.0](https://github.com/Seiraiyu/ryucad/releases/tag/v0.7.0) | 2026-10-30 | Booleans and blends on every surface; STEP export, STL, 3MF and USD; the daemon at scale and agents on worktrees; measure, mass and appearance; BOMs and where-used |
| [v0.7.1](https://github.com/Seiraiyu/ryucad/releases/tag/v0.7.1) – [v0.7.3](https://github.com/Seiraiyu/ryucad/releases/tag/v0.7.3) | 2026-10-31 – 11-03 | Fixes from v0.7.0's end-to-end tests and the first `step-hunt` campaign |
| [v0.8.0](https://github.com/Seiraiyu/ryucad/releases/tag/v0.8.0) | 2026-11-04 | The new app (tiles, palette, keymaps, accessibility); sections, explodes, equations and datums; offsets, shells, sheet bodies and unfold; approval rules; the edit at scale |
| [v0.8.1](https://github.com/Seiraiyu/ryucad/releases/tag/v0.8.1) – [v0.8.3](https://github.com/Seiraiyu/ryucad/releases/tag/v0.8.3) | 2026-11-05 – 08 | Fixes from v0.8.0's end-to-end tests: healing of board STEP models, export, USD and the daemon at scale; v0.8.3 backported kernel and healing fixes for real-world STEP files |
| [v0.9.0](https://github.com/Seiraiyu/ryucad/releases/tag/v0.9.0) | 2026-11-12 | Drawings (views, sections, DXF), annotations and redlines, sheet metal, surfaces, draft and face tweaks, direct editing, and STEP files imported as references |
| [v0.9.1](https://github.com/Seiraiyu/ryucad/releases/tag/v0.9.1) | 2026-11-14 | Fixes to STEP import of boards and reference meshes, faster mass properties and in-plane booleans, mates on a hole's bore, and release tags of projects in subfolders |
| [v0.9.2](https://github.com/Seiraiyu/ryucad/releases/tag/v0.9.2) | 2026-11-23 | The Python client and `ryucad session --stdio`; threads, fasteners and hole tables; inserts and deleted bodies; joint limits and motion; blend edits; materials |
| [v0.10.0](https://github.com/Seiraiyu/ryucad/releases/tag/v0.10.0) | 2026-12-01 | Meshes shared across placements, following the agent's work in the window, typed error details, partial blend deletes, and NIST CTC 02's blends deleted in one operation |
| [v0.11.0](https://github.com/Seiraiyu/ryucad/releases/tag/v0.11.0) | 2026-12-06 | Rotation like SolidWorks and SpaceMouse, Find in tree, Measure at parity with saved measurements and uncertainty marks, and ryueda's PCBA imported as an assembly |
| [v0.11.1](https://github.com/Seiraiyu/ryucad/releases/tag/v0.11.1) | 2026-12-07 | Fixes: a PCBA part whose model is empty imports, and View > Panels runs to the window's bottom |
| [v0.12.0](https://github.com/Seiraiyu/ryucad/releases/tag/v0.12.0) | 2026-12-13 | `check` finds thin walls and faces left too close, booleans with no effect pass with a warning, STEP exports say which features they skipped, and blend deletes that can't be done are refused faster |
| [v0.12.1](https://github.com/Seiraiyu/ryucad/releases/tag/v0.12.1) | 2026-12-16 | Fixes: solved poses no longer leave float noise in Git, editing a base flange's sketch no longer panics, countersinks and counterbores keep a flange readable as sheet metal, and reliefs where four edge flanges meet |
| [v0.12.2](https://github.com/Seiraiyu/ryucad/releases/tag/v0.12.2) | 2026-12-16 | A fix: the app draws every occurrence of nested inserts |
| [v0.12.3](https://github.com/Seiraiyu/ryucad/releases/tag/v0.12.3) | 2026-12-17 | A fix: coloured bodies of more than about two million triangles no longer crash the app |
| [v0.12.4](https://github.com/Seiraiyu/ryucad/releases/tag/v0.12.4) | 2026-12-22 | Fillet fixes: blends that stop at a free end, fillets past half an arc's radius, rails across kinks and smooth runs, and capped trims |
| [v0.13.0](https://github.com/Seiraiyu/ryucad/releases/tag/v0.13.0) | 2026-12-24 | Sheet-metal forms (beads, louvres, bridges, dimples), fields and lattice infill, component parts with the JLCMC catalogue and fastener stacks, standards tables, coordinate systems, mate frames, motion playback, and agent skills in the binary |
| [v0.13.1](https://github.com/Seiraiyu/ryucad/releases/tag/v0.13.1) | 2026-12-25 | Fillet fixes: fillets past half their edge's curvature, an opening's corners on a curved wall, and deleting or resizing more blends |
| [v0.13.2](https://github.com/Seiraiyu/ryucad/releases/tag/v0.13.2) | 2026-12-27 | A patch: beads build much faster, flat beads' outlines and banded fillet pipes fixed, `sketch show`, a new sketch's frame in its answer, and cheaper writing checks on macOS |
| [v0.13.3](https://github.com/Seiraiyu/ryucad/releases/tag/v0.13.3) | 2026-12-28 | A patch: `ryucad mesh --step` meshes a STEP file with its colours and no project, which ryueda's 3D board view uses to draw part models |
| [v0.13.4](https://github.com/Seiraiyu/ryucad/releases/tag/v0.13.4) | 2026-12-29 | A patch: `ryucad flat` and the unfold feature work on a flange with a return beside a flange on the next edge, which used to fail as `uncertain` |
| [v0.13.5](https://github.com/Seiraiyu/ryucad/releases/tag/v0.13.5) | 2026-12-29 | A patch: flat patterns, DXF files and exports refuse, naming the feature, where a failed one was silently left out, a blocked bend says how to clear it, more flanges and partial unfolds build, a drawing's section can be placed by `at`, and views along crossing holes draw much faster |
| [ryueda-v0.1.0](https://github.com/Seiraiyu/ryucad/releases/tag/ryueda-v0.1.0) | 2026-11-30 | ryueda's first release, with its own installers: libraries with KiCad import, the netlist and ERC, schematics laid out and drawn, the window, a first board routed and exported |
| [ryueda-v0.2.0](https://github.com/Seiraiyu/ryucad/releases/tag/ryueda-v0.2.0) | 2026-12-02 | The board: any layer count, placement by constraint, rules as data, pours, continuous DRC, footprints by command, push-and-shove routing, pairs and impedance |
| [ryueda-v0.3.0](https://github.com/Seiraiyu/ryucad/releases/tag/ryueda-v0.3.0) | 2026-12-08 | Boards with ryucad (the PCBA, envelopes, edge cuts), IPC-2581, boards in Git and PDM with merges and release packages, KiCad projects and Altium libraries imported |
| [ryueda-v0.3.1](https://github.com/Seiraiyu/ryucad/releases/tag/ryueda-v0.3.1) | 2026-12-09 | Fixes: DRC on a net with dangling copper and many pad islands answers in a fraction of a second instead of minutes, and Altium footprints' polygon cutouts import as pour keepouts, not copper |
| [ryueda-v0.3.2](https://github.com/Seiraiyu/ryucad/releases/tag/ryueda-v0.3.2) | 2026-12-27 | A patch: parts tagged `dnp` left out of BOMs and assembly files, vias kept out of surface pads, routes and vias refused when they add a DRC error, plated holes of no part, unused inner via and pad copper, organisation styles pinned from another repository, nets by name in board commands, and fixes to KiCad import |
| [ryueda-v0.4.0](https://github.com/Seiraiyu/ryucad/releases/tag/ryueda-v0.4.0) | 2026-12-29 | Written for agents end to end (skills in the binary, dry runs, batches, a session over stdin), scoped board rules, simulation and design review, Altium projects and Cadence designs imported, buses and harnesses, fabrication and assembly documents, and the window's Rules, Stackup, Library and Documents tiles and 3D board |
| [ryueda-v0.4.1](https://github.com/Seiraiyu/ryucad/releases/tag/ryueda-v0.4.1) | 2026-12-29 | A patch: releases made by earlier versions pass their checks again, a release checks the same from every folder, and a project's own `role` or `amount` property keeps working |
| [ryuplm-v0.1.0](https://github.com/Seiraiyu/ryucad/releases/tag/ryuplm-v0.1.0) | 2026-12-01 | ryuplm's first release, with its own installers: catalogues of items in Git, numbering schemes, AMLs, releases, BOMs across ryucad and ryueda, where-used, imports by mapping |
| [ryuplm-v0.2.0](https://github.com/Seiraiyu/ryucad/releases/tag/ryuplm-v0.2.0) | 2026-12-05 | The window, `ryuplm-app`; ECOs with dispositions, effectivity and approvals; compliance and cost rolled up through BOMs; change requests as GitHub issues |
| [ryuplm-v0.2.1](https://github.com/Seiraiyu/ryucad/releases/tag/ryuplm-v0.2.1) | 2026-12-27 | A patch: BOMs through ryueda boards and PCBA-imported ryucad assemblies, import mappings with constants and incomplete AML groups, `git install` from linked worktrees, the review client's retry, streamed document bytes, writes and text filters at 100,000 items, and ledger imports without quadratic time |

Every release is tested end to end on a Mac, Linux and Windows before it is tagged. The roadmaps live in the Coxswain planning project `ryucad-ryukei`, not in this repo.

## Building from source

```sh
cargo build --workspace
cargo test --workspace
cargo run -p ryucad -- --help
cargo build && cargo run -p ryucad-app -- <project folder>   # the app needs ryucad built beside it
```

`rust-toolchain.toml` pins the toolchain. `CLAUDE.md` lists every test suite, benchmark and release step. The devcontainer (`devcontainer up --workspace-folder .`) adds OCCT, SMLib and the other reference tools.

## License

Everything in this repository is licensed under the [Apache License, Version 2.0](LICENSE): ryucad, ryukei, ryupdm, ryueda, ryudfm and ryuplm. Third-party fonts and test files keep their own licences, listed in [NOTICE](NOTICE). The hosted review service at [review.seiraiyu.com](https://review.seiraiyu.com) is a separate, paid product.
