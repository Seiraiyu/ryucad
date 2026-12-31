# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## What this is

ryucad is CAD built for AI agents to drive, not primarily for humans clicking in a GUI. FreeCAD was rejected because it performs poorly on large assemblies, and its kernel, OCCT, is a main reason. This project builds its own kernel, **ryukei**, and the long-term target is Parasolid-level capability.


The project is in its early stages. What each roadmap has done and what comes next is in the Coxswain planning project `ryucad-ryukei` (`cox roadmap show`), never here.
The roadmaps are designs 14 (ryukei), 20 (ryucad), 21 (ryupdm) and 257 (ryuplm), and design 23 lines them up.

Above the kernel sit ryucad, the application (feature files in Git, the agent CLI, a live viewer humans watch but don't model in, assemblies at scale), and ryupdm, product data management (revisions, releases, where-used, BOM, hosted review). ryuplm is PLM beside PDM, on ryupdm's core (items with no CAD, part numbers, BOMs, documents, ECOs, change requests, compliance, and imports from any other system's files, in shapes the user's own mappings describe): its own crate, binary and release line, which ryupdm-service will learn to host; it extends the PDM business rather than replacing it, and the hosted product is branded ryuplm, "PLM and PDM". ryupdm and ryuplm are the likely business, as the hosted service; everything in this repository is Apache-2.0 (see License below). Their roadmaps are designs 20 (ryucad), 21 (ryupdm) and 257 (ryuplm), design 23 lines them up, and design 22 is the business plan.

## Commands

This is a Rust Cargo workspace (edition 2024). `rust-toolchain.toml` pins the toolchain, and both native builds and the devcontainer use it.

```sh
cargo build --workspace
cargo test --workspace
cargo test -p ryukei <test_name>     # single test in one crate
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
cargo run -p ryucad
UPDATE_GOLDEN=1 cargo test -p ryukei --test determinism   # after a deliberate change to results
UPDATE_GOLDEN=1 cargo test -p ryucad --test determinism   # the same for ryucad's rebuild hashes
UPDATE_GOLDEN=1 cargo test -p ryusketch --test determinism   # and for the sketch solver's
UPDATE_GOLDEN=1 cargo test -p ryumate --test determinism   # and for the mate solver's
UPDATE_GOLDEN=1 cargo test -p ryustep --test determinism   # and for STEP's bodies and bytes
UPDATE_GOLDEN=1 cargo test -p ryu-si --test determinism   # and for ryu-si's networks, Touchstone bytes and TDRs
ryucad cache stats                                          # what the disk cache holds (RYUCAD_CACHE_DIR moves it)
cargo bench -p ryukei-bench
cargo bench -p ryusketch
cargo bench -p ryumate
cargo bench -p ryucad
cargo bench -p ryucad --features bench --bench scale
cargo bench -p ryucad-app
cargo bench -p ryueda
cargo bench -p ryu-board
cargo bench -p ryudfm
cargo run -p ryucad-app -- <project folder>                 # the desktop app (cargo build first: it needs ryucad beside it)
RYUCAD_REQUIRE_GPU=1 cargo test -p ryucad-app               # fail, don't skip, the drawing tests without an adapter
UPDATE_SNAPSHOTS=1 cargo test -p ryucad-app --test snapshot # redraw the viewport snapshot (lavapipe's)
cargo test -p ryukei-bench --features occt,smlib --release --test kernels -- --nocapture   # head-to-head with OCCT and SMLib; devcontainer only
cargo test -p ryukei-bench --features occt,smlib --release --test spike -- --nocapture     # OCCT and SMLib booleans, speed and repeatability; devcontainer only
cargo test -p ryukei-bench --features occt,smlib --release --test booleans -- --nocapture  # booleans head to head with OCCT and SMLib, and the 1000-hole race; devcontainer only
cargo test -p ryukei-bench --features occt,smlib --release --test blends -- --nocapture    # blends head to head with OCCT and SMLib, and the 1000-rim race; devcontainer only
cargo test -p ryukei --release --test boolean_props         # the boolean property tests (ignored in debug builds: minutes there)
cargo test -p ryukei --release --test booleans              # booleans at a millimetre and a centimetre (the scaled cases are ignored in debug builds)
cargo test -p ryukei --release --test snug_fits             # snug fits (a line bore and its shell, a pocket and its cap, bolts on a seat) under rounded poses: clear or touching (issue #159)
cargo test -p ryukei --release --test tolerant_boolean_props   # booleans on tolerant twins of seeded bodies against the exact ones (ignored in debug builds)
cargo test -p ryukei --release --test pipe_props            # pipes against seeded random surfaces and lines (ignored in debug builds)
cargo test -p ryukei --release --test general_props         # intersections of splines and swept surfaces against sampling, and tangency along a curve (ignored in debug builds)
cargo test -p ryukei --release --test blends                # fillets, pipe ones included (the slow ones are ignored in debug builds)
cargo test -p ryukei --release --test chamfers              # chamfers, ruled ones included (likewise)
cargo test -p ryukei --release --test blend_props           # blends of seeded random primitives (ignored in debug builds)
cargo test -p ryukei --release --test corners               # corners: balls, trims, mitres, rolls, fans (the slow ones are ignored in debug builds)
cargo test -p ryukei --release --test corner_props          # corners of seeded random boxes and sweeps (ignored in debug builds)
cargo test -p ryukei --release --test blend_booleans        # booleans through fillets, pipes included (the pipe ones are ignored in debug builds)
cargo test -p ryukei --release --test heal_props            # seeded bodies written with seams and healed again, and given a file's faults (ignored in debug builds)
cargo test -p ryukei --release --test mirror                # mirror images of primitives, sweeps, booleans and blends (the pipe and seeded ones are ignored in debug builds)
cargo test -p ryukei --release --test along                 # sweeps along open and closed paths against Pappus (the spline and closed ones are ignored in debug builds)
cargo test -p ryukei --release --test loft                  # lofts: frustums, prisms, holes, tangents, a ring (the ring is ignored in debug builds)
cargo test -p ryustep --release --test write                # bodies written and read back, sweeps and lofts too (those ignored in debug builds)
cargo test -p ryustep --release --test round_trip_props     # seeded bodies through STEP and back (ignored in debug builds)
cargo test -p ryustep --release --test checks               # bodies healed from the OCCT files and the committed corpus pass the self-intersection check, no pair left unchecked (about three minutes; ignored in debug builds)
sh scripts/fetch-corpus.sh                                    # the pinned STEP corpus (ryustep's and ryucad's) into target/corpus, checked by SHA-256 (curl, unzip)
cargo test -p ryukei-bench --features occt --release --test step -- --nocapture   # STEP head to head with OCCT, the pinned corpus (checked clean, drilled and filleted), ryucad's exports and the large-assembly race; devcontainer only
cargo build -p ryucad --release && RYUCAD_EXE=target/release/ryucad cargo test -p ryukei-bench --features occt --release --test step occt_reads_ryucads -- --nocapture   # OCCT reads ryucad's PCBA exports, the buck in its enclosure too (ryueda 9.D); devcontainer only
cargo test -p ryukei-bench --features occt,usd --release --test nurbs -- --nocapture   # every surface against OCCT and SMLib: the NURBS race (within 2.5 times OCCT's time, #254; its flush row printed), lofts, sweeps, offsets, shells, intersections; devcontainer only
cargo test -p ryucad --release --test bar -- --nocapture    # a 1,000-hole pattern against ryukei's own boolean, one thread (ignored in debug builds)
RYUCAD_BARS=1 cargo test -p ryucad --release --test assembly_bar -- --nocapture   # design 72's bars: 1,000 mates held and jostled, a cold daemon over a warm cache (without RYUCAD_BARS, ten times looser)
RYUCAD_BARS=1 cargo test -p ryucad --release --test script_bar -- --nocapture   # design 603's bars: #810's scripted project (56 parts, 209 instances) through one stdio session, from scratch, again, one constant and the review round (ten times looser without RYUCAD_BARS)
PYTHONPATH=python/src python3 -m unittest discover -s python/tests   # the Python client's tests (its integration tests too with RYUCAD_EXE=<a ryucad>)
UPDATE_PYTHON=1 cargo test -p ryucad --test python          # after adding an error code: the Python client's _codes.py written again
sh scripts/python-dist.sh                                    # the Python client's wheel and sdist into python/dist (needs `pip install build`)
RYUCAD_BARS=1 cargo test -p ryucad --release --test hole_bar -- --nocapture   # design 533's bars: the 1,000-hole plate tapped M6 against plain ⌀5, a 10,000-place fill clipped, holes warm (ten times looser without RYUCAD_BARS)
RYUFIELD_BARS=1 cargo test -p ryucad --release --test fields the_field_rebuild_bar -- --nocapture   # design 1480's bar: a field feature's rebuild (compile and bounds, no mesh) under 50 ms (ten times looser without RYUFIELD_BARS)
RYUFIELD_BARS=1 cargo test -p ryucad --release --test infill_bar -- --nocapture   # design 1480's gate: the infill bracket rebuilt, classified at 0.2 mm, its 3MF cold and warm, its peak heap, on four threads (ten times looser without RYUFIELD_BARS)
RYUCAD_EXE=target/release/ryucad cargo test -p ryukei-bench --features occt,formats --release --test fields -- --nocapture   # ryufield's meshes and the gate's export read by lib3mf and OCCT; devcontainer only
cargo test -p ryucad --release --test corpus                # ryucad's corpus: the committed projects against their manifest, their scripts, and the pinned assemblies once fetched
UPDATE_MANIFEST=1 cargo test -p ryucad --release --test corpus the_committed   # after a deliberate change to what the corpus builds (review it)
cargo test -p ryucad --release --test corpus -- --ignored slow_pinned          # the Voron assemblies (40 minutes to hours), after the fetch; RYUCAD_PINNED=<part of a path> for one file
RYUCAD_BARS=1 cargo test -p ryucad --features bench --release --test scale_bar -- --ignored --nocapture   # design 192's bars over the 10,000-part benchmark (a quiet machine; RYUCAD_SCALE_PARTS for fewer)
RYUCAD_BARS=1 cargo test -p ryucad --release --test step_bar -- --nocapture   # design 120's bars: the race's 1,600 parts imported, rebuilt cold and warm, and exported (minutes; ten times looser without RYUCAD_BARS)
RYUCAD_BARS=1 cargo test -p ryucad-app --release --test frames -- --ignored --nocapture   # 1,001 occurrences at 60 frames a second; hardware adapters only
ryucad interference <asm> [--instance <path>]               # which instances of an assembly share a volume
ryucad export <part> --out <file> [--rev <rev>|label:<L>] [--schema ap214] [--unit m]   # a part or assembly as STEP
ryucad export <part> --out <file.stl|file.3mf> [--chord 0.01mm] [--angle 15deg] [--ascii]  # as STL or 3MF, written by the daemon
ryucad export <part> --out <file.usda> [--no-brep|--no-mesh] [--pipe-tolerance 0.0001mm]  # as USD: omniSolid BrepArrays and meshes, instanced
cargo test -p ryukei-bench --features occt,formats --release --test formats -- --nocapture   # STL read by OCCT, 3MF by lib3mf; devcontainer only
cargo test -p ryukei-bench --features usd --release --test usd -- --nocapture   # USD opened by OpenUSD, validated and imported into SMLib by usd-brep; devcontainer only
cd fuzz && cargo +nightly fuzz run predicates               # needs nightly + cargo-fuzz (targets also: interval, euler, nurbs, mesh, feature, sweep, intersect, general, boolean, blend, expr, sketch, mate, merge, pdm, step, heal, tolerant, self_union, codec, eda, rule, eda_batch, eda_pdm, footprint, ipc2581, kicad, kicad_project, import_write, cfb, altium, odb, shapes, hole_spec, mfg_profile, batch, copper, plm, ipc2581_read, edif, sim, touchstone, title_block, query, nuxt; run offset with ASAN_OPTIONS=quarantine_size_mb=64, #746)
sh scripts/test-install.sh target/release/ryucad          # install.sh against a fake release
sh scripts/smoke.sh target/release/ryucad target/release/ryucad-app   # an agent session, then the app's offscreen frame
cargo run -p ryueda -- <command>                          # the ryueda CLI (`ryueda --help`); run in a ryueda project folder, or with -C <dir>
cargo run -p ryueda -- import design <project.kicad_pro>   # a KiCad project imported: library, design, drawing and board, recorded in imports/<name>.json
cargo run -p ryueda -- import altium <files.SchLib|.PcbLib|.IntLib…> [--into ALIAS] [--mechanical N=courtyard|fab|edge]   # Altium libraries into the library, with their embedded STEP models
cargo run -p ryueda -- import design <project.PrjPcb>      # an Altium project imported: library, design, drawing and board, recorded in imports/<name>.json
cargo run -p ryueda -- import design <board.xml|design.edf> [--pcb board.xml]   # an Allegro board through IPC-2581, a Capture design through EDIF 2 0 0 (with its board by --pcb)
sh scripts/fetch-import-corpus.sh [--no-kicad]            # ryueda's pinned KiCad projects into target/import-corpus, checked by SHA-256, with kicad-cli's exports (devcontainer)
cargo test -p ryueda --release --test import_corpus -- --ignored   # the pinned projects imported, checked and updated, to their manifest (UPDATE_MANIFEST=1 after a deliberate change)
RYUEDA_REQUIRE_ALTIUM=1 cargo test -p ryueda --release --test import_corpus -- --ignored pinned_altium   # the pinned Altium libraries and projects, after the fetch, against their manifests and their own boards' netlists
RYUEDA_REQUIRE_ALTIUM=1 cargo test -p ryueda --release --test import_corpus -- --ignored the_gate_rounds_replay --nocapture   # the gate's two agent rounds (11.F) replayed over the fetched corpus
RYUEDA_REQUIRE_IPC2581=1 RYUEDA_REQUIRE_EDIF=1 cargo test -p ryueda --release --test import_corpus -- --ignored pinned_ipc2581 kicad_boards_through_ipc2581 pinned_capture --test-threads=1   # the pinned IPC-2581 boards against their PhyNets and revisions, KiCad's both ways, and Clay, after the fetch (about 30 minutes)
RYUEDA_REQUIRE_KICAD_CLI=1 cargo test -p ryueda --release --test import_kicad_cli -- --ignored --nocapture   # the import fixture read by kicad-cli, its nets and pads against ryueda's; devcontainer only
UPDATE_GOLDEN=1 cargo test -p ryueda --test determinism   # after a deliberate change to ryueda's netlists, ERC or imports
cargo test -p ryueda --release --test design_review        # design review on the RP2040: its review data clean, then the review round's eight seeded faults in its brief
RYUEDA_CHECK_KEPT=1 cargo test -p ryueda --release --test cli   # every board check a session keeps held to a fresh one, once a state: it panics with what differs
RYUEDA_SEED=1000 RYUEDA_SEEDS=300 cargo test -p ryueda --release --test board_props a_session_says   # more seeds of a session's checks against fresh ones (32 by default, which must also reach every kept rule)
RYUEDA_BARS=1 cargo test -p ryueda --release --test bar -- --nocapture   # design 157's bars: 10,000 occurrences loaded, flattened and checked, and a warm daemon's write (without RYUEDA_BARS, a time over ten times its bar is a GitHub warning, not a failure)
RYUEDA_REQUIRE_GERBV=1 cargo test -p ryueda --release --test gerbv -- --ignored --nocapture   # ryueda's fabrication packages read by gerbv, its rasters against ryu-board's; devcontainer only
cargo build -p ryueda --release && RYUEDA_EXE=target/release/ryueda RYUEDA_REQUIRE_NGSPICE=1 cargo test -p ryueda-bench --features ngspice --release --test ngspice -- --nocapture   # ryu-spice's circuits and the corpus's testbenches against ngspice, every margin printed; devcontainer only
RYUEDA_REQUIRE_SKRF=1 cargo test -p ryueda-bench --features skrf --release --test skrf -- --nocapture   # ryu-si against scikit-rf: Touchstone, cascade, connect, renormalize, mixed mode, singular values, a TDR; devcontainer only
sh scripts/fetch-ipc2581.sh                                # the IPC-2581C schema into target/ipc2581, checked by SHA-256 (curl)
RYUEDA_REQUIRE_XMLLINT=1 cargo test -p ryueda --release --test ipc2581 -- --ignored --nocapture   # ryueda's IPC-2581 against the schema; devcontainer only (xmllint)
UPDATE_GOLDEN=1 cargo test -p ryu-ipc2581 --test determinism   # after a deliberate change to IPC-2581's bytes
sh scripts/fetch-kicad.sh                                 # KiCad 9.0.9's symbol, footprint and 3D model libraries into target/kicad, checked by SHA-256
RYUEDA_REQUIRE_KICAD=1 cargo test -p ryueda --release --test kicad_corpus -- --nocapture   # every item of those libraries imports or is a typed refusal
sh scripts/test-install-ryueda.sh target/release/ryueda   # install-ryueda.sh against a fake release
sh scripts/smoke-ryueda.sh target/release/ryueda          # an agent session: a KiCad library imported, a small design, its netlist, ERC and check, and a board routed, checked and exported
cargo run -p ryudfm -- <command>                          # the ryudfm CLI (`ryudfm --help`); run in a ryudfm project folder, or with -C <dir>, or on a job's path
UPDATE_GOLDEN=1 cargo test -p ryu-board --test determinism   # after a deliberate change to board shapes or renders
UPDATE_GOLDEN=1 cargo test -p ryudfm --test determinism   # after a deliberate change to what ryudfm reads or renders of the committed boards
UPDATE_MANIFEST=1 cargo test -p ryudfm --test corpus      # record the committed boards' counts after a change that reads more (review them)
sh scripts/fetch-dfm-corpus.sh                            # the pinned KiCad boards exported to ODB++, and every corpus board's KiCad DRC, into target/dfm-corpus; devcontainer only (its KiCad)
cargo test -p ryudfm --release --test pinned -- --ignored   # the pinned boards to their counts and KiCad's own results, after the fetch
RYUDFM_BARS=1 cargo test -p ryudfm --release --test bar -- --nocapture   # design 213's and 245's bars: a dense board read and shaped, a warm daemon's inspect and render, its copper connected, cleared and edited (ten times looser without RYUDFM_BARS)
cargo test -p ryudfm --release --test copper_corpus        # the committed boards' copper to their manifest lines and their IPC-D-356 netlists (ignored in debug builds)
cargo test -p ryudfm --release --test kicad_drc -- --ignored --nocapture   # opens, shorts and gaps against KiCad's DRC at 0.2 mm, after the fetch; devcontainer only
sh scripts/test-install-ryudfm.sh target/release/ryudfm   # install-ryudfm.sh against a fake release
sh scripts/smoke-ryudfm.sh target/release/ryudfm          # an agent session: minimal-clean imported, inspected, rendered, checked, updated and undone
cargo run -p ryuplm -- <command>                          # the ryuplm CLI (`ryuplm --help`); run in a catalogue, or with -C <dir>
UPDATE_GOLDEN=1 cargo test -p ryuplm --test determinism   # after a deliberate change to what a catalogue writes or answers
sh scripts/test-install-ryuplm.sh target/release/ryuplm   # install-ryuplm.sh against a fake release
sh scripts/smoke-ryuplm.sh target/release/ryuplm          # an agent session: a catalogue, items numbered, edited, checked, undone
RYUPLM_BARS=1 cargo test -p ryuplm --release --test bar -- --nocapture   # design 734's bars: 100,000 items loaded, checked, imported and imported again, where-used over ten checkouts (ten times looser without RYUPLM_BARS)
UPDATE_FIXTURES=1 cargo test -p ryuplm --test imports the_fixtures      # after a deliberate change to the committed import fixtures (review them)
```

Releases are cut by pushing a tag `vX.Y.Z` (or `vX.Y.Z-pre`, published as a prerelease). The version comes from the tag, never from a file: the workspace version in the repo stays `0.0.0`, and `.github/workflows/release.yml` stamps the tag's version in (`scripts/stamp-version.sh`), builds, tests and publishes, then tests the installers against the new release. Pushing a tag publishes, so it follows the release roadmaps (`release` for this repo, `service-release` for ryupdm-service; design 116): each version is cut when its product phase is done, as a pre-release (`vX.Y.0-pre.N`, pushed by the stage's agent), e2e on Mac, Linux and Windows, a burn-down PR, then the release tag (`vX.Y.0`), which only the coxswain pushes, or the owner. ryueda has a version line of its own (design 150): `ryueda-vX.Y.Z` tags (or `ryueda-vX.Y.Z-pre.N`), which only `.github/workflows/ryueda-release.yml` takes (`crates/ryueda/tests/release.rs` checks that no release workflow takes another's), publish the `ryueda` binaries with `install-ryueda.sh` and `install-ryueda.ps1`, never as GitHub's latest release (that is ryucad's, which `install.sh` fetches), after the same `full.yml` gate; they follow the `ryueda-release` roadmap the same way, and nothing is tagged until its stage 1. ryudfm has one too (design 173), the same way: `ryudfm-vX.Y.Z` tags (or `ryudfm-vX.Y.Z-pre.N`), taken only by `.github/workflows/ryudfm-release.yml`, publishing the `ryudfm` binaries with `install-ryudfm.sh` and `install-ryudfm.ps1`, never as GitHub's latest release, following the `ryudfm-release` roadmap, nothing tagged until its stage 1. ryuplm has one too (design 734), the same way: `ryuplm-vX.Y.Z` tags (or `ryuplm-vX.Y.Z-pre.N`), taken only by `.github/workflows/ryuplm-release.yml`, publishing the `ryuplm` binaries with `install-ryuplm.sh` and `install-ryuplm.ps1`, never as GitHub's latest release, following the `ryuplm-release` roadmap, nothing tagged until its stage 1. No other tags.

Development happens on a headless Linux VM using the devcontainer, driven by the `devcontainer` CLI rather than VS Code:

```sh
devcontainer up --workspace-folder .
devcontainer exec --workspace-folder . cargo test --workspace
```

The product targets Windows, macOS, and Linux natively, not just WSL. CI (`.github/workflows/ci.yml`) runs fmt, clippy, and tests on Linux x64, Linux ARM, macOS ARM, and Windows, and also checks that the devcontainer builds. The devcontainer is always Linux, so the CI matrix is the only proof that native Mac and Windows builds work.

## Layout

- `crates/ryu-math`: deterministic scalar math (library): `libm` and `sqrt`, the same bits everywhere. `ryukei` re-exports it as `ryukei::math`, which kernel code uses. Its `tol` holds the numeric policy's constants (`LINEAR_RESOLUTION`, `ANGULAR_RESOLUTION`, `SIZE_BOX_HALF`), which `ryukei::tol` re-exports.
- `crates/ryu-name`: the stable name's value type (library): `Name`, its text and nothing else; `ryukei::name` re-exports it and derives names through its `Derive` trait. It depends on nothing.
- `crates/ryukei`: the B-rep geometry kernel (library).
- `crates/ryusketch`: the 2D constraint solver for sketches (library), and `ryusketch::core`, the solver apart from sketches. It depends on `ryukei` only for `math`.
- `crates/ryumfg`: whether a mechanical part can be made by a process (library): limits with bounds, the verdicts fault, clear and cannot_say, the rules by process over plain facts, and results folded to one finding per cause. It depends on `ryukei` only, and never reads files or names a shop; ryucad's `mfg` reads the profiles, measures the part and reports. `catalogue.json` holds the 42 checks with each limit's page and date.
- `crates/ryumate`: the rigid-body mate solver for assemblies (library), over `ryusketch::core`. It depends on `ryukei` only for `math`, and never reads files, documents or sessions.
- `crates/ryu-doc`: what every ryu product's files are written in (library): canonical JSON, IDs and project IDs, sources, units, expressions, and the error type with every product's codes. It depends only on `ryu-math`, `serde` and `serde_json`.
- `crates/ryucad-doc`: ryucad's file format (`doc`, `units`, `expr`, `error`), split out so ryupdm can read projects; `ryucad` re-exports each under its old path. `units`, `expr`, `error` and `doc`'s `canonical`, `id` and `source` are `ryu-doc`'s, re-exported here.
- `crates/ryu-session`: what a ryu product's session daemon shares (library), generic over a `Product` marker (ryucad's is `ryucad::Cad`): JSON-RPC framing, endpoints, notifications, freshness (`fresh::Stamps`), participants (`live`), the activity log with undo, the preferences file (`prefs`; the keys stay the product's), and the daemon loop and its clients, over a `Serve` impl (the product's requests and session). ryucad names its types for itself (`ryucad::endpoint::Endpoint`), so its callers never see the parameter.
- `crates/ryupdm`: local product data management (library): the PDM settings, part properties, revision labels, release records, the release branch's history and tags, part states, the release checks, the commit guard and merge validation. It reads projects through `ryucad-doc` and Git through `gix`, and never calls the kernel, a session or the app.
- `crates/ryu-cfb`: Microsoft compound files (MS-CFB) read, every chain checked (library): product-neutral, depending on nothing; its `testing` feature writes version 3 files. ryueda reads Altium's libraries through it.
- `crates/ryu-part21`: STEP's exchange structure alone (library): Part 21 parsed and written, with no kernel. `ryustep` re-exports it; `ryueda` checks 3D models with it.
- `crates/ryustep`: STEP files (library): Part 21 exchange structures, the AP203/AP214/AP242 entities, units and the product tree, and bodies read and written. `tests/data/occt` holds files OCCT wrote, with the `gen.cpp` that made them; `tests/corpus` holds public domain NIST test models, byte for byte, with `manifest.txt` and the pinned corpus's `pinned.txt`.
- `crates/ryuformats`: the formats ryucad writes besides STEP (library): STL and 3MF from ryukei's meshes, a deterministic zip writer, and USD (a layer model, usda, omniSolid BrepArrays from ryukei's bodies), pure Rust over `ryukei`, `miniz_oxide` and `rayon`. It never depends on ryucad or `ryustep`, and ryukei never depends on it.
- `crates/ryucad`: the application layer and binary. It imports ryueda's PCBA documents through `ryu-mcad`, and never depends on `ryueda`, not even as a dev-dependency.
- `crates/ryueda`: electronics CAD (library and binary): projects and library projects of canonical JSON, symbols, footprints, models and library components, connectivity, the flattened netlist, ERC, `check` and KiCad library import, boards (placement, routes, DRC through `ryu-copper`, fabrication packages through `ryu-gerber`), behind a CLI and a daemon. It depends on `ryu-doc`, `ryu-session`, `ryu-part21`, `ryu-board`, `ryu-copper`, `ryu-gerber`, `ryu-ipc2581`, `ryu-mcad`, `ryu-spice` and `ryu-si` (and the schematic, parts, PDM and review crates), never on the kernel, `ryustep`, `ryucad` or `ryudfm`. `tests/data/kicad` holds KiCad-format files written for its tests, and `tests/kicad/pinned.txt` the pinned KiCad libraries.
- `crates/ryu-si`: signal integrity, product-neutral (library): complex networks of S-parameters with per-port references, Touchstone 1.1 and 2.0 read and written, connection, cascade and mixed mode, passivity and causality, its own FFT, the time domain (TDR, TDT), lines from `ryu-board`'s impedance models with loss, vias, and channels. It depends on `ryu-math`, `ryu-board` and `rayon` only.
- `crates/ryueda-bench`: ryueda's simulators against their references (`publish = false`): behind its `ngspice` feature, ngspice run as a process in batch mode on the netlists ryu-spice and `ryueda sim netlist` run, its raw files read and compared per analysis; the corpus's testbenches through the ryueda binary `RYUEDA_EXE` names. Behind its `skrf` feature, scikit-rf run as a Python process on Touchstone files ryu-si writes. The devcontainer installs ngspice and scikit-rf; nothing else needs them.
- `crates/ryu-board`: the board model every ryu product's boards are read into (library): integer nanometre geometry, exact decimals, placements, ODB++'s standard and user symbols, exact shapes of features and stroke text, layers, steps, components, nets, drills and the stackup with capabilities and notices, and the PNG and SVG renderer. It depends on `ryu-math`, `rayon` and `png` only; its `testing` feature holds seeded symbols and features and the golden hashes.
- `crates/ryu-gerber`: Gerber X2 and Excellon written from `ryu-board` shapes (library), and a test-only reader; product-neutral, it depends on `ryu-board` only.
- `crates/ryu-ipc2581`: IPC-2581 revision C written from `ryu-board` shapes and any revision read from any writer's file (`parse`, library), and a test-only reader over it; product-neutral, it depends on `ryu-board` and `roxmltree`.
- `crates/ryu-mcad`: the PCBA and envelope documents exchanged between ryueda and ryucad, and the one meaning of a footprint's model transform (library); product-neutral, over `ryu-doc`.
- `crates/ryudfm`: design for manufacturing of boards (library and binary): the ODB++ reader (`odb`: folders and archives into `ryu-board`'s model, faults and warnings), projects of canonical JSON holding boards as committed inputs, import and update, `inspect`, renders and `check`, behind a CLI and a daemon. It depends on `ryu-board`, `ryu-doc` and `ryu-session`, never on the kernel or another product. `tests/corpus` holds the committed ODB++ boards with `manifest.txt` and the pinned boards' `pinned.txt`.
- `crates/ryuplm`: product lifecycle management (library and binary): catalogues of items in canonical JSON (`ryuplm.json`, `items/<ab>/<id>.json`), part numbers and numbering schemes, AMLs, classes, `check`, releases through ryupdm's core, merge driver and textconv, links to ryucad and ryueda representations, BOMs, where-used, imports from CSV and XLSX through committed mappings (`imports/<name>.json`), behind a CLI and a daemon. It depends on `ryu-doc`, `ryu-session`, `ryu-git`, `ryueda-parts` and `ryupdm` (its `cad` feature behind ryuplm's own default `cad`, for linked ryucad assemblies' lines), never on the kernel directly or another product.
- `crates/ryucad-app`: the desktop app, a client of the daemon (`core`: link, model, people, navigation, picking, forms; `ui`: the egui window and the wgpu scene).
- `packaging/`: what the installers register: the Linux desktop entry and project MIME type, and the macOS launcher's AppleScript.
- `crates/ryukei-testkit`: test-only helpers (exact references, seeded inputs, golden hashes, Euler operator sequences, sweeps, sweeps along paths and lofts, booleans, blends and shapes to heal from bytes, random NURBS). Never a runtime dependency.
- `crates/ryukei-bench`: divan benchmarks, and the comparisons behind its `occt` and `smlib` features: `cxx` shims over a system OCCT 7.8 and over `libsmlib`, the kernel of NVIDIA's USD BRep built from a pinned commit. The devcontainer installs both.
- `fuzz/`: cargo-fuzz targets, outside the workspace (nightly only).
- `install.sh`, `install.ps1`: the installers, also published with each release. `install-ryueda.sh`, `install-ryueda.ps1`: ryueda's, published with each of its releases, installing to `~/.ryueda/bin`. `install-ryudfm.sh`, `install-ryudfm.ps1`: ryudfm's likewise, installing to `~/.ryudfm/bin`. `install-ryuplm.sh`, `install-ryuplm.ps1`: ryuplm's likewise, installing to `~/.ryuplm/bin`. `scripts/` holds their tests and the release smoke tests.
- Design documents, roadmaps and plans live only in the Coxswain planning project `ryucad-ryukei` (`cox doc list`), never as markdown in the repo, so there is one copy of each.

ryupdm's local PDM (the `ryupdm` crate and its commands) lives in this repo; its hosted review service lives in the private repo `Seiraiyu/ryupdm-service` (see Hosted review below).

The boundary between the two crates is deliberate. ryukei works on single bodies (geometry, topology, booleans, blends, tessellation) and must not depend on documents, assemblies, or agents. Large-assembly performance (instancing, lazy loading, caching, incremental recompute) and the agent interface live in ryucad. Keep both in this repo until the kernel API settles.

## Kernel principles

- **Parasolid-level is the goal.** Supporting analytic surfaces first (planes, cylinders, cones, spheres, tori, and fillets between them) only sets the order of work, not the scope. Never hard-code analytic-only assumptions into the core types. Analytic surfaces are fast special cases of a general surface/curve representation that NURBS will slot into.
- **Tolerant modeling from day one.** Edges and vertices carry their own tolerances.
- **Data-oriented topology.** Store topology in flat arrays referenced by IDs, not reference-counted pointer graphs like OCCT's. This makes models cheap to copy, cache-friendly, and shareable across instances.
- **Parallel from the start.** Design operations so independent work (tessellation, separate bodies, recomputing independent parts) can run concurrently.
- **Stable names for faces and edges.** Agents need references to faces and edges that survive a rebuild. FreeCAD's "toponaming" problem is the failure to avoid.
- **Deliberate numerical precision.** Decide explicitly which calculations must be exact and which can use floating point with tolerances.
- **Identical results on every platform.** The same model must produce the same result on every OS and CPU. Don't use the platform's own math functions (`f64::sin` and similar) where results must match; use a portable implementation such as the `libm` crate. Use fused multiply-add only explicitly, never fast-math, and only portable or runtime-selected SIMD. Otherwise booleans can succeed on one OS and fail on another, and saved test results won't match across machines.
- **CPU-only.** The kernel needs 64-bit floats and branch-heavy code, which GPUs handle poorly, so performance comes from the memory layout and running on many cores. GPU work (viewer, rendering for agents, clash detection) belongs in ryucad. CI uses software renderers for it.
- **Keep C++ kernels out of the default build.** Put OCCT and SMLib behind a Cargo feature or in a separate bench crate, so the default build has no C++ dependency on any platform.
- **Robustness through testing at scale.** Use a corpus of real models, randomly generated and mutated operations, checks that the topology stays valid after every operation, comparison of results against OCCT and SMLib, and benchmarks against OCCT's numbers. OCCT and SMLib may serve as references and benchmark baselines, and as a temporary fallback (in ryucad, preferring SMLib) for operations ryukei can't do yet, but never as the long-term kernel. See "Reference kernels" in design 14 (ryukei roadmap).
- **Port SMLib's algorithms, not its numerics.** SMLib (NVIDIA's USD BRep, Apache 2.0) may be ported into ryukei. Keep its NOTICE and credit it in the ported file. Topology decisions still go through `ryukei::predicates`, `ryukei::interval` and `tol`, never SMLib's float tests.

