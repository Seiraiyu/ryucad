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
