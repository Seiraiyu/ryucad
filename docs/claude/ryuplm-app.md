## The window (decided in ryuplm 1.E)

The design is document 938 in the Coxswain planning project `ryucad-ryukei` (phases 9 to 11); this is its plan 1.E (document 980), with story 14555 (the Documents tab) moved from ryuplm 3.B.

- **Its own crate.** `crates/ryuplm-app` is ryuplm's window on the shared shell `ryu-app`, a client of the catalogue's daemon (question 1216: never inside ryucad-app). It depends on `ryuplm` with `default-features = false` (no `cad`: the daemon does the reading), `ryu-app`, `ryu-session` and `ryu-doc`, and never on ryucad, ryueda, the kernel or another window (`tests/deps.rs`; CI's `ryuplm-core` job checks `cargo tree`). `core` is the window without egui, tested headless; `ui` is a thin egui view over it.
- **It watches, points and judges** (question 1217): it writes nothing but Undo and Redo. An empty tile shows the CLI command that would fill it, with Copy.
- **Tiles.** Navigator (left: classes, states, items with errors or warnings, import mappings, each with its count, each filtering Items), Items (centre), Item (right: fields, declared properties with their types, the AML preferred first, representations with Open, previous numbers, provenance, its findings), and BOM, Where used, Findings, Changes, Releases, Imports, Documents and Activity below. Every tile has its tab (`all_panes_must_have_tabs`). The BOM opens a child's own lines a level at a time; a child already above its line (a loop, which writes refuse but a merge or a hand edit can leave, and `check` reports) is drawn with no lines of its own.
- **Readers** (`core::reader`, `Window::want`). Each tile's answer is one reader with one request in flight: asked again while one is out, it is sent once more when that one is answered, so a burst of `project.changed` (a large import) is one round per reader. A tile's readers are first asked the first frame it is drawn (`Window::shows`) and on every `project.changed` after. Every reader goes on the aside connection, so the main one carries only the Items list's windows, pointing and writes; the first tick asks the rows before anything else. `Window::asks` counts sends, for the tests.
- **The Items list** (`core::rows`) is windows of `item.list`: the rows in view and `AHEAD` (200) each side, one ask in flight, asked again when the filter, sort or catalogue revision moves; the old rows stay shown until the new arrive. The Navigator's counts are one `item.list --counts` (`limit: 0`), every item counted by class, state, findings and import in the list's own pass.
- **Marks** (`core::marks`): this window's selection, hover, others' selections in their colours, highlights in their style's colour, then a changed flash (2 s, `ui.flash_changes`), drawn as a stripe at the row's left edge and a tint. Colours are held to the tile's background by `ryu_app::style::held` (moved there from ryueda-app's `core::paint` by this plan, question 1278): 3:1, the selection 4.5:1, the hover 7.5:1. Only glyphs the shell's fonts have are drawn (findings as `2 err 1 warn`).
- **Pointing** (`core::pointing`): the selection and view (`item`, `tab`, `list`) go to the daemon at most every 150 ms, the last winning; a participant's view is adopted when it moved and is the window's own Go to or (with `ui.follow_shows`) another's show, never an echo of its last eight `view.set`s; the People strip follows another participant's item, tab and list. A `selection.set` goes on the main connection while the Items list has nothing out there and aside otherwise, and the daemon serves the two apart, so one is out at a time (`Throttle::ordered`): the next, the last value, goes once it is answered, and the session applies them in the order picked. The view's tab is a bottom tab drawn this frame, kept while it is (two tabs split side by side are both drawn every frame; `Window::drawn`).
- **A lost daemon** greys every tile and says so in the status line; the link reconnects from 250 ms, doubling to 5 s, and every reader is asked again.
- **Documents** (story 14555): the open item's documents (`item.show`'s `documents`, each this catalogue's read by `document.show`), or with Every document `document.list` (text search, 200 at most). Open writes the bytes to `<temp>/ryuplm-app-<pid>/<ID>/<name>`: a Git-stored document's through the window's own `document.get`, a service-stored one's through `ryuplm --no-daemon document get` (the CLI fetches service bytes, ryuplm 3.B), then the OS's opener (`xdg-open`, `open`, ShellExecuteW on Windows), or `RYUPLM_OPENER` (tests). The path is one argument, never a command line: a file name may hold `&`, `^`, `%` and parentheses, which `cmd /c start` would read as its own (the review of #1109). On Windows a file whose extension is a program's (`PATHEXT`'s, or `opener::PROGRAMS`: `.bat`, `.ps1`, `.lnk` …) isn't opened, since the shell would run it; the toast names the folder it was written to. With no item open the tab lists every document without that being the Every document choice, so opening an item lists its own again (`Window::docs_listing`).
- **Representations' Open** runs `ryucad open` or `ryueda open` on the folder `reps.list` found, when that program is installed (`core::launch`).
- **Preferences** are ryuplm's schema's `ui.*` and `app.window`, in the user's file.
- **Binary.** `ryuplm-app [DIR]`; `--version` prints the CLI's envelope; `--smoke [DIR]` opens the catalogue, waits for its first rows and draws two frames offscreen.
- **Testing.**
  - Unit tests in `core` (rows, readers, lists, marks, flash, pointing, window, documents, opener, launch, command, product, people) and `ui::tiles`, `ui::app`.
  - `tests/cli.rs` (the command line, and `--smoke` on a seeded catalogue), `tests/window.rs` against real daemons (the list and a search, a pick read by an agent, an agent's show adopted and not with follow off, a finding's Show, Undo, an import as one round, a lost daemon found again, a document opened), `tests/snapshot.rs` (the window in both themes on lavapipe, `UPDATE_SNAPSHOTS=1`, and every control named), `tests/frames.rs` (the bars, ignored).
  - The tests run `target/<profile>/ryuplm`, built if stale, or as given (`RYUPLM_TEST_PREBUILT`). They skip without an adapter unless `RYUPLM_REQUIRE_GPU` (or `RYUCAD_REQUIRE_GPU`) is set; they draw one at a time (a lock in one process, nextest's `window` group across processes). Their folder is a repository of its own, and each seeded catalogue is `ryuplm::testing`'s files with `ryuplm init`'s project ID.
  - CI runs `--test window` in a job of its own; `--test snapshot` and `--test cli` in the workspace partitions.
- **Bars** (design 938; `tests/frames.rs`, hardware adapters, `RYUPLM_BARS=1`): the first rows within 2 s of opening a 100,000-item catalogue on a warm daemon, a scrolled frame within 16.7 ms (median), a search's rows within 100 ms of the last key, a pick seen by an agent within 200 ms. Measured on cox-worker-3 (NVIDIA RTX 5060, Vulkan, load about 2.4-2.7, nothing else running), release, round 6 at fa9148677:
  - first rows 1.48-1.67 s (bar 2 s), a scrolled frame's median 320-325 µs (bar 16.7 ms): met strict;
  - a search's rows 911-934 ms: within the loose 1 s, nine times the strict 100 ms;
  - a pick seen by an agent 0.61-1.16 s: within the loose 2 s; the strict 200 ms is unmeasured, since a strict run stops at the search first.
  - At v0.2.0 (ryuplm-release 2.A, design 1091), same box and adapter (the RTX 5060; `frames` skips a software adapter), load 1.31-1.69, five strict runs at b9d2f3876: first rows 70.6-80.4 ms, a scrolled frame's median 340-351 µs, a search's rows 18.9-44.5 ms, a pick seen by an agent 19.1-78.1 ms. All four met strict, round 6's two misses included (#1018, the freshness scan behind them, is closed).

  Both strict misses are ryu-session's freshness scan (#1018), 250-470 ms a request at 100,000 items, while every request and every 250 ms poll pays one: a search is one request, a pick two (the window's `selection.set`, the agent's `selection.get`). What the window could do it does: the rows first, readers and pointing aside, one request for the Navigator's counts, a scrolled list asking once it rests (80 ms), a pick sent at once on the list's idle connection, and ryuplm's `publish` hashing revisions once per generation.
- **At v0.2.0 (ryuplm-release 2.C).**
  - Menus label shortcuts with `ryu_app::keys::Chord::label`, as the platform writes them: ⇧⌘Z on macOS, Ctrl+Shift+Z elsewhere (#1325). A count of one reads "1 item".
  - A representation's Open leads its row; the project's hash is on hover, and the folder, or "not found", on a line of its own (#1320).
  - Evidence that isn't valid at the window's day says when it expired, or when it begins (#1324).
  - An ECO's card says when the rules let its author approve it (`Approval::self_allowed`, #1323).
  - Numbers, not IDs (#1322): a toast names the part by the number its request gave (the activity entry's `params`), and an ECO's change names the ECO; compliance paths name their items by `compliance.show`'s `numbers`; an ECO's rows read `<child> × <quantity>`.
- **Shipping.** See `ryuplm.md`'s live session section: ryuplm's archives carry the app from v0.2.0 (question 1219).
- **Commands.**
  - `cargo run -p ryuplm-app -- <catalogue folder>` (`cargo build -p ryuplm` first; it needs `ryuplm` beside it).
  - `RYUPLM_REQUIRE_GPU=1 cargo test -p ryuplm-app -- --test-threads=1`.
  - `UPDATE_SNAPSHOTS=1 cargo test -p ryuplm-app --test snapshot`.
  - `RYUPLM_BARS=1 cargo test -p ryuplm-app --release --test frames -- --ignored --nocapture` (hardware adapters).
  - `sh scripts/smoke-ryuplm.sh target/release/ryuplm target/release/ryuplm-app`.

## Compliance and cost in the window (decided in ryuplm 7.C, design 1028)

- **The Items list** gains Compliance and Cost columns, after Class. Each is drawn only when it has something to say, so a catalogue without regulations or costs keeps its list as it was, Findings in view.
  - The Compliance column appears when the catalogue declares regulations. It holds a mark per regulation in key order, filled in the status's colour (compliant `#2e7d32`, exempt `#00838f`, contains `#ef6c00`, not compliant `#c62828`, not applicable `#757575`, each held to 3:1), or outlined for unknown.
  - The Cost column shows the recorded unit cost, `≈` when rounded. It is drawn when the catalogue has a currency (`project.info`'s `currency`) or once any row read has a unit cost (`Rows::priced`, kept so the column never comes and goes with a scroll).
  - A row's hover text holds its statuses and unit cost whole, and its accesskit name reads number, name, statuses and unit cost; the cells clip.
  - Both sort: `item list --sort compliance` (worst first by regulation, then ID) and `--sort cost`.
  - The row's accesskit label names the statuses.
- **The Navigator** lists each regulation's statuses with their counts (`--counts`' `compliance`), each named `<reg> <status> (<n>)` for accesskit, since two regulations can share a status and a count. One filters Items by `compliance: REG:STATUS`, which `view.set`'s list carries (`view::List.compliance`, `view set --compliance`).
- **The Item tile.**
  - Compliance is `compliance.show` at the window's day, one block per regulation. A path below the item is shown by where it ends and how many items down (`<id>, 7 levels down`): the whole chain of IDs flooded the tile. Only items count as levels; an AML entry or representation at the end is its item's (`aml:Acme/1, 1 level down`). The section's lines wrap. Unknown children have Show (a `view.show`, as a finding's Show) when their path ends at one of this catalogue's items. Evidence has Open when it is this catalogue's document; the section reads those documents' cards to open them.
  - `compliance.show` answers at once, with no rollup, when the catalogue declares no regulation: the window asks it whenever an item opens.
  - Cost is the cost as recorded, its unit cost, and, for an item with lines, the rolled sum labelled recorded material. Nothing priced, here or below, means no Cost section.
- **The BOM tab** asks `bom.get` with `cost` and `rolled`, for the tab and the Item tile's rolled sum alike (`keys_of("item")` names `bom` too, asked once). It shows Unit cost and Extended columns after the unit (a line's hover text holds both whole), and a sum row per currency named `Sum <currency>`, only when some line is priced, so a catalogue without costs looks as it did.
- **The day.** The window asks `compliance.show` and `check` with `as_of` today (UTC), and asks again, for tiles drawn, when the day changes. Tests fix it with `Window::set_today`.
- **Findings** show the new codes unchanged: they name their item, so Show selects it.
- **Tests.** `core` unit tests (rows, counts, the day, standings, card and BOM costs, colours). `tests/window.rs`: the Compliance navigator's filter, a compliance finding's Show, the BOM's sum row, on `ryuplm::testing::compliance_costs`. `tests/window.rs` also clicks the Item tile's Show and sees an evidence Open enabled once its card is read. `tests/snapshot.rs`: the `compliance-*` pair at 2026-06-15, and every control named on that catalogue too. The snapshots open the window as `person` (`App::open_as`), never the login name of whoever wrote them.

## ECOs in the window (decided in ryuplm 4.D, design 1027)

- **Two tiles.** The existing Changes tab is the working diff, which agents name as the view tab `changes`. So ECOs have an **ECOs** tab at the bottom (`ecos`, a view tab, after Changes) and an **ECO** tile on the right, tabbed beside Item. Opening an ECO brings the ECO tile forward (`Window::eco_front`); a saved layout without it gets it beside Item. The View menu toggles both (`view.tile_ecos`, `view.tile_eco`).
- **Readers.** `ecos` (`eco.list`, read by the Navigator and the tab), `coverage` (`eco.check`), `eco_card` (`eco.show`), `impact` (`eco.impact`), `history` (`item.history`, the Item tile). The ECO tile's answers are dropped when they are about an ECO no longer open, as the item's are.
- **The Navigator** counts Open, Implemented and Resolved (rejected and cancelled) ECOs, each named `<Group> ECOs (<n>)`, and only when there is an ECO. Choosing one filters the ECOs tab and brings it forward.
- **The ECOs tab** sorts client-side by number, priority (critical first) and state. Its Type and Approval columns are drawn only when some ECO has a type or an approval. Its rows clip and so carry the title and approval in hover text and accesskit names. Empty, it shows `eco create` and, with something uncovered, `eco affect … --uncovered`, each with Copy.
- **The ECO tile** shows:
  - the fields;
  - affected parts with dispositions, effectivity, row overrides and notes, and `Show <number name>` for this catalogue's items;
  - coverage (what it covers, its `eco.check` findings);
  - where used, with `Show <parent>` when the parent is in this catalogue;
  - supporting documents with `Open <number> (supporting)`, enabled once their cards are read;
  - what it closes, its approval and where it arrived.
  Each section is drawn only when it has something.
- **History** in the Item tile: `item.history`'s implemented ECOs newest first, with the day they arrived (ryuplm's `Arrival.date`) and the item's own labels made official, then the open ones, each with `Show <ECO number>`.
- **Live targets.** `eco/<id>` and `eco/<id>/affected/<part>` select, highlight and show. A show opens the ECO at the ECOs tab (`View.eco`), and the window sends and adopts `eco` as it does `item`. ECO rows are marked like item rows (`marks::mark_eco`). A finding with `details.eco` shows the ECO or its entry; `eco_uncovered` shows its item.
- **Tests.** `core` unit tests (`ecos`: rows, groups, sorts, the card, coverage, impact, history; `lists`: ECO findings; `window`: readers; `marks`: ECO rows). `tests/window.rs`: the ECOs tab and the Navigator's filter, a row picked and read by an agent, an affected item's and a parent's Show, an agent's show of an ECO adopted, an uncovered change's Show and the item's History with its Show, an ECO finding's Show, a supporting document opened. `tests/snapshot.rs`: the `ecos-*` pair, and every control named on `ryuplm::testing::ecos`. Every earlier pair moved by the right tile's ECO tab title. The tests' process clears `USER`, `USERNAME` and `LOGNAME`, so no login name reaches a daemon.

## About (decided in ryueda 19.B)

- **Help › About ryuplm** (`help.about`, `core::help`) is `ryu_app::about`'s window: ryuplm's version, commit, target, protocol and output schema, the daemon's build when it differs, the catalogue and the preferences folder, links to the docs and the release notes, and Copy. Its links open through `App::opener` (`ryu_app::links`, #1967); `RYUPLM_BROWSER` names the program. The participant palette re-picked for colour-blind eyes (#921) moved `ecos-light` and `ecos-dark`.


## Colours, band and buttons (decided in ryucad 59.A, design 1835)

- The window takes `ryu-app`'s band, tabs and buttons: see ryucad-app.md's section of the same name. The band shows `App::open_name` (the catalogue's folder), which the title begins with.
- The People strip has a panel of its own under the band. No button here is a group's main one yet.