## Decisions by area

What each phase decided is recorded per area under `docs/claude/`. Read the guide for the area you're changing before you change it; they aren't loaded automatically (only the numerics guide is imported, since its determinism rules apply to every change).

- @docs/claude/kernel-numerics.md — units, tolerances, precision policy, determinism
- `docs/claude/kernel-topology.md` — flat-array B-rep bodies, Euler operators, stable names, validity
- `docs/claude/kernel-geometry.md` — curves, surfaces, NURBS, derivatives, projection
- `docs/claude/kernel-tessellation.md` — certified, watertight, parallel meshing
- `docs/claude/kernel-sweeps.md` — profiles, extrude and revolve
- `docs/claude/kernel-intersections.md` — pcurves, cavities, analytic intersections, the self-intersection check
- `docs/claude/kernel-booleans.md` — analytic booleans
- `docs/claude/kernel-blends.md` — pipes, fillets, chamfers, corners, booleans on blends
- `docs/claude/step.md` — ryustep, bodies both ways, healing, real-world files
- `docs/claude/kernel-general-intersections.md` — intersections of every surface
- `docs/claude/kernel-paths-lofts.md` — sweeps along paths and lofts
- `docs/claude/kernel-offsets.md` — offset bodies and shells, sweeps' offsets, offsets' NURBS forms
- `docs/claude/kernel-measure.md` — measurement: properties, distances, angles, mass, with bounds
- `docs/claude/kernel-tolerant.md` — tolerant modeling: the tube model in booleans and blends, self-union, global offsets
- `docs/claude/kernel-work.md` — bounded work: cancels, deterministic budgets, the kernel's caps
- `docs/claude/kernel-sheets.md` — sheet bodies: kinds, laminar edges, the sheet operators, extraction
- `docs/claude/kernel-sheet-metal.md` — sheet metal: recognition, unfolding, flat patterns
- `docs/claude/kernel-projection.md` — projection: views, projected curves, silhouettes
- `docs/claude/kernel-tweaks.md` — face tweaks: moving, offsetting and replacing faces, and drafts
- `docs/claude/kernel-direct-editing.md` — direct editing: the local re-trim, topology-changing tweaks
- `docs/claude/ryucad-core.md` — projects, units, rebuild, the agent CLI, the daemon, releases
- `docs/claude/ryucad-session.md` — participants, notifications, activity and undo, settings, meshes, renders, doctor
- `docs/claude/ryucad-app.md` — the desktop app
- `docs/claude/ryucad-parameters.md` — parameters and expressions
- `docs/claude/ryusketch.md` — the sketch solver
- `docs/claude/ryucad-sketches.md` — sketch features, sweeps, references, recompute, sketches in the app
- `docs/claude/ryucad-git.md` — diff, check, merge, the compare view and conflict panel
- `docs/claude/ryucad-solids.md` — solids, fillets, chamfers, holes, patterns
- `docs/claude/ryucad-direct-editing.md` — direct editing: deletes, topology-changing tweaks, blend edits, the edit budget
- `docs/claude/ryucad-sheet-metal.md` — sheet metal: base and edge flanges, the bend table
- `docs/claude/ryucad-assemblies.md` — assemblies, mates, scale, interference
- `docs/claude/ryucad-step.md` — STEP import, re-import and export
- `docs/claude/ryucad-scale.md` — the benchmark project, file events, the memory budget, the window at scale
- `docs/claude/ryucad-internals.md` — ryucad's internals: the CLI in the library, tests that build once, the server split, feature kinds, the session's caches, the app's workspace
- `docs/claude/ryucad-formats.md` — export formats: the scene, STL, 3MF, USD, and their references
- `docs/claude/ryucad-reference.md` — geometric references, the resolver, datum planes, axes and points and their uses
- `docs/claude/ryucad-inserts.md` — inserts and deleted bodies: solid keys, pins and updates, Git and PDM
- `docs/claude/ryucad-surfaces.md` — sheets in the model, surface sweeps, planar faces
- `docs/claude/ryucad-annotations.md` — annotations: files, proposed changes and their capture, annotation revisions, apply, the lifecycle, participant modes
- `docs/claude/ryucad-drawings.md` — drawings: ryu-draw, drawing and template files, views through ryukei's projection, layout, PDF, SVG and PNG
- `docs/claude/ryucad-scripting.md` — scripting: `ryucad session --stdio`, paths made absolute, the in-process fallback, cancel
- `docs/claude/ryucad-python.md` — the Python client: finding ryucad, the session, errors, tests and publishing
- `docs/claude/ryucad-agents.md` — ryucad for agents: the skills in the binary, `ryucad docs`, `skills install`, the help pointer, AGENTS.md, `--print-request`, the drift tests
- `docs/claude/ryupdm.md` — the PDM data model and local PDM
- `docs/claude/ryupdm-review.md` — hosted review
- `docs/claude/shared-crates.md` — ryu-math, ryu-doc, ryu-session
- `docs/claude/ryudfm.md` — ryudfm: the board model and shapes (`ryu-board`), the ODB++ reader and corpus, projects, the CLI, renders and releases
- `docs/claude/ryuplm.md` — ryuplm: catalogues, items, numbers, AMLs, classes, the CLI and releases
- `docs/claude/ryuplm-app.md` — the ryuplm window: tiles and readers, the Items list's windows, pointing and follow, documents, shipping the app
- `docs/claude/ryueda.md` — ryueda projects, library projects, symbols, footprints, models, library components
- `docs/claude/ryueda-schematic.md` — ryueda schematics: properties and designator formats, the ryusch engine, layout files and their commands
- `docs/claude/ryueda-parts.md` — ryueda part data: the vocabulary, categories, alternates, library search, the parts cache and identification findings
- `docs/claude/ryueda-git.md` — ryueda in Git: revisions, attributes and install, textconv, doctor
- `docs/claude/ryueda-pdm.md` — ryueda PDM: parts, properties, content hashes, releases, the guard and Git
- `docs/claude/ryueda-app.md` — the ryueda window: the scene drawn, picking, marks, follow, the lists, `ryueda open`, shipping the app
- `docs/claude/ryueda-board.md` — ryueda boards: board files, placements, shapes, the stroke font, renders, routes and DRC, fabrication outputs, the breakout, the buck, routing, pairs and impedance, the RP2040
- `docs/claude/ryueda-sim.md` — ryueda simulation: models on library components, SPICE files, testbenches, SI and PI, design review
- `docs/claude/ryueda-import.md` — ryueda design import: the import model and writer, KiCad projects, updates and checks, Altium, Cadence, the gate
- `docs/claude/ryueda-agents.md` — ryueda for agents: skills, `ryueda docs`, `skills install`, the help pointer, the drift tests
- `docs/claude/ryufield.md` — the field kernel: nodes, tapes, certified intervals, the octree, the mesher, simplification
- `docs/claude/ryumfg.md` — design for manufacturing of mechanical parts: verdicts, sources, thickness and tool access, the seeded parts and the agent round

When a plan records what it decided, it edits or adds only its area's file under `docs/claude/`. It doesn't touch CLAUDE.md, except to add one import line here for a new area, and it never writes project status anywhere in the repo.

## Persistence (decided 2026-10-16)

A ryucad model is a folder of canonical text feature files in a Git repo, one per feature or object, rebuilt deterministically by ryukei. Git provides history, branches and merges; ryucad supplies CAD-aware diff and merge drivers, and features reference topology by stable name. Derived data (bodies, meshes, renders) is a cache, never committed. ryupdm builds on the same repos rather than a second store. This follows the freecad-spike (github.com/Seiraiyu/freecad-spike) GO verdict, without FreeCAD.

## Open decisions

Don't assume an answer to these. Ask the user, or record the decision here once it's made:

- When the MCP adapter over `proto` arrives.

## License (decided 2026-11-06)

Everything in this repository is Apache-2.0 (`LICENSE`, `NOTICE`; `license.workspace = true` in every crate), ryupdm's local PDM included, the owner's choice. What is paid is the hosted service and its signing trust, in the private `Seiraiyu/ryupdm-service`. Third-party files keep their own licences, named in `NOTICE`. Release archives carry `LICENSE` and `NOTICE`.
