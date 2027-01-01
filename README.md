# ryucad <sub>(竜 <i>ryū</i> — dragon)</sub>

[![Latest release](https://img.shields.io/github/v/release/Seiraiyu/ryucad?sort=semver&label=release)](https://github.com/Seiraiyu/ryucad/releases/latest)
[![CI](https://github.com/Seiraiyu/ryucad/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/Seiraiyu/ryucad/actions/workflows/ci.yml)
[![Rust 1.99](https://img.shields.io/badge/rust-1.99-orange?logo=rust)](rust-toolchain.toml)
[![Platforms](https://img.shields.io/badge/platforms-Linux%20%7C%20macOS%20%7C%20Windows-blue)](#install)
[![License: Apache-2.0](https://img.shields.io/badge/license-Apache--2.0-blue)](LICENSE)
[![Downloads](https://img.shields.io/github/downloads/Seiraiyu/ryucad/total)](https://github.com/Seiraiyu/ryucad/releases)

**CAD for AI agents to drive.** Agents model through a CLI and a JSON-RPC session, and people review, point and judge in a live viewer. Underneath is **ryukei**, a B-rep kernel written from scratch in Rust for large assemblies and identical results on every platform. **[ryueda](#ryueda-electronics)** does the same for circuit boards.

<p align="center">
  <img src="assets/ryucad-motion.gif" alt="A five-cylinder radial engine, cut open, turning: the crank drives five rods and pistons; every frame is a ryucad render">
</p>

The animations on this page are renders by the released ryucad and ryueda, apart from the app's window, and the caption in each frame is the command behind it. Frames are rendered one by one, and ryucad's are put on a dark background afterwards; playback isn't real time.

## Why ryucad

- **Agents model, people review.** Every operation is a command or a JSON-RPC request with structured errors and stable codes.
- **A model is a folder of text files in Git.** Each feature is one JSON file, and ryucad's drivers diff and merge them by value.
- **References survive edits.** Faces and edges have stable names, so a rebuild never moves a reference to the wrong edge.
- **Built for scale and agreement.** ryukei keeps topology in flat arrays, runs in parallel, and gives bit-identical results on every OS and CPU.
- **Built because OCCT wasn't enough.** FreeCAD's kernel couldn't handle large assemblies, so ryukei is tested head to head against OCCT and NVIDIA's SMLib.

## Prompt for your agent

Paste this into Claude Code, Codex or any agent that can run commands, in an empty folder:

```text
Install ryucad, CAD you drive from the command line, and make something with it.

1. Show me the install command from https://github.com/Seiraiyu/ryucad#install
   for this computer, and run it once I agree. If `ryucad` isn't found
   afterwards, use ~/.ryucad/bin/ryucad.
2. Read `ryucad docs start`, then `ryucad docs parts`. They are written for you.
3. Make an L-shaped bracket: 80 x 50 x 6 mm base, 40 mm upright, four 5 mm
   holes, and rounded outside corners. Keep the sizes as parameters.
4. Run `ryucad check`, render it to a PNG, and look at the picture before you
   show it to me. If it looks wrong, fix it.
5. Tell me the bracket's mass in aluminium, then run `ryucad open` so I can
   watch while I ask for changes.
```

For a circuit board instead, see [ryueda's prompt](#ryueda-electronics).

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

`RYUCAD_VERSION=v0.13.7` picks a version and `RYUCAD_HOME` a folder other than `~/.ryucad`. `RYUCAD_NO_MODIFY_PATH=1` leaves your shell profile, Git's config and the desktop alone, and `RYUCAD_NO_APP=1` installs only the command. The Python client is `pip install ryucad`, which needs `ryucad` installed.

<details>
<summary>Uninstall</summary>

Run `ryucad daemon stop --all` and delete `~/.ryucad` (`%USERPROFILE%\.ryucad` on Windows). Remove the PATH line the installer added (marked `# added by the ryucad installer`), or the entry in your Windows user PATH. `git config --global --remove-section diff.ryucad` and `merge.ryucad` remove the Git drivers. Then remove what lets the desktop open projects:

- **Linux:** `~/.local/share/applications/ryucad.desktop` and `~/.local/share/mime/packages/ryucad.xml`, then run `update-mime-database ~/.local/share/mime`.
- **macOS:** `~/Applications/ryucad.app`.
- **Windows:** the keys `HKCU\Software\Classes\Directory\shell\ryucad` and `HKCU\Software\Classes\Directory\Background\shell\ryucad`.

</details>

## ryucad: parts and assemblies

<p align="center">
  <img src="assets/ryucad-section.gif" alt="A cutting plane sweeping through the running engine and out again; every frame is a ryucad render">
</p>

### A first session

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

### What it does

- **Parts:** sketches with a constraint solver, then extrudes, revolves, sweeps, lofts, holes, patterns, fillets, chamfers, shells, offsets, sheet metal, surfaces, and direct edits. Parameters and equations carry units.
- **Assemblies:** mates with each body's freedom reported, exploded views, sections and interference. 1,000 mates in 36 ms; 10,000 parts answer in under 7 s from a warm cache (Intel Core Ultra 5 250K Plus).
- **Measure and mass:** every value is exact or carries a certified bound.
- **Exchange:** STEP in (AP203, AP214, AP242) and out (AP214, AP242), plus STL, 3MF and USD with the exact B-rep. Drawings export as PDF, SVG and DXF.
- **Git:** any revision is rebuilt, `ryucad diff --model` compares face by face, and merges go by value. `ryucad worktree add` gives each agent its own branch and daemon.
- **PDM:** part numbers, revisions, releases, BOMs and where-used, kept in the same repository. Hosted review is at [review.seiraiyu.com](https://review.seiraiyu.com), the paid service.

<p align="center">
  <img src="assets/ryucad-explode.gif" alt="The engine coming apart and going back together; every frame is a ryucad render">
</p>

### The app

<p align="center">
  <img src="assets/app.gif" alt="The ryucad-app window on macOS following an agent: a gearbox in its tiles, cut by the agent's section plane, exploded, and the housing's change compared with HEAD, with toasts and an activity feed that name the agent and offer Undo">
</p>

`ryucad-app` is a viewer that follows the agent. Above, it follows an agent working on a gearbox, on a Mac, and nobody touches it. People select, measure, comment and undo there. Everything the app does is also a command, and the app writes nothing of its own.

## ryueda: electronics

**Circuit boards, driven the same way.** An agent captures the schematic, places and routes the board, runs the checks and writes the files a board house needs, all by command. The project is text in Git, and people review it in `ryueda-app`.

<p align="center">
  <img src="assets/ryueda-board.gif" alt="A buck converter's schematic becomes a board: 20 parts are placed one by one, tracks and vias replace the thin lines of unrouted nets, and copper pours fill it. Every frame is a ryueda render">
</p>

```sh
# Linux, macOS and WSL
curl -fsSL https://github.com/Seiraiyu/ryucad/releases/download/ryueda-v0.4.4/install-ryueda.sh | sh
```

```powershell
# Windows (PowerShell)
irm https://github.com/Seiraiyu/ryucad/releases/download/ryueda-v0.4.4/install-ryueda.ps1 | iex
```

It installs into `~/.ryueda/bin`, with its own `RYUEDA_*` variables that work as ryucad's do. Then paste this to your agent, in an empty folder:

```text
Design a small circuit board with ryueda, electronics CAD you drive from the
command line. Read `ryueda docs start` first: it is written for you. If
`ryueda` isn't found, use ~/.ryueda/bin/ryueda.

Make a board that turns 5 V into a 2.5 V reference with two resistors and a
capacitor, with a 3-pin header. Get the symbols and footprints from KiCad's
libraries: `ryueda parts sync kicad` downloads them, and `ryueda parts sources`
says where to. Run `ryueda check` and `ryueda board drc` until
neither has an error, render the schematic and the board, and look at both
pictures before you show them to me.
```

### A first board, by hand

Two resistors that halve a voltage, from nothing to a routed board:

```sh
mkdir divider && cd divider && git init
ryueda init
# a resistor: its symbol, its footprint, and the part that joins them
ryueda symbol create R --id r --ops '[
  {"op":"add","pin":"1","type":"passive","at":["0","3.81"],"side":"up","length":"1.27"},
  {"op":"add","pin":"2","type":"passive","at":["0","-3.81"],"side":"down","length":"1.27"},
  {"op":"add","graphic":"rect","start":["-1","2.54"],"end":["1","-2.54"]}]'
ryueda footprint create R_0603 --id r_0603 --mount smd --ops '[
  {"op":"add","pad":null,"number":"1","kind":"smd","shape":"rect","at":["-0.8","0"],"size":["0.8","0.95"],"layers":["copper.top","mask.top","paste.top"]},
  {"op":"add","pad":null,"number":"2","kind":"smd","shape":"rect","at":["0.8","0"],"size":["0.8","0.95"],"layers":["copper.top","mask.top","paste.top"]},
  {"op":"add","graphic":null,"type":"rect","layer":"courtyard.top","start":["-1.5","0.75"],"end":["1.5","-0.75"],"width":"0.05"},
  {"op":"add","field":"reference","layer":"silk.top","at":["0","1.4"],"size":["1","1"],"thickness":"0.15"}]'
ryueda libcomp create R --id r --symbol r --footprint r_0603 --prefix R
# the circuit
ryueda rail add VIN --voltage "5 V"
ryueda rail add GND
ryueda block create Divider --id top
ryueda component add top --of r --id r1 --value 10k
ryueda component add top --of r --id r2 --value 10k
ryueda connect top/r1/1 rail:VIN
ryueda connect top/r1/2 OUT --new
ryueda connect top/r2/1 OUT
ryueda connect top/r2/2 rail:GND
ryueda design create Divider --root top --id divider
ryueda check                              # the files, and the electrical rules
ryueda render --out sheet.png --fit
# the board
ryueda board create Main --design divider --rect 12,6 --id main
ryueda board place main R1 --at 3.5,3
ryueda board place main R2 --at 8.5,3
ryueda board route main --from R1/2 --to R2/1 --layer top
ryueda board drc main --brief             # the design rules
ryueda board render main --out board.png
ryueda open                               # watch it in the app
```

An agent rarely draws a resistor: `ryueda import kicad` and `ryueda import altium` bring in the libraries you have, and `ryueda parts sync kicad` fetches KiCad's.

### What ryueda does

- **Libraries:** symbols, footprints and 3D models from KiCad and Altium, parts found by value and package, and JLCPCB's and DigiKey's catalogues.
- **Schematics:** blocks, buses and harnesses. You write the connections, and ryueda draws and tidies the sheets.
- **Boards:** any number of layers, placement by constraint, push-and-shove routing, differential pairs and impedance, pours, and rules as data. A write that would add a design rule error is refused.
- **Checking:** electrical rules, design rules, simulation of circuits and signals, and a design review.
- **Manufacturing:** Gerber, Excellon, IPC-2581, assembly drawings, and BOMs with offers.
- **From other tools:** KiCad and Altium projects, and Cadence designs through IPC-2581 and EDIF.
- **With ryucad:** `ryueda board mcad` writes the board with its parts, and `ryucad import` makes it an assembly. The enclosure's outline, holes and keepouts come back the other way.

<p align="center">
  <img src="assets/ryueda-enclosure.gif" alt="A circuit board in its enclosure, designed around it. Four screws lift out, then the white lid, the buttons and light pipes, and the green board rise off the teal base, showing its brass inserts; then it all closes again.">
</p>

Here a script reads each part's place from the file `ryueda board mcad` writes, and sets the enclosure's parameters in ryucad from it. The board follows CIRCUITSTATE's Mitayi-Pico-D1 (MIT). The parts' 3D models are from KiCad's library (CC-BY-SA 4.0 with its exception), except the micro-USB connector, which is ours, as the enclosure is.

<p align="center">
  <img src="assets/ryueda-enclosure-move.gif" alt="The board above its base, with the lid lifted off. The red LED moves across the board, then its opening in the lid and its light pipe slide over to it.">
</p>

Move the red LED on the board, and its opening and light pipe follow. ryueda and ryucad don't link by themselves: a script carries the LED's position from ryueda's board file to the enclosure's parameters.

## Also in this repo

- **ryuplm** is product lifecycle management beside PDM. It covers catalogues of items in Git, part numbers, approved makers, BOMs across ryucad and ryueda, engineering changes, compliance and cost, and imports from any spreadsheet.
- **ryudfm** is design for manufacturing for boards. It reads ODB++ exactly and inspects it. It hasn't been released yet.

```sh
curl -fsSL https://github.com/Seiraiyu/ryucad/releases/download/ryuplm-v0.2.3/install-ryuplm.sh | sh   # Linux, macOS and WSL
```

```powershell
irm https://github.com/Seiraiyu/ryucad/releases/download/ryuplm-v0.2.3/install-ryuplm.ps1 | iex        # Windows
```

## Releases

What each version brought is on the [releases page](https://github.com/Seiraiyu/ryucad/releases). Every release is tested end to end on a Mac, Linux and Windows before it is tagged. ryucad, ryueda and ryuplm have separate version numbers.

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

## Building from source

```sh
cargo build --workspace
cargo test --workspace
cargo run -p ryucad -- --help
cargo build && cargo run -p ryucad-app -- <project folder>   # the app needs ryucad built beside it
```

`rust-toolchain.toml` pins the toolchain. `CLAUDE.md` lists every test suite, benchmark and release step. The devcontainer (`devcontainer up --workspace-folder .`) adds OCCT, SMLib and the other reference tools.

## Contributing

You don't need to know CAD or Rust: most of ryucad is written by agents that people direct, and a contribution can be made the same way. [CONTRIBUTING.md](CONTRIBUTING.md) has a prompt to paste for each way in.

- **Something broke?** Your agent writes the report, and you send it.
- **Want to fix something?** Issues labelled [`agent-ready`](https://github.com/Seiraiyu/ryucad/issues?q=is%3Aissue+is%3Aopen+label%3Aagent-ready) are small and hold their own prompt.
- **Something bigger?** [Start a discussion](https://github.com/Seiraiyu/ryucad/discussions) first.

## License

Everything in this repository is licensed under the [Apache License, Version 2.0](LICENSE): ryucad, ryukei, ryupdm, ryueda, ryudfm and ryuplm. Third-party fonts and test files keep their own licences, listed in [NOTICE](NOTICE). The hosted review service at [review.seiraiyu.com](https://review.seiraiyu.com) is a separate, paid product.
