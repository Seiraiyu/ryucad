//! The schematic corpus: each circuit entered by its script (symbols,
//! library components and connectivity, by command), laid out from
//! nothing, every hard rule held on every sheet, the same layout on one
//! thread and eight, and each circuit's sheets rendered into
//! `target/ryueda-look` for people to look at; scripted edits changing
//! only what they name, and scripted branches merging their layouts.

#[path = "support/breakout.rs"]
mod breakout;
#[path = "support/breakout_sim.rs"]
mod breakout_sim;
#[path = "support/buck.rs"]
mod buck;
#[path = "support/buck_board.rs"]
mod buck_board;
#[path = "support/buck_bodies.rs"]
mod buck_bodies;
#[path = "support/buck_parts.rs"]
mod buck_parts;
#[path = "support/draw.rs"]
mod draw;
#[path = "support/ethernet.rs"]
mod ethernet;
#[path = "support/frontend.rs"]
mod frontend;
#[path = "support/gitrepo.rs"]
mod gitrepo;
#[path = "support/review_round.rs"]
mod review_round;
#[path = "support/rp2040.rs"]
mod rp2040;
#[path = "support/rp2040_board.rs"]
mod rp2040_board;
#[path = "support/rp2040_parts.rs"]
mod rp2040_parts;
#[path = "support/usb_si.rs"]
mod usb_si;

use serde_json::Value;
use std::collections::BTreeSet;
use std::path::Path;

/// `ryueda` in `dir` with nothing of this machine's: no repository above
/// it (#1004), the preferences and the parts cache in `beside`'s `config`
/// and `cache` (no catalogue this machine holds reaches the manifest or a
/// score: `sch_part_sourcing` reads the cache), no person's distributor
/// keys and no KiCad (a scenario sets its own).
fn hermetic(dir: &Path, beside: &Path) -> std::process::Command {
    use assert_cmd::cargo::CommandCargoExt;
    let mut cmd = std::process::Command::cargo_bin("ryueda").unwrap();
    cmd.env("GIT_CEILING_DIRECTORIES", std::env::temp_dir());
    cmd.current_dir(dir)
        .env("RYUEDA_CONFIG_DIR", beside.join("config"))
        .env("RYUEDA_CACHE_DIR", beside.join("cache"));
    for v in ryueda_parts::distributor::env_vars() {
        cmd.env_remove(v);
    }
    for v in ryueda_parts::kicad::env_vars() {
        cmd.env_remove(v);
    }
    cmd.env(ryueda_parts::kicad::INSTALLS_VAR, "");
    cmd
}

/// The review of #1929: every way the corpus runs ryueda names its own
/// parts cache, so the correctness manifest and the scores never read
/// the machine's.
#[test]
fn the_corpus_reads_no_parts_cache_of_this_machines() {
    let dir = tempfile::tempdir().unwrap();
    let cmd = hermetic(dir.path(), dir.path());
    let envs: Vec<(String, Option<String>)> = cmd
        .get_envs()
        .map(|(k, v)| {
            (
                k.to_string_lossy().into_owned(),
                v.map(|v| v.to_string_lossy().into_owned()),
            )
        })
        .collect();
    let cache = envs
        .iter()
        .find(|(k, _)| k == "RYUEDA_CACHE_DIR")
        .and_then(|(_, v)| v.clone());
    assert_eq!(
        cache.as_deref(),
        Some(dir.path().join("cache").to_str().unwrap()),
        "{envs:?}"
    );
}

/// `ryueda` in `dir`, in process, its IDs a fixed sequence.
fn ryueda(dir: &Path, threads: usize, args: &[&str]) -> Value {
    let mut cmd = hermetic(dir, &dir.join(".."));
    cmd.env("RYUEDA_NO_DAEMON", "1")
        .env("RYUEDA_ID_SEED", "corpus")
        .env("RAYON_NUM_THREADS", threads.to_string());
    let out = cmd.args(args).output().unwrap();
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["ok"], true, "{args:?}: {v}");
    v["result"].clone()
}

/// A project holding a circuit, entered by its script.
fn circuit(dir: &Path, name: &str) -> std::path::PathBuf {
    let board = dir.join(name);
    std::fs::create_dir_all(&board).unwrap();
    ryueda(&board, 1, &["init"]);
    let script = match name {
        "breakout" => {
            for (path, text) in breakout::footprints() {
                let at = board.join(path);
                std::fs::create_dir_all(at.parent().unwrap()).unwrap();
                std::fs::write(at, text).unwrap();
            }
            breakout::script()
        }
        "buck" => buck::script(),
        "frontend" => frontend::script(),
        "ethernet" => ethernet::script(),
        _ => rp2040::script(),
    };
    for args in script {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        ryueda(&board, 1, &args);
    }
    board
}

/// Every finding of a circuit's blocks, the circuit entered by its script
/// and then every block laid out again from nothing with no instructions,
/// as round projects are (each finding with its `block`).
fn fresh(dir: &Path, name: &str) -> (std::path::PathBuf, Vec<Value>) {
    let board = circuit(dir, name);
    let p = ryueda::project::Project::load(&board).unwrap();
    for b in p.conn.blocks.values() {
        ryueda(&board, 1, &["layout", "--relayout", b.id.as_str()]);
    }
    let d = ryueda(&board, 1, &["describe"]);
    let mut out = Vec::new();
    for b in d["blocks"].as_array().unwrap() {
        for s in b["sheets"].as_array().unwrap() {
            for f in s["findings"].as_array().unwrap() {
                let mut f = f.clone();
                f["block"] = b["block_id"].clone();
                out.push(f);
            }
        }
    }
    (board, out)
}

/// The findings of one code.
fn coded<'a>(found: &'a [Value], code: &str) -> Vec<&'a Value> {
    found.iter().filter(|f| f["code"] == code).collect()
}

/// Laid out from nothing, the corpus is drawn as the lint teaches:
/// recognised circuits in their standard shapes (requirement 54), banks in
/// rows (55), local circuits wired (56). Release only (one to two minutes
/// in a debug build on a fast machine): its own step in full.yml.
#[test]
#[cfg_attr(debug_assertions, ignore)]
fn the_corpus_from_nothing_draws_what_the_lint_teaches() {
    let dir = tempfile::tempdir().unwrap();
    let built: Vec<(&str, std::path::PathBuf, Vec<Value>)> =
        ["breakout", "rp2040", "buck", "frontend", "ethernet"]
            .into_iter()
            .map(|name| {
                let (board, found) = fresh(dir.path(), name);
                (name, board, found)
            })
            .collect();
    // Every hard rule on every sheet, each block laid out again over its
    // own layout unchanged; each block's sheets and scores printed (the
    // numbers round 1's report starts from).
    let look = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/ryueda-look");
    std::fs::create_dir_all(&look).unwrap();
    for (name, board, _) in &built {
        let p = ryueda::project::Project::load(board).unwrap();
        for b in p.conn.blocks.values() {
            // Each sheet dark too, for the visual review (plan 2.E).
            let out = look.join(format!("{name}.{}.dark.svg", b.id));
            ryueda(
                board,
                1,
                &[
                    "render",
                    "--block",
                    b.id.as_str(),
                    "--theme",
                    "dark",
                    "--out",
                    out.to_str().unwrap(),
                ],
            );
            let out = look.join(format!("{name}.{}.light.svg", b.id));
            ryueda(
                board,
                1,
                &[
                    "render",
                    "--block",
                    b.id.as_str(),
                    "--out",
                    out.to_str().unwrap(),
                ],
            );
            let laid = ryueda::schem::lay(&p, b, None, &[], ryusch::input::Relayout::None).unwrap();
            assert!(
                !laid.stale && laid.invalid.is_none(),
                "{name}/{}: stale {} invalid {:?}",
                b.id,
                laid.stale,
                laid.invalid
            );
            let broken = ryusch::rules::check(&laid.built.input, &laid.outcome.layout);
            assert!(broken.is_empty(), "{name}/{}: {broken:#?}", b.id);
            let (_, scores) = ryusch::lint::lint(&laid.built.input, &laid.outcome);
            // Findings an agent can act on (round 1's F20): the bypass
            // capacitor where its idiom put it isn't out of line, and the
            // jumper joined to EN's pull-down isn't far from its idiom.
            let refused = [
                ("breakout", "sch_out_of_line", "c1"),
                ("breakout", "sch_out_of_line", "u1"),
                ("buck", "sch_idiom_missed", "j5"),
            ];
            for f in ryusch::lint::lint(&laid.built.input, &laid.outcome).0 {
                assert!(
                    !refused
                        .iter()
                        .any(|(n, c, r)| n == name && *c == f.code && f.refs[0] == *r),
                    "{name}/{}: {}",
                    b.id,
                    f.message
                );
            }
            eprintln!(
                "from nothing {name}/{}: {:?}",
                b.id,
                scores
                    .iter()
                    .map(|s| (&s.sheet, s.score))
                    .collect::<Vec<_>>()
            );
            // Plan 3.A: a region of one part with no title (one no
            // function, connector or IC names) shares no signal net with
            // another region on its sheet: else it would have joined it.
            let input = &laid.built.input;
            let signal = |k: &str| -> BTreeSet<usize> {
                input.part(k).map_or_else(BTreeSet::new, |p| {
                    input.parts[p]
                        .pins
                        .iter()
                        .flat_map(|x| x.nets())
                        .filter(|n| input.nets[*n].kind == ryusch::input::NetKind::Signal)
                        .collect()
                })
            };
            let regions = &laid.outcome.layout.regions;
            eprintln!("regions {name}/{}: {}", b.id, regions.len());
            for (id, g) in regions {
                if g.parts.len() != 1 || !g.title.is_empty() || g.named {
                    continue;
                }
                let mine = signal(&g.parts[0]);
                let shares = regions.iter().any(|(j, h)| {
                    j != id
                        && h.sheet == g.sheet
                        && h.parts.iter().any(|k| !signal(k).is_disjoint(&mine))
                });
                assert!(
                    !shares,
                    "{name}/{}: region {id} ({}) stands alone though it shares a net",
                    b.id, g.parts[0]
                );
            }
            // Plan 2.A: each sheet's paper, extent and fill.
            let l = &laid.outcome.layout;
            for (sid, sh) in &l.sheets {
                let paper = laid
                    .built
                    .input
                    .paper_of(sh)
                    .map_or("?".to_owned(), |p| p.size.clone());
                eprintln!(
                    "paper {name}/{}/{sid}: {paper}, extent {}, fill {}, {} regions",
                    b.id,
                    ryusch::lint::extent(&laid.built.input, l, sid),
                    ryusch::lint::fill(&laid.built.input, l, sid),
                    l.regions.values().filter(|r| &r.sheet == sid).count()
                );
            }
            // Each block's sheets at least its threshold.
            let least = THRESHOLDS
                .iter()
                .find(|(c, k, _)| *c == *name && *k == b.id.as_str())
                .map(|(_, _, t)| *t)
                .unwrap_or_else(|| panic!("{name}/{}: no threshold", b.id));
            for s in &scores {
                assert!(
                    i64::from(s.score) >= least,
                    "{name}/{}: sheet {} scores {}, under its threshold {least}",
                    b.id,
                    s.sheet,
                    s.score
                );
            }
            // No sheet at 0 (#429 closed by plan 2.B's banks).
            for s in &scores {
                assert!(s.score > 0, "{name}/{}: sheet {} scores 0", b.id, s.sheet);
            }
            // The RP2040 board's QSPI data lines: one bus between the
            // RP2040 and its flash (plan 2.C), its entries at both.
            if *name == "rp2040" && b.id.as_str() == "mitayi" {
                let drawn: Vec<_> = l.buses.values().flat_map(|by| by.values()).collect();
                let entries: usize = drawn.iter().map(|d| d.entries.len()).sum();
                assert_eq!(
                    entries, 8,
                    "QSPI_SD drawn as a bus, four members at two ends: {:?}",
                    laid.outcome.notes
                );
                assert!(
                    drawn
                        .iter()
                        .flat_map(|d| &d.entries)
                        .any(|e| e.on.starts_with("u1/"))
                );
            }
        }
    }
    let all: Vec<(&str, Vec<Value>)> = built.into_iter().map(|(n, _, f)| (n, f)).collect();
    let of = |name: &str| &all.iter().find(|(n, _)| *n == name).unwrap().1;
    // Recognised circuits in their standard shapes: the buck's power stage
    // and input (EN taken off before the bypass capacitors), the front
    // end's op-amp stages, wired.
    for (name, found) in &all {
        assert!(
            coded(found, "sch_topology").is_empty(),
            "{name}: {:#?}",
            coded(found, "sch_topology")
        );
    }
    // Plan 3.A: each of the front end's op-amp stages drawn round its own
    // amplifier, the template's supplies on it: its feedback, input,
    // divider and pull-down within the idiom's reach (a stage drawn off its
    // amplifier is a failure to fix, not a threshold).
    assert!(
        coded(of("frontend"), "sch_idiom_missed").is_empty(),
        "{:#?}",
        coded(of("frontend"), "sch_idiom_missed")
    );
    assert!(
        !coded(of("buck"), "sch_jog").iter().any(|f| f["refs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r == "buck_en")),
        "BUCK-EN jogs"
    );
    // Plan 2.A: every function in one region. Plan 3.A: from nothing every
    // sheet is on its fitted paper, so a sch_paper_fit is only the fill
    // target's gathering, and carries a fix that holds.
    for (name, found) in &all {
        assert!(
            coded(found, "sch_function_split").is_empty(),
            "{name}: {:#?}",
            coded(found, "sch_function_split")
        );
        for f in coded(found, "sch_paper_fit") {
            eprintln!(
                "paper fit {name}/{}: {} (fill {})",
                f["block"], f["message"], f["details"]["fill"]
            );
            assert!(
                f["fixes"].as_array().is_some_and(|x| !x.is_empty()) && f["fixes_checked"] != false,
                "{name}: {f}"
            );
        }
    }
    // Banks in rows, on every circuit.
    for (name, found) in &all {
        assert!(
            coded(found, "sch_bank_not_in_row").is_empty(),
            "{name}: {:#?}",
            coded(found, "sch_bank_not_in_row")
        );
    }
    // Placement across clusters (work item 4530): at most 10 floating
    // parts over the corpus from nothing, design 348's bar (16 after plan
    // 1.D, 25 allowed from 2.A to 2.F, 13 on main before plan 2.G: stacks
    // judged though only labels can draw them, clamps beside a stack's
    // outputs).
    for (name, found) in &all {
        eprintln!("{name}: {} floating", coded(found, "sch_floating").len());
        for f in coded(found, "sch_floating") {
            eprintln!("  {}", f["message"]);
        }
    }
    let floating: usize = all
        .iter()
        .map(|(_, f)| coded(f, "sch_floating").len())
        .sum();
    assert!(floating <= 10, "{floating} parts float");
    // Design 236's quality bar: each circuit's crossings at most 1.5 times
    // its reference's within the cut (the manifest's `crossings`).
    let mut over = Vec::new();
    for (name, found) in &all {
        let ours: u64 = coded(found, "sch_crossings")
            .iter()
            .map(|f| f["details"]["crossings"].as_u64().unwrap_or(1))
            .sum();
        let theirs = reference_crossings(name);
        // 1.5 times the reference's, and at least one crossing allowed
        // where the reference has none (a reference of 0 would make any
        // crossing a failure; design 236's bar is a ratio).
        let bar = (theirs * 3).div_ceil(2).max(1);
        eprintln!("{name}: {ours} crossings, the reference {theirs}, bar {bar}");
        if ours > bar {
            over.push(format!(
                "{name}: {ours} crossings against {theirs} in the reference"
            ));
        }
    }
    assert!(over.is_empty(), "{over:#?}");
}

/// Design 348's bar: each corpus circuit laid out from nothing, regions
/// and paper fit included, under 2 s on one thread (the median of three,
/// each block in process; with `RYUEDA_BARS=1` as it is, else ten times
/// looser on a shared runner). Plan 2.B measured the RP2040's `mitayi` at
/// 2.2 to 2.5 s on cox-worker-1 (Intel Xeon E5-2650); plan 2.G at 323 ms
/// on cox-worker-2 (AMD Ryzen 7 9700X).
#[test]
#[cfg_attr(debug_assertions, ignore)]
fn the_corpus_from_nothing_lays_out_within_its_bar() {
    use std::time::{Duration, Instant};
    let bar = if std::env::var("RYUEDA_BARS").is_ok_and(|v| v == "1") {
        Duration::from_secs(2)
    } else {
        Duration::from_secs(20)
    };
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    for name in ["breakout", "rp2040", "buck", "frontend", "ethernet"] {
        let board = circuit(dir.path(), name);
        let p = ryueda::project::Project::load(&board).unwrap();
        let mut times: Vec<Duration> = (0..3)
            .map(|_| {
                pool.install(|| {
                    let t = Instant::now();
                    for b in p.conn.blocks.values() {
                        ryueda::schem::lay(&p, b, None, &[], ryusch::input::Relayout::Block)
                            .unwrap();
                    }
                    t.elapsed()
                })
            })
            .collect();
        times.sort();
        eprintln!(
            "{name}: from nothing {:?} (median of 3, one thread)",
            times[1]
        );
        assert!(times[1] < bar, "{name}: {:?}", times[1]);
    }
}

/// Design 519's bar: the RP2040's largest sheet drawn as a scene through
/// a warm daemon in under 50 ms (500 without RYUEDA_BARS=1), the session
/// not yet keeping it; a kept one is printed beside it.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test schematic_corpus scene"
)]
fn a_scene_is_drawn_within_its_bar() {
    use std::time::{Duration, Instant};
    let bars = std::env::var("RYUEDA_BARS").is_ok_and(|v| v == "1");
    let bar = Duration::from_millis(if bars { 50 } else { 500 });
    let dir = tempfile::tempdir().unwrap();
    let board = circuit(dir.path(), "rp2040");
    ryueda(&board, 1, &["layout"]);
    // The largest sheet, by owners, found in process.
    let p = ryueda::project::Project::load(&board).unwrap();
    let scene = |ask: &ryueda::scene::Ask| -> Value {
        serde_json::from_str(&ryueda::scene::scene(&p, ask).unwrap()).unwrap()
    };
    let first = scene(&ryueda::scene::Ask::default());
    let block = first["block"].as_str().unwrap().to_owned();
    let (largest, owners) = first["sheets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            let id = s["sheet"].as_str().unwrap().to_owned();
            let v = scene(&ryueda::scene::Ask {
                block: Some(block.clone()),
                sheet: Some(id.clone()),
                ..ryueda::scene::Ask::default()
            });
            (id, v["owners"].as_array().unwrap().len())
        })
        .max_by_key(|(_, n)| *n)
        .unwrap();
    let run = dir.path().join("run");
    let through = |args: &[&str]| {
        let t = Instant::now();
        let mut cmd = hermetic(&board, dir.path());
        cmd.env("RYUEDA_RUNTIME_DIR", &run)
            .env("RYUEDA_IDLE_TIMEOUT", "60")
            .env_remove("RYUEDA_NO_DAEMON");
        let out = cmd.args(args).output().unwrap();
        let took = t.elapsed();
        let v: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(v["ok"], true, "{args:?}: {v}");
        took
    };
    // Warm: the daemon started and the project read.
    through(&["info"]);
    let args = [
        "scene",
        "--block",
        block.as_str(),
        "--sheet",
        largest.as_str(),
    ];
    let drawn = through(&args);
    let kept = through(&args);
    through(&["daemon", "stop"]);
    println!(
        "rp2040 sheet {largest} ({owners} owners) through a warm daemon: drawn in {drawn:?}, kept in {kept:?}"
    );
    assert!(drawn < bar, "{drawn:?}");
}

/// Design 236's score bars: each block's least sheet score laid out from
/// nothing, (circuit, block, threshold). Each is the score measured less
/// 5, measured on cox-worker-4 (AMD Opteron 6380, 8 threads, shared with
/// another session, load 4 to 12) on 2026-11-07 after plan 2.A's regions
/// and paper fit (scores are the same on every machine). Region frames
/// spread the drawings, so most thresholds fell from 1.D's: the RP2040's
/// first sheet from 36 to 14, the buck from 37 to 29. Plan 2.B's banks
/// (#429) took Ethernet's PHY sheet from 0 to 51 and the RP2040's first
/// sheet from 14 to 19, measured on cox-worker-1 (Intel Xeon E5-2650, 8
/// threads, shared, load 2 to 5) on 2026-11-10. Measured again after plan
/// 2.G's engine work on cox-worker-2 (AMD Ryzen 7 9700X, 8 cores, shared,
/// load 3.8 to 4.3) on 2026-11-11: the RP2040's first sheet 43, the front
/// end's amp 100 (its clamps no longer float), Ethernet's PHY sheet 63.
/// Plan 3.A's op-amp template (#758) put the supplies on each amplifier's
/// first unit: baldiff 47 to 40 (the OPA1622's enable and three supplies
/// share unit A with its stage), ivconv 78 to 82. Last measured after plan
/// 3.A on cox-worker-3 (Intel Core Ultra 5 250K Plus, 18 threads, shared,
/// load 3 to 4) on 2026-11-12: breakout 84 and 98, RP2040 43, 78 and 98,
/// buck 25 (one-part regions joined; 24 holds), front end amp 94 (three
/// untitled regions), baldiff 40, ivconv 82 (its bar rises to 77),
/// Ethernet 63 and 97.
const THRESHOLDS: &[(&str, &str, i64)] = &[
    ("breakout", "breakout", 79),
    ("breakout", "sensor", 95),
    ("rp2040", "mitayi", 38),
    // 25 measured, 27 on main. Plan 3.A's one-part leftover region
    // joining its neighbour (R7's VSNS region into the converter's) swapped
    // Misc's sch_region_untitled for r3's ("has no title"), at no cost; the
    // whole 2 points are J4's new sch_out_of_line, from the changed packing.
    ("buck", "buck", 24),
    // Plan 3.A: 94 less 5. The 6 points are design 519's
    // sch_region_untitled on three regions no idiom names (the coxswain
    // took option A, 2026-11-12); titled, it is 100 again
    // (amp_titled_scores_full).
    ("frontend", "amp", 89),
    // Plan 3.A: measured less 5 (90 and 92 laid out from nothing). Each
    // stage stands round its amplifier: the divider's top on IN+'s line in
    // one column with the input resistor, the pull-down and the divider's
    // bottom hanging from that line, the feedback a stack apart over the
    // top supply's capacitor (47 and 78 before the template).
    ("frontend", "baldiff", 85),
    ("frontend", "ivconv", 87),
    ("ethernet", "eth", 58),
    ("ethernet", "status_led", 92),
];

/// A circuit's reference's crossings within its cut, from the manifest.
fn reference_crossings(name: &str) -> u64 {
    let text = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/schematic_corpus/manifest.txt"),
    )
    .unwrap();
    let mut at = None;
    for line in text.lines() {
        if let Some(c) = line.strip_prefix("circuit ") {
            at = Some(c.trim());
        } else if at == Some(name)
            && let Some(n) = line.trim().strip_prefix("crossings ")
        {
            return n.parse().unwrap();
        }
    }
    panic!("{name}: no crossings in the manifest")
}

/// A net asked for as wires is wired once its parts are together (round
/// 1: the buck's N_R7_1 stayed two labels with R7 standing on R8, and
/// `--move "net N_R7_1 wire"` was accepted and dropped). Since 1.D R7
/// stands beside R8 from nothing and the net is wired, so a move labels
/// it first.
#[test]
fn a_net_asked_for_as_wires_is_wired() {
    let dir = tempfile::tempdir().unwrap();
    let (board, _) = fresh(dir.path(), "buck");
    ryueda(&board, 1, &["place", "buck", "--move", "net N_R7_1 label"]);
    let before = layout_of(&board, "buck");
    assert!(
        before["labels"].get("n_r7_1").is_some(),
        "labelled to start"
    );
    let out = ryueda(&board, 1, &["place", "buck", "--move", "net N_R7_1 wire"]);
    let after = layout_of(&board, "buck");
    let wired = after["labels"].get("n_r7_1").is_none() && after["routes"].get("n_r7_1").is_some();
    let noted = out["notes"]
        .as_array()
        .unwrap()
        .iter()
        .any(|n| n["code"] == "net_style_not_held");
    assert!(wired || noted, "neither wired nor said why: {out}");
    assert!(wired, "{out}");
}

/// #1586 on the RP2040: GND grouped draws a ground symbol at each group
/// of parts, wired locally; a label asked at a wired pin and one asked
/// on a sheet stand on the net's wires and hold; laid out again nothing
/// moves; releasing the net drops its labels' instructions (plan 18.B).
/// Release only (the RP2040 laid out several times).
#[test]
#[cfg_attr(debug_assertions, ignore)]
fn ground_grouped_and_labels_by_instruction_on_the_rp2040() {
    let dir = tempfile::tempdir().unwrap();
    let (board, _) = fresh(dir.path(), "rp2040");
    let before = layout_of(&board, "mitayi");
    let pins = before["labels"]["rail:gnd"].as_array().unwrap().len();
    let out = ryueda(&board, 1, &["place", "mitayi", "net GND grouped"]);
    let after = layout_of(&board, "mitayi");
    let gnd = after["labels"]["rail:gnd"].as_array().unwrap();
    let on_wires = gnd
        .iter()
        .filter(|l| l["on"].as_str().unwrap().starts_with("wire:"))
        .count();
    assert!(on_wires >= 1, "no ground symbol on a wire: {out}");
    assert!(gnd.len() < pins, "{} symbols, {pins} before", gnd.len());
    assert!(after["routes"].get("rail:gnd").is_some());
    assert_eq!(
        after["placed"], before["placed"],
        "grouping GND moved parts"
    );
    // A label at a pin, and one on a sheet.
    let sheet = after["sheets"]
        .as_object()
        .unwrap()
        .keys()
        .next()
        .unwrap()
        .clone();
    let out = ryueda(
        &board,
        1,
        &[
            "place",
            "mitayi",
            "label GND at U3.GND",
            &format!("label QSPI_SS in {sheet}"),
        ],
    );
    assert!(
        out["notes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|n| n["code"] != "label_unplaced"),
        "{out}"
    );
    let instructions = out["instructions"].as_array().unwrap();
    assert!(
        instructions.iter().all(|i| i["holds"] != false),
        "{instructions:?}"
    );
    // Laid out again: the same file, at format 6.
    let path = board.join("blocks/mitayi/layout.json");
    let text = std::fs::read(&path).unwrap();
    ryueda(&board, 1, &["layout", "--block", "mitayi"]);
    assert_eq!(std::fs::read(&path).unwrap(), text);
    let file: Value = serde_json::from_slice(&text).unwrap();
    assert_eq!(file["format"], 6);
    // Released, the net's label instruction goes.
    ryueda(&board, 1, &["place", "mitayi", "release net:QSPI_SS"]);
    let l = layout_of(&board, "mitayi");
    let left: Vec<&Value> = l["instructions"]
        .as_object()
        .unwrap()
        .values()
        .filter(|i| i["op"] == "label" && i["net"] != "rail:gnd")
        .collect();
    assert!(left.is_empty(), "{left:?}");
}

/// #1586's names: a schematic net and a rail taken by name, in any case,
/// and a net laid out by its name (plan 18.B). Board commands are
/// `cli.rs`'s `board_commands_take_nets_by_name`.
#[test]
fn nets_are_named_by_name_in_every_command() {
    let dir = tempfile::tempdir().unwrap();
    let board = circuit(dir.path(), "breakout");
    ryueda(&board, 1, &["tag", "rail:GND", "--add", "power"]);
    ryueda(
        &board,
        1,
        &["tag", "SDA", "--block", "breakout", "--add", "bus"],
    );
    ryueda(
        &board,
        1,
        &["tag", "sda", "--block", "breakout", "--remove", "bus"],
    );
    let out = ryueda(
        &board,
        1,
        &["place", "breakout", "--dry-run", "net SDA label"],
    );
    assert!(
        out["instructions"][0]["holds"] != false,
        "{}",
        out["instructions"]
    );
}

/// Plan 3.A: titling the front end's three untitled regions gives back
/// exactly design 519's sch_region_untitled points, so that fall is the
/// titles alone, not a worse drawing. Since ryueda 18.B's readable IDs
/// order its nets by name, IV_L_N's wires jog once (`sch_jog`, 2 points).
/// Since ryueda 18.E the built-in `sch_name_convention` counts too: the
/// rails +5VA and -5VA and the two `_N` nets aren't in the standard's
/// form (4 findings, 8 points). So 84 untitled, 90 titled, and the jog
/// and those four the only findings left. Release only.
#[test]
#[cfg_attr(debug_assertions, ignore)]
fn amp_titled_scores_full() {
    let dir = tempfile::tempdir().unwrap();
    let (board, _) = fresh(dir.path(), "frontend");
    let d = ryueda(&board, 1, &["describe", "--block", "amp"]);
    let sheet = &d["blocks"][0]["sheets"][0];
    assert_eq!(sheet["score"], 84, "{}", sheet["findings"]);
    let untitled: Vec<String> = sheet["regions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|g| g["title"] == "")
        .map(|g| g["id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(untitled.len(), 3, "{sheet}");
    let titles: Vec<String> = untitled
        .iter()
        .map(|id| format!("region {id} title \"Output clamps {id}\""))
        .collect();
    let mut args = vec!["place", "amp"];
    args.extend(titles.iter().map(String::as_str));
    ryueda(&board, 1, &args);
    let d = ryueda(&board, 1, &["describe", "--block", "amp"]);
    let sheet = &d["blocks"][0]["sheets"][0];
    assert_eq!(sheet["score"], 90, "{}", sheet["findings"]);
    let left: Vec<&str> = sheet["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["code"].as_str().unwrap())
        .collect();
    assert_eq!(
        left,
        [
            "sch_jog",
            "sch_name_convention",
            "sch_name_convention",
            "sch_name_convention",
            "sch_name_convention"
        ],
        "{}",
        sheet["findings"]
    );
}

/// #1747's repro (ryueda 23.F): the front end's `amp`, laid out from
/// nothing, draws and lints the same with its nets' keys permuted
/// (`ryusch::testing::net_keys_permuted`), keys mapped back. Release
/// only.
#[test]
#[cfg_attr(debug_assertions, ignore)]
fn amp_with_net_ids_permuted_draws_the_same() {
    let dir = tempfile::tempdir().unwrap();
    let (board, _) = fresh(dir.path(), "frontend");
    let p = ryueda::project::Project::load(&board).unwrap();
    let b = p
        .conn
        .block(&ryueda::id::Id::parse("amp", "b").unwrap())
        .unwrap();
    let mut input = ryueda::schem::build(&p, b).unwrap().input;
    input.previous = None;
    let failed: Vec<String> = (0..4)
        .filter_map(|k| {
            ryusch::testing::permuted_draws_the_same(&input, k)
                .err()
                .map(|e| format!("permutation {k}: {e}"))
        })
        .collect();
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// `v` without its revisions, at any depth.
fn without_revisions(mut v: Value) -> Value {
    fn strip(v: &mut Value) {
        match v {
            Value::Object(o) => {
                o.remove("revision");
                o.values_mut().for_each(strip);
            }
            Value::Array(a) => a.iter_mut().for_each(strip),
            _ => {}
        }
    }
    strip(&mut v);
    v
}

/// Design 519: a dry run is the commit. On every circuit laid out from
/// nothing, the first fix of up to three findings in each block is sent
/// dry, then for real, then the block described: the three descriptions
/// are one (their revisions aside). Release only.
#[test]
#[cfg_attr(debug_assertions, ignore)]
fn a_dry_run_is_the_commit() {
    for name in ["breakout", "rp2040", "buck", "frontend", "ethernet"] {
        let dir = tempfile::tempdir().unwrap();
        let (board, found) = fresh(dir.path(), name);
        let mut tried = 0;
        for f in found
            .iter()
            .filter(|f| f["fixes"].as_array().is_some_and(|x| !x.is_empty()))
            .take(3)
        {
            let block = f["block"].as_str().unwrap();
            let fix: Vec<String> = f["fixes"][0]
                .as_array()
                .unwrap()
                .iter()
                .map(|t| t.as_str().unwrap().to_owned())
                .collect();
            let mut args: Vec<&str> = vec!["place", block];
            args.extend(fix.iter().map(String::as_str));
            let dry_args = [&args[..], &["--dry-run"]].concat();
            let dry = ryueda_envelope(&board, &dry_args);
            // A fix an earlier one made stale is refused alike both ways.
            if dry["ok"] != true {
                let done = ryueda_envelope(&board, &args);
                assert_eq!(
                    done["error"]["code"], dry["error"]["code"],
                    "{name}/{block}: {fix:?}"
                );
                continue;
            }
            let dry = without_revisions(dry["result"]["description"].clone());
            let done = without_revisions(ryueda(&board, 1, &args)["description"].clone());
            let read = without_revisions(ryueda(&board, 1, &["describe", "--block", block]));
            assert_eq!(dry, done, "{name}/{block}: {fix:?} dry vs commit");
            assert_eq!(
                done, read,
                "{name}/{block}: {fix:?} commit vs the next read"
            );
            tried += 1;
        }
        // And a batch as round 3's sessions sent: a lasting region over a
        // block's first two parts, with a move shifting the first.
        let d = ryueda(&board, 1, &["describe"]);
        let b = &d["blocks"][0];
        let block = b["block_id"].as_str().unwrap().to_owned();
        let parts: Vec<String> = b["sheets"][0]["parts"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|x| x["refdes"].as_str().filter(|r| !r.is_empty()))
            .take(2)
            .map(str::to_owned)
            .collect();
        let region = format!("region Grouped {}", parts.join(" "));
        let shift = format!("shift {} right 2", parts[0]);
        let args = [
            "place",
            block.as_str(),
            region.as_str(),
            "--move",
            shift.as_str(),
        ];
        let dry = ryueda_envelope(&board, &[&args[..], &["--dry-run"]].concat());
        if dry["ok"] == true {
            let dry = without_revisions(dry["result"]["description"].clone());
            let done = without_revisions(ryueda(&board, 1, &args)["description"].clone());
            let read = without_revisions(ryueda(&board, 1, &["describe", "--block", &block]));
            assert_eq!(dry, done, "{name}/{block}: {args:?} dry vs commit");
            assert_eq!(
                done, read,
                "{name}/{block}: {args:?} commit vs the next read"
            );
            tried += 1;
        } else {
            eprintln!(
                "{name}/{block}: {args:?} refused: {}",
                dry["error"]["message"]
            );
        }
        eprintln!("{name}: {tried} batches dry, done and read alike");
    }
}

/// `ryueda` in `dir` as `ryueda` does, its whole envelope, whether or not
/// it succeeds.
fn ryueda_envelope(dir: &Path, args: &[&str]) -> Value {
    let mut cmd = hermetic(dir, &dir.join(".."));
    cmd.env("RYUEDA_NO_DAEMON", "1")
        .env("RYUEDA_ID_SEED", "corpus")
        .env("RAYON_NUM_THREADS", "1");
    let out = cmd.args(args).output().unwrap();
    serde_json::from_slice(&out.stdout).unwrap()
}

/// `place` never writes a layout that breaks a hard rule (round 1, F11:
/// an RP2040 session's move overlapped r6 and a label, the file was then
/// laid out from nothing on the next read, and its earlier moves were
/// lost).
#[test]
fn place_refuses_a_layout_that_breaks_a_hard_rule() {
    let dir = tempfile::tempdir().unwrap();
    let (board, _) = fresh(dir.path(), "rp2040");
    ryueda(
        &board,
        1,
        &[
            "place",
            "mitayi",
            "--move",
            "sheet U2 C13 C16 C10 C5 C7 C9 JP4 D1 U3:2 C11 C14 C4 C2 C3 J7 J10 D3 R8 \"Sheet 1\"",
            "--move",
            "sheet U3:1 U3:3 Y1 C17 C18 R10 R9 SW1 C19 U1 C1 C12 C15 C6 C8 R1 R5 R6 JP6 R2 R11 SW2 \"Sheet 2\"",
            "--move",
            "sheet J1 J2 J3 J4 J5 J6 J8 J9 R3 R4 JP5 D2 R7 JP1 Connectors",
        ],
    );
    ryueda(
        &board,
        1,
        &[
            "place",
            "mitayi",
            "--move",
            "align R9 C19 SW1 column",
            "--move",
            "beside U1 U3:3 below",
        ],
    );
    let file = board.join("blocks/mitayi/layout.json");
    let before = std::fs::read(&file).unwrap();
    // A move the engine still can't fit: it overlaps a label. (Plan 1.D's
    // engine fits the moves this test first used, plan 2.A's regions the
    // next; the first of these a dry run refuses is the one.)
    // (Plan 2.C's engine fits those six too: of every pair of a few
    // parts beside each other, every way, this one it can't.)
    let candidates = [
        "beside U3:1 U3:3 above",
        "beside U3:1 U3:3 left",
        "beside U3:2 U3:3 above",
        "beside U1 U3:1 right",
        "beside J8 U3:1 right",
        "beside U3:1 U1 below",
        "beside SW1 U3:1 right",
        // Plan 2.E's title band leaves the sheet 20 mm shorter, and the
        // engine fits every move above; found by search over pairs of
        // these parts, every way.
        "beside U3:1 U3:2 left",
    ];
    let refused = candidates
        .iter()
        .find(|m| {
            let v = ryueda_envelope(&board, &["place", "mitayi", "--move", m, "--dry-run"]);
            v["error"]["code"] == "layout_rule"
                && v["error"]["message"].as_str().unwrap().contains("overlap")
        })
        .expect("some move the engine can't fit");
    for dry in [true, false] {
        let mut args = vec!["place", "mitayi", "--move", refused];
        if dry {
            args.push("--dry-run");
        }
        let v = ryueda_envelope(&board, &args);
        assert_eq!(v["error"]["code"], "layout_rule", "dry {dry}: {v}");
        assert!(
            v["error"]["message"].as_str().unwrap().contains("overlap"),
            "{v}"
        );
    }
    assert_eq!(std::fs::read(&file).unwrap(), before, "nothing written");
}

/// Releasing an instruction lays out again what it placed (round 1, F10:
/// the parts stayed where the released instruction had put them, and
/// getting back took four undos).
#[test]
fn a_release_lays_out_again_what_it_placed() {
    let dir = tempfile::tempdir().unwrap();
    let (board, _) = fresh(dir.path(), "breakout");
    let before = layout_of(&board, "breakout")["placed"].clone();
    let start = before["r1"].clone();
    ryueda(&board, 1, &["place", "breakout", "beside R1 J1 below"]);
    let held = layout_of(&board, "breakout")["placed"]["r1"].clone();
    assert_ne!(held, start, "the instruction moves R1");
    let out = ryueda(&board, 1, &["place", "breakout", "release R1"]);
    assert_eq!(out["released"], serde_json::json!(["i1"]));
    let placed = layout_of(&board, "breakout")["placed"].clone();
    let after = placed["r1"].clone();
    assert_ne!(after, held, "R1 laid out again, not left where it was put");
    // Plan 13.4: back to the layout before the instruction, up to free
    // places. Every other part is where it was before the instruction,
    // and R1, laid out again into free space near its neighbours, is on
    // its old sheet within a few grid steps of where it stood.
    let mut others = placed.as_object().unwrap().clone();
    let mut was = before.as_object().unwrap().clone();
    others.remove("r1");
    was.remove("r1");
    assert_eq!(others, was, "every other part as before the instruction");
    assert_eq!(after["sheet"], start["sheet"], "R1 on its old sheet");
    let grid = 1_270_000.0; // 50 mil
    let d = |i: usize| (after["at"][i].as_f64().unwrap() - start["at"][i].as_f64().unwrap()).abs();
    assert!(
        d(0) <= 4.0 * grid && d(1) <= 4.0 * grid,
        "R1 near where it stood: {start} then {after}"
    );
}

/// Issue #414.
/// `layout --dry-run --render` draws what laying a block out would write
/// (1.C's 13.8 left it): the same picture as rendering after the real
/// layout, its regions' frames too (plan 2.A).
#[test]
fn a_layout_dry_run_renders() {
    let dir = tempfile::tempdir().unwrap();
    let (board, _) = fresh(dir.path(), "buck");
    let before = std::fs::read(board.join("blocks/buck/layout.json")).unwrap();
    let out = ryueda(
        &board,
        1,
        &[
            "layout",
            "--relayout",
            "buck",
            "--dry-run",
            "--render",
            "dry.svg",
            "--fit",
        ],
    );
    assert_eq!(out["format"], "svg", "{out}");
    assert_eq!(
        std::fs::read(board.join("blocks/buck/layout.json")).unwrap(),
        before,
        "a dry run writes nothing"
    );
    ryueda(&board, 1, &["layout", "--relayout", "buck"]);
    ryueda(
        &board,
        1,
        &["render", "--block", "buck", "--fit", "--out", "real.svg"],
    );
    assert_eq!(
        std::fs::read(board.join("dry.svg")).unwrap(),
        std::fs::read(board.join("real.svg")).unwrap()
    );
    let dry = std::fs::read_to_string(board.join("dry.svg")).unwrap();
    assert!(
        dry.contains("stroke-dasharray"),
        "regions' frames are drawn"
    );
    // A picture is of one block: a design's layout with --render is refused.
    let v = ryueda_envelope(&board, &["layout", "--dry-run", "--render", "x.svg"]);
    assert_eq!(v["error"]["code"], "invalid_param", "{v}");
}

/// #758: the front end's amplifiers are the op-amp template's, a
/// triangle per amplifier with the supplies on the first, and its
/// library lints clean.
#[test]
fn the_front_ends_op_amps_are_the_template() {
    let dir = tempfile::tempdir().unwrap();
    let board = circuit(dir.path(), "frontend");
    for id in ["opa1612", "opa1622"] {
        let text =
            std::fs::read_to_string(board.join(format!("library/symbols/{id}.json"))).unwrap();
        let s: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(
            (&s["units"], &s["class"]),
            (&serde_json::json!(2), &serde_json::json!("opamp")),
            "{id}: {s}"
        );
        let triangles = s["graphics"]
            .as_object()
            .unwrap()
            .values()
            .filter(|g| g["type"] == "polyline" && g["points"].as_array().unwrap().len() == 4)
            .count();
        assert_eq!(triangles, 2, "{id}");
        let check = ryueda(&board, 1, &["lib", "check", "--symbol", id]);
        assert_eq!(
            check["symbols"][0]["findings"],
            serde_json::json!([]),
            "{id}: {check}"
        );
    }
}

/// #862: after C10 and TP4 are added (as the issue's round did), an idiom
/// fix the lint still offers adds no sheet, and `idiom U1 buck` puts at
/// most one new sheet in the block, never one a part, and says so. Not
/// reproduced on main since ryueda 5.D (ryueda-release 1.A: no idiom fix
/// is offered, and `idiom U1 buck` keeps the buck on its one sheet, with
/// C10 on any of the buck's nets): kept as the guard.
#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn an_idiom_suggestion_adds_no_sheets() {
    let dir = tempfile::tempdir().unwrap();
    let board = circuit(dir.path(), "buck");
    ryueda(&board, 1, &["layout"]);
    for args in [
        &["component", "add", "buck", "--of", "c_0_1uf", "--id", "c10"][..],
        &["connect", "buck/c10/1", "rail:+3V3"][..],
        &["connect", "buck/c10/2", "rail:GND"][..],
        &["component", "add", "buck", "--of", "tp_gnd", "--id", "tp4"][..],
        &["connect", "buck/tp4/1", "rail:GND"][..],
    ] {
        ryueda(&board, 1, args);
    }
    ryueda(&board, 1, &["layout"]);
    let before = layout_of(&board, "buck")["sheets"]
        .as_object()
        .unwrap()
        .len();
    let d = ryueda(&board, 1, &["describe", "--block", "buck"]);
    let fixes: Vec<Vec<String>> = d["blocks"][0]["sheets"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|s| s["findings"].as_array().cloned().unwrap_or_default())
        .flat_map(|f| f["fixes"].as_array().cloned().unwrap_or_default())
        .map(|fix| {
            fix.as_array()
                .unwrap()
                .iter()
                .map(|t| t.as_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        })
        .filter(|fix| fix.iter().any(|t| t.starts_with("idiom")))
        .collect();
    let sheets_after = |texts: &[&str]| {
        let mut args = vec!["place", "buck"];
        args.extend(texts);
        args.push("--dry-run");
        let v = ryueda(&board, 1, &args);
        let n = v["description"]["blocks"][0]["sheets"]
            .as_array()
            .unwrap_or_else(|| panic!("{v}"))
            .len();
        (n, v)
    };
    for fix in &fixes {
        let texts: Vec<&str> = fix.iter().map(String::as_str).collect();
        let (n, v) = sheets_after(&texts);
        assert_eq!(n, before, "{fix:?}: {}", v["notes"]);
    }
    let (n, v) = sheets_after(&["idiom U1 buck"]);
    assert!(
        n <= before + 1,
        "at most one new sheet, never one a part: {n} from {before}"
    );
    if n > before {
        assert!(
            v["notes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|x| x["code"] == "move_costly"),
            "{v}"
        );
    }
}

/// A move brings only the idioms anchored on the part it moves: moving one
/// op-amp unit beside the other moves no part of the other unit's stage
/// (round 1, F5: any move of U11:2 scattered baldiff).
#[test]
fn a_move_brings_only_its_own_idioms() {
    let dir = tempfile::tempdir().unwrap();
    let (board, _) = fresh(dir.path(), "frontend");
    let before = layout_of(&board, "baldiff")["placed"].clone();
    ryueda(
        &board,
        1,
        &["place", "baldiff", "--move", "beside U11:2 U11:1 right"],
    );
    let after = layout_of(&board, "baldiff")["placed"].clone();
    // U11:2 and what its idioms anchor on it (its stage, its divider and
    // the capacitor on its input).
    let d = ryueda(&board, 1, &["describe", "--block", "baldiff"]);
    let mut mine: Vec<String> = vec!["u11:2".into()];
    for i in d["blocks"][0]["idioms"].as_array().unwrap() {
        if i["serves"].as_str().unwrap().starts_with("u11:2/") {
            mine.extend(
                i["parts"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|p| p.as_str().unwrap().to_owned()),
            );
        }
    }
    // And the port flag standing on its output's line (in its row): since
    // plan 3.A the move is judged by the reach, so U11:2 does move, and
    // its own port goes with it.
    for sheet in d["blocks"][0]["sheets"].as_array().unwrap() {
        for part in sheet["parts"].as_array().unwrap() {
            if part["part"] == "u11:2" {
                for k in part["row"].as_array().into_iter().flatten() {
                    if k.as_str().unwrap().starts_with("port:") {
                        mine.push(k.as_str().unwrap().to_owned());
                    }
                }
            }
        }
    }
    assert_ne!(
        layout_of(&board, "baldiff")["placed"]["u11:2"],
        before["u11:2"],
        "U11:2 moved beside U11:1"
    );
    for (k, x) in before.as_object().unwrap() {
        if mine.contains(k) {
            continue;
        }
        assert_eq!(&after[k], x, "{k} moved");
    }
}

/// Pins line up and parts are nudged (round 1, F3): `align J1.3
/// Sensor.SCL row` reads, holds and writes back by the pin's name, its
/// layout file at format 2 (a 1.C build refuses it, rather than reading a
/// pin as a part that isn't there); `shift` is a move, held where it puts
/// a part, refused as a lasting instruction or where it overlaps.
#[test]
fn pins_line_up_and_parts_shift() {
    let dir = tempfile::tempdir().unwrap();
    let (board, _) = fresh(dir.path(), "breakout");
    let file = board.join("blocks/breakout/layout.json");
    // With regions and fitted papers every layout is format 3 (plan 2.A);
    // the format its instructions alone would need is the file's less
    // those.
    let format = |f: &Path| -> u64 {
        let mut l = ryueda::schem::read_layout(&std::fs::read(f).unwrap(), "layout.json").unwrap();
        assert_eq!(l.format(), 3, "regions and fitted papers are format 3");
        l.regions.clear();
        // What a lasting instruction moved stood (plan 2.B): format 3 too.
        l.before.clear();
        for sheet in l.sheets.values_mut() {
            sheet.size = None;
        }
        l.format()
    };
    assert_eq!(format(&file), 1);
    let out = ryueda(
        &board,
        1,
        &["place", "breakout", "align J1.3 Sensor.SCL row"],
    );
    let ins = &out["instructions"][0];
    assert_eq!(ins["text"], "align J1.3 instance:s1.SCL row", "{ins}");
    assert_eq!(ins["holds"], true, "{ins}");
    assert_eq!(format(&file), 2, "a pin-level align is layout format 2");
    // The text it writes back reads as the same instruction.
    let again = ryueda(
        &board,
        1,
        &["place", "breakout", "align J1.3 instance:s1.SCL row"],
    );
    assert_eq!(again["added"], serde_json::json!([]), "{again}");
    // Released, the file goes back to format 1.
    ryueda(&board, 1, &["place", "breakout", "release i1"]);
    assert_eq!(format(&file), 1);
    // A shift is a move, held where it puts the part.
    let before = layout_of(&board, "breakout")["placed"]["r1"].clone();
    ryueda(&board, 1, &["place", "breakout", "--move", "shift R1 up 2"]);
    let after = layout_of(&board, "breakout")["placed"]["r1"].clone();
    let grid = 1_270_000;
    assert_eq!(after["at"][0], before["at"][0]);
    assert_eq!(
        after["at"][1].as_i64().unwrap(),
        before["at"][1].as_i64().unwrap() + 2 * grid
    );
    assert_eq!(after["held"], true);
    let v = ryueda_envelope(&board, &["place", "breakout", "shift R1 up 2"]);
    assert_eq!(v["error"]["code"], "invalid_param", "{v}");
    // A shift that leaves a hard rule broken is refused (one whose part
    // the crowded pass can place again holds): the first of these refused.
    let refused = [
        "shift C2 left 10",
        "shift C2 right 25",
        "shift U2 right 10",
        "shift J1 left 10",
        "shift R1 left 5",
        "shift U2 up 20",
    ]
    .iter()
    .any(|m| {
        let v = ryueda_envelope(&board, &["place", "breakout", "--move", m]);
        v["error"]["code"] == "layout_rule"
    });
    assert!(refused, "some shift breaks a hard rule and is refused");
}

/// Findings carry fixes in the agent's names: each circuit laid out from
/// nothing, each finding's first fix sent alone as a dry run, and the
/// share of fixes that remove their finding printed per rule (the lint's
/// evidence, plan 1.D's Task 18). Every fix offered and checked works
/// (plan 2.B: they are tried before they are offered). Release only (a
/// dry run per finding).
#[test]
#[cfg_attr(debug_assertions, ignore = "a dry run per finding: release only")]
fn the_corpus_from_nothing_findings_carry_fixes() {
    let dir = tempfile::tempdir().unwrap();
    let mut tally: std::collections::BTreeMap<String, (usize, usize)> = Default::default();
    for name in ["breakout", "rp2040", "buck", "frontend", "ethernet"] {
        let (board, found) = fresh(dir.path(), name);
        for f in &found {
            let Some(first) = f["fixes"].as_array().and_then(|a| a.first()) else {
                continue;
            };
            let code = f["code"].as_str().unwrap().to_owned();
            let block = f["block"].as_str().unwrap();
            let mut args = vec!["place", block, "--dry-run"];
            let texts: Vec<&str> = first
                .as_array()
                .unwrap()
                .iter()
                .map(|t| t.as_str().unwrap())
                .collect();
            args.extend(texts.iter().copied());
            let v = ryueda_envelope(&board, &args);
            let gone = v["ok"] == true
                && !v["result"]["description"]["blocks"][0]["sheets"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .flat_map(|s| s["findings"].as_array().unwrap().iter())
                    .any(|g| g["code"] == f["code"] && g["refs"] == f["refs"]);
            let e = tally.entry(code.clone()).or_default();
            e.0 += 1;
            e.1 += usize::from(gone);
            // Plan 2.B: every fix offered was tried by a dry run first,
            // so every one checked works.
            if f["fixes_checked"] != false {
                assert!(gone, "{name}: {texts:?} left {f}: {v}");
                // Plan 3.A: and it lowers the block's points, every sheet
                // and every rule.
                let points = |d: &Value| -> i64 {
                    d["blocks"][0]["sheets"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .flat_map(|s| s["findings"].as_array().unwrap().iter())
                        .map(|g| g["points"].as_i64().unwrap())
                        .sum()
                };
                let before = points(&ryueda(&board, 1, &["describe", "--block", block]));
                let after = points(&v["result"]["description"]);
                assert!(
                    after < before,
                    "{name}/{block}: fix {texts:?} costs: {before} -> {after} points"
                );
            }
        }
    }
    for (code, (sent, worked)) in &tally {
        eprintln!("fixes {code}: {worked} of {sent} remove their finding");
    }
    assert!(!tally.is_empty(), "no finding carried a fix");
}

/// A preference tried without writing: each laid-out block's sheets'
/// scores before and after, and the findings that come and go, each
/// saying which preference drove it.
#[test]
fn a_preference_is_tried_without_writing() {
    let dir = tempfile::tempdir().unwrap();
    let (board, _) = fresh(dir.path(), "buck");
    let out = ryueda(
        &board,
        1,
        &[
            "lint",
            "configure",
            "--prefer",
            "resistor=iec",
            "--weight",
            "sch_floating=0",
            "--dry-run",
        ],
    );
    assert!(
        !board.join("lint.json").exists(),
        "a dry run writes nothing"
    );
    assert_eq!(out["dry_run"], true, "{out}");
    let sheet = &out["blocks"][0]["sheets"][0];
    assert!(
        sheet["after"]["score"].as_i64() != sheet["before"]["score"].as_i64(),
        "{out}"
    );
    // The resistors' drawing is judged once, in the library (sym_shape).
    let came: Vec<&Value> = out["symbols"]["came"].as_array().unwrap().iter().collect();
    assert!(
        came.iter().any(|f| f["code"] == "sym_shape"
            && f["message"]
                .as_str()
                .unwrap()
                .contains("prefer.resistor = iec")),
        "{out}"
    );
    assert!(sheet["went"].as_array().is_some(), "{out}");
}

/// `holds` is what the drawing shows, with the reason when it isn't, and
/// what changed nothing says so (round 1, F1 and F2: `beside R7 R8 above`
/// held with the parts 175 mm apart, and moves that did nothing said
/// nothing).
#[test]
fn holds_is_what_the_drawing_shows() {
    let dir = tempfile::tempdir().unwrap();
    let (board, _) = fresh(dir.path(), "buck");
    // R22 stands far from R9 in the buck laid out from nothing. Round 1
    // (F1) saw beside held with the parts 175 mm apart, then 2.G reported
    // it not held while the engine, judging the side alone, moved nothing.
    // Since plan 3.A the engine judges as the report does: it brings R22
    // within the reach below R9, and the report says held.
    let out = ryueda(
        &board,
        1,
        &["place", "buck", "--dry-run", "beside R22 R9 below"],
    );
    let ins = &out["instructions"][0];
    assert_eq!(
        (&ins["holds"], &ins["state"]),
        (&serde_json::json!(true), &serde_json::json!("held")),
        "{ins}"
    );
    assert!(ins["why"].is_null(), "{ins}");
    // A move that changes nothing says so: BOOT is wired already.
    let out = ryueda(
        &board,
        1,
        &["place", "buck", "--dry-run", "--move", "net BOOT wire"],
    );
    assert!(
        out["notes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["code"] == "move_unchanged"),
        "{}",
        out["notes"]
    );
}

/// Every name `describe` and renders print is accepted, and messages name
/// ports by name (round 1, F13 and F14).
#[test]
fn names_as_drawn_are_accepted() {
    let dir = tempfile::tempdir().unwrap();
    let (breakout, found) = fresh(dir.path(), "breakout");
    // A child block by its drawn name.
    ryueda(
        &breakout,
        1,
        &["place", "breakout", "--dry-run", "beside Sensor J1 right"],
    );
    // No message names a port by its key.
    let ports: Vec<String> = ["breakout", "sensor"]
        .iter()
        .flat_map(|b| {
            layout_of(&breakout, b)["placed"]
                .as_object()
                .unwrap()
                .keys()
                .filter(|k| k.starts_with("port:"))
                .cloned()
                .collect::<Vec<_>>()
        })
        .collect();
    assert!(!ports.is_empty());
    for f in &found {
        let m = f["message"].as_str().unwrap();
        assert!(!ports.iter().any(|k| m.contains(k.as_str())), "{m}");
    }
    let (rp, _) = fresh(dir.path(), "rp2040");
    // A unit by its drawn designator.
    ryueda(
        &rp,
        1,
        &["place", "mitayi", "--dry-run", "align U3B U3C row"],
    );
    // A sheet by its ID, told by its name (s2's, which canvas order gives
    // it: #880).
    let s2 = layout_of(&rp, "mitayi")["sheets"]["s2"]["name"]
        .as_str()
        .unwrap()
        .to_owned();
    let out = ryueda(&rp, 1, &["place", "mitayi", "--dry-run", "sheet R3 s2"]);
    let text = out["instructions"][0]["text"].as_str().unwrap();
    assert!(
        text.ends_with(&format!("\"{s2}\"")) || text.ends_with(&s2),
        "{s2}: {}",
        out["instructions"]
    );
    let (eth, _) = fresh(dir.path(), "ethernet");
    // A pin by one part of a name like RXD0/MODE0, and a drawn unit.
    ryueda(&eth, 1, &["place", "eth", "--dry-run", "near RM1D U4.RXD0"]);
}

/// `place` answers in `describe`'s shape, written or not, and the scores it
/// gives are `describe`'s after it (round 1, F15: three shapes, and a
/// place's 64 against describe's 61).
#[test]
fn place_answers_as_describe_does() {
    let dir = tempfile::tempdir().unwrap();
    let (board, _) = fresh(dir.path(), "buck");
    for args in [
        vec!["place", "buck", "--dry-run", "--move", "near C7 U1.1"],
        vec!["place", "buck", "--move", "near C7 U1.1"],
    ] {
        let out = ryueda(&board, 1, &args);
        let d = &out["description"]["blocks"][0];
        assert_eq!(d["block_id"], "buck", "{args:?}");
        let scores: Vec<&Value> = d["sheets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| &s["measures"])
            .collect();
        assert_eq!(out["scores"], serde_json::json!(scores), "{args:?}");
    }
    // After the write, describe says what place said.
    let placed = ryueda(&board, 1, &["place", "buck", "--move", "near C4 U1.4"]);
    let described = ryueda(&board, 1, &["describe", "--block", "buck"]);
    let a = &placed["description"]["blocks"][0];
    let b = &described["blocks"][0];
    assert_eq!(a["sheets"], b["sheets"]);
    assert_eq!(a["revision"], b["revision"]);
}

/// A dry run renders what it would write (round 1, F16: every look cost a
/// write, a render and an undo).
#[test]
fn a_dry_run_renders() {
    let dir = tempfile::tempdir().unwrap();
    let (board, _) = fresh(dir.path(), "buck");
    let before = std::fs::read(board.join("blocks/buck/layout.json")).unwrap();
    let out = ryueda(
        &board,
        1,
        &[
            "place",
            "buck",
            "--dry-run",
            "--move",
            "near C7 U1.1",
            "--render",
            "dry.png",
            "--fit",
            "--scale",
            "3",
        ],
    );
    assert_eq!(out["format"], "png", "{out}");
    assert_eq!(
        std::fs::read(board.join("blocks/buck/layout.json")).unwrap(),
        before,
        "a dry run writes nothing"
    );
    ryueda(&board, 1, &["place", "buck", "--move", "near C7 U1.1"]);
    ryueda(
        &board,
        1,
        &[
            "render", "--block", "buck", "--fit", "--scale", "3", "--out", "real.png",
        ],
    );
    assert_eq!(
        std::fs::read(board.join("dry.png")).unwrap(),
        std::fs::read(board.join("real.png")).unwrap()
    );
    // Without --dry-run, --render is refused.
    let v = ryueda_envelope(
        &board,
        &[
            "place",
            "buck",
            "--move",
            "near C4 U1.4",
            "--render",
            "x.png",
        ],
    );
    assert_eq!(v["error"]["code"], "usage", "{v}");
}

/// `describe` gives each part's box and its connected pins' ends and sides
/// (round 1, F17: sessions read symbols to learn which side a pin was on).
#[test]
fn describe_gives_boxes_and_pins() {
    let dir = tempfile::tempdir().unwrap();
    let (board, _) = fresh(dir.path(), "buck");
    let d = ryueda(&board, 1, &["describe", "--block", "buck"]);
    let u1 = d["blocks"][0]["sheets"][0]["parts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["part"] == "u1")
        .unwrap()
        .clone();
    assert_eq!(u1["box_mm"].as_array().unwrap().len(), 4, "{u1}");
    let ph = &u1["pins"]["8"];
    assert_eq!(ph["name"], "PH", "{u1}");
    assert_eq!(ph["side"], "right", "{u1}");
    assert_eq!(ph["at_mm"].as_array().unwrap().len(), 2);
}

/// #880: a layout from nothing names its sheets in canvas order (the top
/// row first, each row left to right), as `scene` and the PDF read them.
#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn the_rp2040s_sheets_read_in_canvas_order() {
    let dir = tempfile::tempdir().unwrap();
    let (board, _) = fresh(dir.path(), "rp2040");
    let l = layout_of(&board, "mitayi");
    let mut sheets: Vec<(i64, i64, String, String)> = l["sheets"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(id, s)| {
            (
                -s["at"][1].as_i64().unwrap(),
                s["at"][0].as_i64().unwrap(),
                id.clone(),
                s["name"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    sheets.sort();
    let names: Vec<&str> = sheets.iter().map(|s| s.3.as_str()).collect();
    assert_eq!(names, ["Sheet 1", "Sheet 2", "Sheet 3"], "{sheets:?}");
}

/// A sheet is renamed by its ID or name, and sheet instructions follow it
/// (round 1, F18: sheets couldn't be renamed, so sessions kept "Sheet 1").
#[test]
fn a_sheet_is_renamed() {
    let dir = tempfile::tempdir().unwrap();
    let (board, _) = fresh(dir.path(), "rp2040");
    let before = layout_of(&board, "mitayi");
    ryueda(&board, 1, &["place", "mitayi", "sheet rename s1 Power"]);
    let after = layout_of(&board, "mitayi");
    assert_eq!(
        after["sheets"]["s1"]["name"], "Power",
        "{}",
        after["sheets"]
    );
    assert_eq!(before["placed"], after["placed"], "renaming moves nothing");
    // A sheet instruction by the new name puts a part there.
    ryueda(&board, 1, &["place", "mitayi", "sheet R3 Power"]);
    assert_eq!(layout_of(&board, "mitayi")["placed"]["r3"]["sheet"], "s1");
    // Renaming it again carries the instruction with it.
    ryueda(
        &board,
        1,
        &["place", "mitayi", "sheet rename Power Supplies"],
    );
    let list = ryueda(&board, 1, &["place", "mitayi", "--list"]);
    assert!(
        list["instructions"][0]["text"]
            .as_str()
            .unwrap()
            .ends_with("Supplies"),
        "{list}"
    );
    let v = ryueda_envelope(&board, &["place", "mitayi", "sheet rename s7 X"]);
    assert_eq!(v["error"]["code"], "not_found", "{v}");
}

#[test]
fn the_corpus_lays_out_keeping_every_rule() {
    let dir = tempfile::tempdir().unwrap();
    let look = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/ryueda-look");
    std::fs::create_dir_all(&look).unwrap();
    for name in ["breakout", "rp2040", "buck", "frontend", "ethernet"] {
        let board = circuit(dir.path(), name);
        let one = ryueda(&board, 1, &["layout", "--dry-run"]);
        assert_eq!(ryueda(&board, 8, &["layout", "--dry-run"]), one, "{name}");
        ryueda(&board, 1, &["layout"]);
        // The corpus's own symbols, judged by the built-in standards: drawn
        // on the grid and to ANSI by construction (tests/support/draw.rs).
        let checked = ryueda(&board, 1, &["lib", "check"]);
        let mut by_code: std::collections::BTreeMap<String, u64> = Default::default();
        for s in checked["symbols"].as_array().unwrap() {
            for f in s["findings"].as_array().unwrap() {
                *by_code
                    .entry(f["code"].as_str().unwrap().to_owned())
                    .or_default() += 1;
            }
        }
        eprintln!("{name}: symbol findings {by_code:?}");
        for code in ["sym_shape", "sym_pin_off_grid"] {
            assert!(!by_code.contains_key(code), "{name}: {by_code:?}");
        }
        std::fs::write(
            look.join(format!("{name}.symbols.json")),
            serde_json::to_string_pretty(&checked).unwrap(),
        )
        .unwrap();
        let p = ryueda::project::Project::load(&board).unwrap();
        for b in p.conn.blocks.values() {
            let laid = ryueda::schem::lay(&p, b, None, &[], ryusch::input::Relayout::None).unwrap();
            assert!(
                !laid.stale && laid.invalid.is_none(),
                "{name}/{}: stale {} invalid {:?}",
                b.id,
                laid.stale,
                laid.invalid
            );
            let broken = ryusch::rules::check(&laid.built.input, &laid.outcome.layout);
            assert!(broken.is_empty(), "{name}/{}: {broken:#?}", b.id);
            let (findings, scores) = ryusch::lint::lint(&laid.built.input, &laid.outcome);
            eprintln!(
                "{name}/{}: sheets {:?}, findings {}, notes {:?}",
                b.id,
                scores
                    .iter()
                    .map(|s| (s.sheet.clone(), s.score))
                    .collect::<Vec<_>>(),
                findings.len(),
                laid.outcome.notes
            );
            // Its lint, for people to read beside its render.
            std::fs::write(
                look.join(format!("{name}-{}.lint.json", b.id)),
                serde_json::to_string_pretty(&serde_json::json!({
                    "scores": scores,
                    "findings": findings,
                }))
                .unwrap(),
            )
            .unwrap();
            let out = format!("{name}-{}.png", b.id);
            let drawn = ryueda(
                &board,
                1,
                &[
                    "render",
                    "--block",
                    b.id.as_str(),
                    "--fit",
                    "--scale",
                    "8",
                    "--out",
                    &out,
                ],
            );
            std::fs::copy(board.join(&out), look.join(&out)).unwrap();
            // A stack's second layer, its own designators.
            if let Some(layer) = drawn["layers"].as_array().and_then(|l| l.get(1)) {
                let path = layer["path"].as_str().or(layer.as_str()).unwrap_or("B");
                let out = format!("{name}-{}-B.png", b.id);
                ryueda(
                    &board,
                    1,
                    &[
                        "render",
                        "--block",
                        b.id.as_str(),
                        "--layer",
                        path,
                        "--fit",
                        "--scale",
                        "8",
                        "--out",
                        &out,
                    ],
                );
                std::fs::copy(board.join(&out), look.join(&out)).unwrap();
            }
        }
        // The breakout described under a project's preferences: the box
        // resistor preferred and weighted, jogs weighted more.
        if name == "breakout" {
            ryueda(
                &board,
                1,
                &[
                    "lint",
                    "configure",
                    "--prefer",
                    "resistor=iec",
                    "--weight",
                    "sym_shape=4",
                    "--weight",
                    "sch_jog=5",
                ],
            );
            let d = ryueda(&board, 1, &["describe", "--block", "breakout"]);
            let lint = ryueda(&board, 1, &["lint"]);
            std::fs::write(
                look.join("breakout-breakout.prefs.json"),
                serde_json::to_string_pretty(&serde_json::json!({
                    "prefs": lint["prefs"],
                    "sheets": d["blocks"][0]["sheets"],
                }))
                .unwrap(),
            )
            .unwrap();
            ryueda(
                &board,
                1,
                &[
                    "lint",
                    "configure",
                    "--prefer",
                    "resistor=default",
                    "--weight",
                    "sym_shape=default",
                    "--weight",
                    "sch_jog=default",
                ],
            );
        }
        // The design paged into a PDF.
        let pdf = format!("{name}.pdf");
        ryueda(&board, 1, &["output", "--out", &pdf]);
        std::fs::copy(board.join(&pdf), look.join(&pdf)).unwrap();
    }
}

/// A block's layout file, as JSON in sheet coordinates (format 3's
/// region parts are read back from their regions' origins).
fn layout_of(board: &Path, block: &str) -> Value {
    let path = format!("blocks/{block}/layout.json");
    let text = std::fs::read(board.join(&path)).unwrap();
    serde_json::to_value(ryueda::schem::read_layout(&text, &path).unwrap()).unwrap()
}

/// The layout keys of the nets a component's pins are on.
fn nets_of(board: &Path, block: &str, component: &str) -> Vec<String> {
    let c = ryueda(
        board,
        1,
        &["component", "show", &format!("{block}/{component}")],
    );
    c["connections"]
        .as_object()
        .unwrap()
        .values()
        .filter_map(|v| {
            let v = v.as_str()?;
            Some(match v.strip_prefix("rail/") {
                Some(r) => format!("rail:{r}"),
                None => v.split_once('/')?.1.to_owned(),
            })
        })
        .collect()
}

/// The parts of each region that moved whole between two layouts (its
/// origin moved on one sheet), each keeping its place in it.
fn moved_whole(before: &Value, after: &Value, what: &str) -> Vec<String> {
    let mut out = Vec::new();
    let empty = serde_json::Map::new();
    let regions = |v: &Value| v["regions"].as_object().cloned().unwrap_or(empty.clone());
    let (rb, ra) = (regions(before), regions(after));
    for (id, r) in &ra {
        let Some(old) = rb.get(id) else { continue };
        if old["at"] == r["at"] || old["sheet"] != r["sheet"] {
            continue;
        }
        let d = |v: &Value, i: usize| v["at"][i].as_i64().unwrap();
        let by = [d(r, 0) - d(old, 0), d(r, 1) - d(old, 1)];
        for k in r["parts"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
        {
            let (Some(x), Some(y)) = (before["placed"].get(k), after["placed"].get(k)) else {
                continue;
            };
            if old["parts"].as_array().unwrap().iter().any(|p| p == k) {
                let at = |v: &Value, i: usize| v["at"][i].as_i64().unwrap();
                assert_eq!(
                    [at(y, 0) - at(x, 0), at(y, 1) - at(x, 1)],
                    by,
                    "{what}: {k} moved inside region {id}"
                );
            }
            out.push(k.to_owned());
        }
    }
    out
}

/// Holds an edit to the bar: nothing outside `parts` and `nets` moved;
/// a rail's ports compared one by one, those of `parts` aside.
fn unchanged(before: &Value, after: &Value, parts: &[String], nets: &[String], what: &str) {
    let mine = |k: &str| {
        parts
            .iter()
            .any(|p| k == p || k.starts_with(&format!("{p}:")))
    };
    for field in ["placed", "text"] {
        for (k, v) in before[field].as_object().unwrap() {
            if !mine(k) && after[field].get(k).is_some() {
                assert_eq!(&after[field][k], v, "{what}: {field} {k}");
            }
        }
    }
    let keys = |f: &str| -> BTreeSet<String> {
        before[f]
            .as_object()
            .unwrap()
            .keys()
            .chain(after[f].as_object().unwrap().keys())
            .cloned()
            .collect()
    };
    for k in keys("routes") {
        if !nets.contains(&k) && !k.starts_with("rail:") {
            assert_eq!(
                before["routes"].get(&k),
                after["routes"].get(&k),
                "{what}: wires of {k}"
            );
        }
    }
    for k in keys("labels") {
        if k.starts_with("rail:") {
            let keep = |v: &Value| -> Vec<Value> {
                v.as_array()
                    .map(|a| {
                        a.iter()
                            .filter(|l| {
                                let on = l["on"].as_str().unwrap();
                                !mine(on.rsplit_once('/').unwrap().0)
                            })
                            .cloned()
                            .collect()
                    })
                    .unwrap_or_default()
            };
            assert_eq!(
                keep(&before["labels"][&k]),
                keep(&after["labels"][&k]),
                "{what}: ports of {k}"
            );
        } else if !nets.contains(&k) {
            assert_eq!(
                before["labels"].get(&k),
                after["labels"].get(&k),
                "{what}: labels of {k}"
            );
        }
    }
}

#[test]
fn edits_to_the_corpus_change_only_what_they_name() {
    let dir = tempfile::tempdir().unwrap();
    // (circuit, block, a component to revalue, a net to rename, a net to
    // hang a capacitor on, a pin to move and the net it goes to, a
    // component to delete)
    let cases = [
        (
            "breakout", "breakout", "r1", "SDA", "SCL", "r2/1", "SDA_X", "c3",
        ),
        (
            "rp2040", "mitayi", "r9", "XOUT", "RUN", "r10/1", "XIN", "c15",
        ),
        ("buck", "buck", "r9", "VSNS", "SS", "r1/2", "COMP", "c6"),
        (
            "frontend", "baldiff", "r45", "N_C36_1", "N_C57_1", "r49/2", "N_C55_2", "c53",
        ),
        (
            "ethernet", "eth", "r26", "NRST", "VDDCR", "r41/2", "PHYAD1", "c18",
        ),
    ];
    for (name, block, revalue, rename, hang, pin, to, delete) in cases {
        let board = circuit(dir.path(), name);
        ryueda(&board, 1, &["layout"]);
        let s = |x: &str| x.to_owned();
        let net_key = |n: &str| {
            ryueda(&board, 1, &["net", "show", &format!("{block}/{n}")])["reference"]
                .as_str()
                .unwrap()
                .split_once('/')
                .unwrap()
                .1
                .to_owned()
        };
        let mut edits: Vec<(Vec<String>, Vec<String>, Vec<String>)> = Vec::new();
        edits.push((
            vec![
                s("component"),
                s("edit"),
                format!("{block}/{revalue}"),
                s("--value"),
                s("47k"),
            ],
            vec![s(revalue)],
            vec![],
        ));
        edits.push((
            vec![
                s("net"),
                s("rename"),
                format!("{block}/{rename}"),
                format!("{rename}_X"),
            ],
            vec![],
            // A rename keeps the net drawn as it was (#859), but a longer
            // name may move its labels and their stubs (the RP2040's
            // XOUT_X shortens one stub by 1.5 grid steps).
            vec![net_key(rename)],
        ));
        edits.push((
            vec![
                s("component"),
                s("add"),
                s(block),
                s("--of"),
                s(match name {
                    "breakout" => "c_100n",
                    "frontend" | "ethernet" => "c_100nf",
                    _ => "c_0_1uf",
                }),
                s("--id"),
                s("c99"),
            ],
            vec![s("c99")],
            vec![],
        ));
        edits.push((
            vec![s("connect"), format!("{block}/c99/1"), s(hang)],
            vec![s("c99")],
            vec![net_key(hang)],
        ));
        let (comp, _) = pin.split_once('/').unwrap();
        let mut moved = nets_of(&board, block, comp);
        // The net's ID is the same after the rename.
        moved.push(net_key(to.trim_end_matches("_X")));
        edits.push((
            vec![s("connect"), format!("{block}/{pin}"), s(to)],
            vec![],
            moved,
        ));
        let mut gone = nets_of(&board, block, delete);
        gone.sort();
        // A pin's bypass capacitors are one drawing (the first carries
        // its port, the rest join its wire): deleting one may draw the
        // others again.
        let mut with = vec![s(delete)];
        {
            let p = ryueda::project::Project::load(&board).unwrap();
            let b = p
                .conn
                .block(&ryueda::id::Id::parse(block, "b").unwrap())
                .unwrap();
            let laid = ryueda::schem::lay(&p, b, None, &[], ryusch::input::Relayout::None).unwrap();
            let parts = &laid.built.input.parts;
            let bypass: Vec<_> = laid
                .outcome
                .idioms
                .iter()
                .filter(|i| i.kind == ryusch::layout::IdiomKind::Decoupling)
                .collect();
            if let Some(mine) = bypass.iter().find(|i| parts[i.parts[0]].key == delete) {
                for i in &bypass {
                    if i.anchor == mine.anchor && parts[i.parts[0]].key != delete {
                        with.push(parts[i.parts[0]].key.clone());
                    }
                }
            }
        }
        edits.push((
            vec![s("component"), s("delete"), format!("{block}/{delete}")],
            with,
            gone,
        ));
        for (args, mut parts, mut nets) in edits {
            let before = layout_of(&board, block);
            let a: Vec<&str> = args.iter().map(String::as_str).collect();
            ryueda(&board, 1, &a);
            let after = layout_of(&board, block);
            // A region an edited part is in may move whole (plan 2.A): its
            // parts keep their places in it, and they and their nets may
            // move on the sheet.
            for k in moved_whole(&before, &after, &format!("{name}: {}", args.join(" "))) {
                let comp = k.split(':').next().unwrap_or(&k).to_owned();
                if !k.starts_with("port:") && !k.starts_with("instance:") {
                    nets.extend(nets_of(&board, block, &comp));
                }
                parts.push(k);
            }
            unchanged(
                &before,
                &after,
                &parts,
                &nets,
                &format!("{name}: {}", args.join(" ")),
            );
            let p = ryueda::project::Project::load(&board).unwrap();
            let b = p
                .conn
                .block(&ryueda::id::Id::parse(block, "b").unwrap())
                .unwrap();
            let laid = ryueda::schem::lay(&p, b, None, &[], ryusch::input::Relayout::None).unwrap();
            assert!(
                !laid.stale && laid.invalid.is_none(),
                "{name}: {args:?}: {:?}",
                laid.invalid
            );
            // #863: the capacitor added, then connected, stands by what it
            // hangs on: within 25 grid steps of a pin on its net, on that
            // pin's sheet (10 to 23 on cox-worker-5, the ethernet's dense
            // VDDCR the furthest; left where `component add` put it, the
            // breakout's stood 36 off).
            if args[0] == "connect" && args[1].ends_with("/c99/1") {
                use ryusch::geom::{GRID, Place};
                use ryusch::shape::Shape;
                let input = &laid.built.input;
                let l = ryueda::schem::read_layout(
                    &std::fs::read(board.join(format!("blocks/{block}/layout.json"))).unwrap(),
                    "layout.json",
                )
                .unwrap();
                let end = |p: usize, pin: usize| {
                    let x = &l.placed[&input.parts[p].key];
                    let e = Shape::of(&input.parts[p], Place::new(x.at, x.rotation, x.mirror)).pins
                        [pin]
                        .end;
                    (x.sheet.clone(), e)
                };
                let c = input.part("c99").expect("c99 placed");
                let net = input.parts[c].pins[0].net.expect("c99/1 connected");
                let (sheet, a) = end(c, 0);
                let nearest = input
                    .parts
                    .iter()
                    .enumerate()
                    .filter(|(q, _)| *q != c)
                    .flat_map(|(q, part)| {
                        part.pins
                            .iter()
                            .enumerate()
                            .filter(|(_, x)| x.net == Some(net))
                            .map(move |(i, _)| (q, i))
                    })
                    .filter(|(q, _)| l.placed.contains_key(&input.parts[*q].key))
                    .map(|(q, i)| end(q, i))
                    .filter(|(s, _)| *s == sheet)
                    .map(|(_, b)| (a[0] - b[0]).abs() + (a[1] - b[1]).abs())
                    .min();
                assert!(
                    nearest.is_some_and(|d| d <= 25 * GRID),
                    "{name}: c99 is {:?} steps from its net's nearest pin",
                    nearest.map(|d| d / GRID)
                );
            }
        }
    }
}

#[test]
fn the_qspi_bus_and_a_note_change_only_what_they_name() {
    let dir = tempfile::tempdir().unwrap();
    let board = circuit(dir.path(), "rp2040");
    ryueda(&board, 1, &["layout"]);
    let before = layout_of(&board, "mitayi");
    assert!(
        before["buses"].as_object().is_some_and(|b| !b.is_empty()),
        "QSPI_SD drawn as a bus"
    );
    let members: Vec<String> = ["qspi_sd0", "qspi_sd1", "qspi_sd2", "qspi_sd3"]
        .map(str::to_owned)
        .into();
    // A member renamed: only the bus's drawing and the members' nets move,
    // and the bus's name loses its range.
    ryueda(&board, 1, &["net", "rename", "mitayi/QSPI_SD3", "QSPI_IO3"]);
    let after = layout_of(&board, "mitayi");
    unchanged(&before, &after, &[], &members, "a bus member renamed");
    let described = ryueda(&board, 1, &["describe", "--block", "mitayi"]);
    let names: Vec<String> = described["blocks"][0]["sheets"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|s| s["buses"].as_array().cloned().unwrap_or_default())
        .map(|b| b["name"].as_str().unwrap().to_owned())
        .collect();
    assert!(!names.is_empty(), "still a bus");
    assert!(names.iter().all(|n| n == "QSPI_SD"), "{names:?}");
    // A note on the flash's region: placed, and nothing else moves.
    let before = after;
    let region = before["regions"]
        .as_object()
        .unwrap()
        .iter()
        .find(|(_, r)| r["parts"].as_array().unwrap().iter().any(|p| p == "u1"))
        .map(|(id, _)| id.clone())
        .expect("the flash's region");
    ryueda(
        &board,
        1,
        &[
            "place",
            "mitayi",
            &format!("note region:{region} \"Keep the flash within 10 mm\""),
        ],
    );
    let after = layout_of(&board, "mitayi");
    assert_eq!(after["notes"].as_object().map(|n| n.len()), Some(1));
    unchanged(&before, &after, &[], &[], "a note added");
    assert_eq!(before["placed"], after["placed"]);
}

/// `net N bus BUS` (ryueda 18.C): a net in two buses is drawn in the one
/// named, and the layout is format 7.
#[test]
fn a_net_in_two_buses_is_drawn_in_the_one_named() {
    let dir = tempfile::tempdir().unwrap();
    let board = circuit(dir.path(), "rp2040");
    ryueda(
        &board,
        1,
        &[
            "block",
            "edit",
            "mitayi",
            "--add-bus",
            "PAIR=qspi_sd0,qspi_sd1",
        ],
    );
    ryueda(&board, 1, &["layout"]);
    ryueda(&board, 1, &["place", "mitayi", "net QSPI_SD0 bus QSPI_SD"]);
    let after = layout_of(&board, "mitayi");
    let drawn = after["buses"]
        .as_object()
        .unwrap()
        .values()
        .flat_map(|by| by.as_object().unwrap().values())
        .flat_map(|d| d["entries"].as_array().unwrap())
        .filter(|e| e["net"] == "qspi_sd0")
        .count();
    assert!(drawn > 0, "QSPI_SD0 is drawn in a bus: {after}");
    let raw: Value =
        serde_json::from_slice(&std::fs::read(board.join("blocks/mitayi/layout.json")).unwrap())
            .unwrap();
    assert_eq!(raw["format"], 7);
    // A net that isn't the bus's member is refused.
    let out = ryueda_envelope(&board, &["place", "mitayi", "net GND bus PAIR"]);
    assert_eq!(out["ok"], false, "{out}");
    assert!(out.to_string().contains("member"), "{out}");
}

/// Copies a project folder.
fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let (src, dst) = (e.path(), to.join(e.file_name()));
        if e.file_type().unwrap().is_dir() {
            copy_dir(&src, &dst);
        } else {
            std::fs::copy(&src, &dst).unwrap();
        }
    }
}

/// Every file under `dir`, by its path from there.
fn files(dir: &Path) -> std::collections::BTreeMap<String, Vec<u8>> {
    let mut out = std::collections::BTreeMap::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let e = e.unwrap();
            if e.file_type().unwrap().is_dir() {
                stack.push(e.path());
            } else {
                let rel = e
                    .path()
                    .strip_prefix(dir)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                out.insert(rel, std::fs::read(e.path()).unwrap());
            }
        }
    }
    out
}

#[test]
fn scripted_branches_merge_their_layouts_by_area() {
    let dir = tempfile::tempdir().unwrap();
    let base = circuit(dir.path(), "breakout");
    ryueda(&base, 1, &["layout"]);
    // Ours hangs a capacitor on SCL; theirs another on SCL too, and
    // revalues R1: both new parts look for room in the same place.
    let ours = dir.path().join("ours");
    let theirs = dir.path().join("theirs");
    copy_dir(&base, &ours);
    copy_dir(&base, &theirs);
    for (side, id, refdes) in [(&ours, "c98", "C98"), (&theirs, "c97", "C97")] {
        ryueda(
            side,
            1,
            &[
                "component",
                "add",
                "breakout",
                "--of",
                "c_100n",
                "--id",
                id,
                "--refdes",
                refdes,
            ],
        );
        ryueda(side, 1, &["connect", &format!("breakout/{id}/1"), "SCL"]);
    }
    ryueda(
        &theirs,
        1,
        &["component", "edit", "breakout/r1", "--value", "47k"],
    );
    // The connectivity merges by file (the sides touched different
    // files); the layout by ryusch's merge.
    let merged = dir.path().join("merged");
    copy_dir(&base, &merged);
    let b0 = files(&base);
    for side in [&ours, &theirs] {
        for (path, bytes) in files(side) {
            if !path.ends_with("layout.json") && b0.get(&path) != Some(&bytes) {
                let at = merged.join(&path);
                std::fs::create_dir_all(at.parent().unwrap()).unwrap();
                std::fs::write(at, bytes).unwrap();
            }
        }
    }
    let read = |d: &Path| {
        let path = d.join("blocks/breakout/layout.json");
        ryueda::schem::read_layout(&std::fs::read(path).unwrap(), "layout.json").unwrap()
    };
    let (lb, lo, lt) = (read(&base), read(&ours), read(&theirs));
    let p = ryueda::project::Project::load(&merged).unwrap();
    let b = p
        .conn
        .block(&ryueda::id::Id::parse("breakout", "b").unwrap())
        .unwrap();
    let built = ryueda::schem::build(&p, b).unwrap();
    let m = ryusch::merge::merge(&built.input, &lb, &lo, &lt);
    // What neither side touched keeps its bits.
    for (k, x) in &lb.placed {
        if lo.placed.get(k) == Some(x) && lt.placed.get(k) == Some(x) {
            assert_eq!(m.layout.placed.get(k), Some(x), "{k}");
        }
    }
    // The two capacitors took the same free space: one conflict there;
    // R1's new value, apart from it, merged cleanly.
    assert_eq!(m.conflicts.len(), 1, "{:#?}", m.conflicts);
    assert!(m.conflicts[0].ours.contains(&"placed/c98".to_owned()));
    assert!(m.conflicts[0].theirs.contains(&"placed/c97".to_owned()));
    let repairs = vec![ryusch::merge::Repair::Relayout; m.conflicts.len()];
    let out = ryusch::merge::resolve(&built.input, &lb, &lo, &lt, &m, &repairs).unwrap();
    assert_eq!(ryusch::rules::check(&built.input, &out.layout), []);
    let touched: BTreeSet<String> = m
        .conflicts
        .iter()
        .flat_map(|c| c.ours.iter().chain(&c.theirs))
        .filter_map(|k| k.strip_prefix("placed/").map(str::to_owned))
        .collect();
    for (k, x) in &lb.placed {
        if lo.placed.get(k) == Some(x) && lt.placed.get(k) == Some(x) && !touched.contains(k) {
            assert_eq!(out.layout.placed.get(k), Some(x), "{k} moved");
        }
    }
    assert!(out.layout.placed.contains_key("c98") && out.layout.placed.contains_key("c97"));
    // Written, the merged project lays out as it stands.
    std::fs::write(
        merged.join("blocks/breakout/layout.json"),
        ryueda::schem::layout_text(&out.layout),
    )
    .unwrap();
    let p = ryueda::project::Project::load(&merged).unwrap();
    let b = p
        .conn
        .block(&ryueda::id::Id::parse("breakout", "b").unwrap())
        .unwrap();
    let laid = ryueda::schem::lay(&p, b, None, &[], ryusch::input::Relayout::None).unwrap();
    assert!(!laid.stale && laid.invalid.is_none(), "{:?}", laid.invalid);
}

#[test]
fn a_unit_to_another_sheet_and_a_new_layer_change_only_what_they_name() {
    let dir = tempfile::tempdir().unwrap();
    // The RP2040's power unit onto a sheet of its own: it, the idioms
    // serving it and their nets may move.
    let pico = circuit(dir.path(), "rp2040");
    ryueda(&pico, 1, &["layout"]);
    let d = ryueda(&pico, 1, &["describe", "--block", "mitayi"]);
    let mut parts = vec!["u3".to_owned()];
    for i in d["blocks"][0]["idioms"].as_array().unwrap() {
        if i["serves"].as_str().is_some_and(|s| s.starts_with("u3:2/")) {
            for p in i["parts"].as_array().unwrap() {
                parts.push(p.as_str().unwrap().to_owned());
            }
        }
    }
    let mut nets: Vec<String> = Vec::new();
    for p in &parts {
        nets.extend(nets_of(&pico, "mitayi", p.split(':').next().unwrap()));
    }
    let before = layout_of(&pico, "mitayi");
    let placed = ryueda(&pico, 1, &["place", "mitayi", "sheet U3:2 Power"]);
    assert_eq!(placed["instructions"][0]["holds"], true, "{placed}");
    let after = layout_of(&pico, "mitayi");
    unchanged(&before, &after, &parts, &nets, "rp2040: U3B to sheet Power");
    // A third I/V converter: a new layer of its stack; only the stack and
    // its nets may move, and the new layer draws its own designators.
    let fe = circuit(dir.path(), "frontend");
    ryueda(&fe, 1, &["layout"]);
    // An instance's ports' nets, as its file names them, by layout key.
    let stack_nets = |b: &Path| {
        let mut v = Vec::new();
        for i in ["iv_l", "iv_r"] {
            let text = std::fs::read(b.join(format!("blocks/amp/instances/{i}.json"))).unwrap();
            let f: Value = serde_json::from_slice(&text).unwrap();
            for node in f["ports"].as_object().unwrap().values() {
                v.push(match node {
                    Value::String(n) => n.clone(),
                    Value::Object(o) if o.contains_key("rail") => {
                        format!("rail:{}", o["rail"].as_str().unwrap())
                    }
                    Value::Object(o) => format!("port:{}", o["port"].as_str().unwrap()),
                    _ => continue,
                });
            }
        }
        v
    };
    let before = layout_of(&fe, "amp");
    let mut nets = stack_nets(&fe);
    for (id, name) in [
        ("iv_x_p", "IV_X_P"),
        ("iv_x_n", "IV_X_N"),
        ("in_x_p", "IN_X_P"),
        ("in_x_n", "IN_X_N"),
    ] {
        ryueda(&fe, 1, &["net", "add", "amp", name, "--id", id]);
        nets.push(id.to_owned());
    }
    ryueda(
        &fe,
        1,
        &[
            "instance",
            "add",
            "amp",
            "--of",
            "ivconv",
            "--id",
            "iv_x",
            "--refdes",
            "suffix_letter",
            "--port",
            "IVCONV_IN_P=IN_X_P",
            "--port",
            "IVCONV_IN_N=IN_X_N",
            "--port",
            "IVCONV_OUT_P=IV_X_P",
            "--port",
            "IVCONV_OUT_N=IV_X_N",
        ],
    );
    let after = layout_of(&fe, "amp");
    unchanged(
        &before,
        &after,
        &["instance:iv_l".to_owned()],
        &nets,
        "frontend: a third layer",
    );
    let r = ryueda(
        &fe,
        1,
        &[
            "render", "--block", "ivconv", "--layer", "C", "--out", "c.svg",
        ],
    );
    assert_eq!(r["layers"].as_array().unwrap().len(), 3, "{r}");
    assert_eq!(r["layer"]["path"], "iv_x");
    let svg = std::fs::read_to_string(fe.join("c.svg")).unwrap();
    assert!(
        svg.contains("_C<") && !svg.contains("_A<"),
        "the third layer's designators"
    );
    let top = ryueda(&fe, 1, &["render", "--block", "amp", "--out", "amp.svg"]);
    assert_eq!(top["block"], "amp");
    assert!(
        std::fs::read_to_string(fe.join("amp.svg"))
            .unwrap()
            .contains(">×3<")
    );
}

/// Every region ID a description gives, on any sheet of any block.
fn region_ids(v: &Value) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    match v {
        Value::Object(m) => {
            for (k, x) in m {
                if k == "regions"
                    && let Some(list) = x.as_array()
                {
                    out.extend(
                        list.iter()
                            .filter_map(|r| r["id"].as_str().map(str::to_owned)),
                    );
                }
                out.extend(region_ids(x));
            }
        }
        Value::Array(a) => a.iter().for_each(|x| out.extend(region_ids(x))),
        _ => {}
    }
    out
}

/// Plan 2.A: a region renamed and moved whole (`region rename`, then a
/// move `beside` another region) changes, in the layout file, only that
/// region's origin and title and the wires and labels of nets entering it;
/// its parts keep their places in it.
#[test]
fn a_region_renamed_and_moved_changes_only_itself() {
    // The RP2040 board: the breakout's one sheet is too tight for a region
    // to move without running onto (and taking in) another.
    let dir = tempfile::tempdir().unwrap();
    let board = circuit(dir.path(), "rp2040");
    ryueda(&board, 1, &["layout"]);
    let raw = |b: &Path| -> Value {
        serde_json::from_slice(&std::fs::read(b.join("blocks/mitayi/layout.json")).unwrap())
            .unwrap()
    };
    let before = raw(&board);
    let regions = before["regions"].as_object().unwrap().clone();
    assert!(regions.len() >= 2, "{regions:?}");
    let all: BTreeSet<String> = regions.keys().cloned().collect();
    // The first region of two parts or more (a one-part region's move moves
    // its part inside it, not its origin) and move `beside` a part outside
    // it on its sheet (a `shift` moves a region's parts, not the region
    // whole) that a dry run of the rename and the move together accepts,
    // doesn't call unchanged, and that leaves every region standing (a
    // region moved onto an unnamed one takes it in).
    let mut tried = Vec::new();
    let (id, mv) = regions
        .iter()
        .filter(|(_, r)| r["parts"].as_array().unwrap().len() >= 2)
        .flat_map(|(id, r)| {
            let mine = r["parts"].as_array().unwrap().clone();
            let sheet = r["sheet"].clone();
            let outside: Vec<String> = before["placed"]
                .as_object()
                .unwrap()
                .iter()
                .filter(|(k, x)| {
                    x["sheet"] == sheet && !k.starts_with("port:") && !mine.iter().any(|m| m == *k)
                })
                .map(|(k, _)| k.clone())
                .collect();
            outside.into_iter().flat_map(move |k| {
                let id = id.clone();
                ["right", "left", "above", "below"]
                    .into_iter()
                    .map(move |side| (id.clone(), format!("beside region:{id} {k} {side}")))
            })
        })
        .find(|(id, m)| {
            tried.push(m.clone());
            let out = ryueda_envelope(
                &board,
                &[
                    "place",
                    "mitayi",
                    &format!("region rename {id} Moved"),
                    "--move",
                    m,
                    "--dry-run",
                ],
            );
            out["ok"] == true
                && !out.to_string().contains("move_unchanged")
                && region_ids(&out) == all
        })
        .unwrap_or_else(|| panic!("no region move holds: {tried:?}"));
    // The rename alone changes only that region's title.
    ryueda(
        &board,
        1,
        &["place", "mitayi", &format!("region rename {id} Moved")],
    );
    let renamed = raw(&board);
    assert_eq!(renamed["regions"][&id]["title"], "Moved");
    assert_eq!(renamed["regions"][&id]["at"], regions[&id]["at"]);
    assert_eq!(renamed["placed"], before["placed"], "a rename moved a part");
    // The move moves the region's origin.
    ryueda(&board, 1, &["place", "mitayi", "--move", &mv]);
    let after = raw(&board);
    assert_ne!(
        after["regions"][&id]["at"], regions[&id]["at"],
        "{mv} didn't move region {id}"
    );
    assert_eq!(after["regions"][&id]["title"], "Moved");
    // Its parts may be placed again inside it where a label finds no room
    // (the crowded pass), so only what lies outside it is held still.
    let mine: Vec<&Value> = regions[&id]["parts"].as_array().unwrap().iter().collect();
    for (k, x) in before["placed"].as_object().unwrap() {
        if !mine.iter().any(|m| *m == k) {
            assert_eq!(
                &after["placed"][k], x,
                "{k}, outside the region, moved by {mv}"
            );
        }
    }
    // Every other region keeps its origin.
    for (rid, r) in &regions {
        if *rid != id {
            assert_eq!(
                after["regions"][rid]["at"], r["at"],
                "region {rid} moved by {mv}"
            );
        }
    }
}

/// Plan 2.A: a region moved whole on one side and a part inside it turned
/// on the other merge cleanly, placements being relative to the region.
#[test]
fn a_region_moved_on_one_side_and_edited_on_the_other_merge() {
    let dir = tempfile::tempdir().unwrap();
    let base = circuit(dir.path(), "breakout");
    ryueda(&base, 1, &["layout"]);
    let read = |d: &Path| {
        let path = d.join("blocks/breakout/layout.json");
        ryueda::schem::read_layout(&std::fs::read(path).unwrap(), "layout.json").unwrap()
    };
    let lb = read(&base);
    let (id, r) = lb
        .regions
        .iter()
        .find(|(_, r)| r.parts.len() >= 2)
        .map(|(id, r)| (id.clone(), r.clone()))
        .expect("a region of two parts");
    // Ours: the region moved whole, in memory, 30 steps right.
    let step = 30 * ryusch::geom::GRID;
    let mut lo = lb.clone();
    lo.regions.get_mut(&id).unwrap().at[0] += step;
    for k in &r.parts {
        lo.placed.get_mut(k).unwrap().at[0] += step;
    }
    // Theirs: one of its parts mirrored where it stands.
    let mut lt = lb.clone();
    let k = r.parts[0].clone();
    lt.placed.get_mut(&k).unwrap().mirror ^= true;
    let p = ryueda::project::Project::load(&base).unwrap();
    let b = p
        .conn
        .block(&ryueda::id::Id::parse("breakout", "b").unwrap())
        .unwrap();
    let built = ryueda::schem::build(&p, b).unwrap();
    let m = ryusch::merge::merge(&built.input, &lb, &lo, &lt);
    assert!(m.conflicts.is_empty(), "{:#?}", m.conflicts);
    assert_eq!(m.layout.regions[&id].at, lo.regions[&id].at);
    assert_eq!(m.layout.placed[&k].mirror, lt.placed[&k].mirror);
    assert_eq!(
        m.layout.placed[&k].at, lo.placed[&k].at,
        "{k} moved with its region"
    );
}

/// Agent round projects: each circuit entered by its script and every
/// block laid out again from nothing, with no instructions, and the buck
/// given its footprints and power class for a board round (7.G), and the
/// RP2040 its footprints, pairs and class for a board round (8.D), and
/// `buck-enclosure`, the buck with its bodies and 7.G's board, for the
/// enclosure round (9.D), and `breakout-sim`, the breakout with its
/// models, bindings and too weak pull-ups, for the testbench round
/// (12.C), and `rp2040-review`, the routed RP2040 with its channels,
/// review data and eight seeded faults, for the review round (12.F),
/// and `rp2040-searched`, the RP2040 placed with its planes and no
/// copper and J11, a TC2030 Tag-Connect, on the bottom among the QSPI
/// escape, for the searched round (17.D),
/// written into
/// `RYUEDA_ROUND_OUT/<circuit>` for a round's sessions to start from (with
/// each block's lint as `<circuit>/baseline.json`). Run by hand:
/// `RYUEDA_ROUND_OUT=<dir> cargo test -p ryueda --test schematic_corpus -- --ignored round_projects`.
#[test]
#[ignore]
fn round_projects() {
    let out = std::path::PathBuf::from(
        std::env::var("RYUEDA_ROUND_OUT").expect("RYUEDA_ROUND_OUT names the folder to write"),
    );
    std::fs::create_dir_all(&out).unwrap();
    for name in ["breakout", "rp2040", "buck", "frontend", "ethernet"] {
        assert!(
            !out.join(name).exists(),
            "{} exists: start from an empty folder",
            out.join(name).display()
        );
        let board = circuit(&out, name);
        let p = ryueda::project::Project::load(&board).unwrap();
        let mut baseline = serde_json::Map::new();
        for b in p.conn.blocks.values() {
            ryueda(&board, 1, &["layout", "--relayout", b.id.as_str()]);
        }
        let p = ryueda::project::Project::load(&board).unwrap();
        for b in p.conn.blocks.values() {
            let laid = ryueda::schem::lay(&p, b, None, &[], ryusch::input::Relayout::None).unwrap();
            assert!(!laid.stale, "{name}/{}: laid out again, it moves", b.id);
            let broken = ryusch::rules::check(&laid.built.input, &laid.outcome.layout);
            assert!(broken.is_empty(), "{name}/{}: {broken:#?}", b.id);
            let (findings, scores) = ryusch::lint::lint(&laid.built.input, &laid.outcome);
            baseline.insert(
                b.id.to_string(),
                serde_json::json!({"scores": scores, "findings": findings}),
            );
        }
        std::fs::write(
            board.join("baseline.json"),
            serde_json::to_string_pretty(&Value::Object(baseline)).unwrap() + "\n",
        )
        .unwrap();
        // The buck's round lays out a board (ryueda 7.G): its parts get
        // footprints and its power nets their class, after the baseline,
        // which is of the schematic alone.
        if name == "buck" {
            for (path, text) in buck_parts::footprints() {
                let at = board.join(path);
                std::fs::create_dir_all(at.parent().unwrap()).unwrap();
                std::fs::write(at, text).unwrap();
            }
            for args in buck_parts::script() {
                let args: Vec<&str> = args.iter().map(String::as_str).collect();
                ryueda(&board, 1, &args);
            }
            // The board merge round (ryueda 14.C) starts from the buck
            // laid out: `buck-board`, ryueda 7.G's fixture replayed.
            let laid = out.join("buck-board");
            copy_dir(&board, &laid);
            for args in buck_board::script() {
                let args: Vec<&str> = args.iter().map(String::as_str).collect();
                ryueda(&laid, 1, &args);
            }
            // The enclosure round (ryueda 9.D) starts from the buck with
            // its bodies, 7.G's board replayed on them: `buck-enclosure`.
            let fitted = out.join("buck-enclosure");
            copy_dir(&board, &fitted);
            for (path, text) in buck_bodies::footprints() {
                std::fs::write(fitted.join(path), text).unwrap();
            }
            for (path, bytes) in buck_bodies::models() {
                let at = fitted.join(path);
                std::fs::create_dir_all(at.parent().unwrap()).unwrap();
                std::fs::write(at, bytes).unwrap();
            }
            for args in buck_board::script() {
                let args: Vec<&str> = args.iter().map(String::as_str).collect();
                ryueda(&fitted, 1, &args);
            }
        }
        // The testbench round (ryueda 12.C) starts from the breakout with
        // its models and bindings and pull-ups too weak for the bus
        // (47 kΩ): `breakout-sim`, with no testbench, which the round
        // writes.
        if name == "breakout" {
            let sim = out.join("breakout-sim");
            copy_dir(&board, &sim);
            for (path, text) in breakout_sim::files() {
                let at = sim.join(path);
                std::fs::create_dir_all(at.parent().unwrap()).unwrap();
                std::fs::write(at, text).unwrap();
            }
            for args in breakout_sim::bindings()
                .into_iter()
                .chain(breakout_sim::weak())
            {
                let args: Vec<&str> = args.iter().map(String::as_str).collect();
                ryueda(&sim, 1, &args);
            }
        }
        // The RP2040's round routes a board (ryueda 8.D): footprints, the
        // USB pairs and the qspi class, after the baseline.
        if name == "rp2040" {
            for (path, text) in rp2040_parts::footprints() {
                let at = board.join(path);
                std::fs::create_dir_all(at.parent().unwrap()).unwrap();
                std::fs::write(at, text).unwrap();
            }
            for args in rp2040_parts::script() {
                let args: Vec<&str> = args.iter().map(String::as_str).collect();
                ryueda(&board, 1, &args);
            }
            // The review round (ryueda 12.F) starts from the RP2040 routed
            // (8.D's fixture), its channels (12.D), its review data and
            // the round's eight seeded faults: `rp2040-review`.
            let review = out.join("rp2040-review");
            copy_dir(&board, &review);
            for (path, text) in usb_si::files() {
                let at = review.join(path);
                std::fs::create_dir_all(at.parent().unwrap()).unwrap();
                std::fs::write(at, text).unwrap();
            }
            let id = rp2040_board::BOARD;
            for args in rp2040_board::script()
                .into_iter()
                .chain(usb_si::script(id))
                .chain(review_round::rp2040(id))
            {
                let args: Vec<&str> = args.iter().map(String::as_str).collect();
                ryueda(&review, 1, &args);
            }
            review_round::adjustable_symbol(&review);
            for args in review_round::faults(id) {
                let args: Vec<&str> = args.iter().map(String::as_str).collect();
                ryueda(&review, 1, &args);
            }
            // The searched round (ryueda 17.D) starts from the RP2040
            // placed with its planes and no copper (8.D's round without
            // its routes), and J11, the TC2030 Tag-Connect, in the design
            // and on the bottom among the QSPI escape: `rp2040-searched`.
            let searched = out.join("rp2040-searched");
            copy_dir(&board, &searched);
            let (path, text) = rp2040_parts::tag_connect_footprint();
            std::fs::write(searched.join(path), text).unwrap();
            for args in rp2040_parts::tag_connect() {
                let args: Vec<&str> = args.iter().map(String::as_str).collect();
                ryueda(&searched, 1, &args);
            }
            ryueda(&searched, 1, &["layout"]);
            for args in rp2040_board::placed()
                .into_iter()
                .chain(rp2040_parts::tag_connect_placed())
            {
                let args: Vec<&str> = args.iter().map(String::as_str).collect();
                ryueda(&searched, 1, &args);
            }
        }
    }
}

/// Plan 2.B's asks on the corpus: a bank's pull revalued and a text
/// asked onto a side change only that part; an edge released puts the
/// part back where it stood; a network near a pin moves with its part.
#[test]
fn the_asks_change_only_what_they_name() {
    let dir = tempfile::tempdir().unwrap();
    let board = circuit(dir.path(), "ethernet");
    ryueda(&board, 1, &["layout"]);
    let s = |x: &str| x.to_owned();
    // A pull of the PHY's bank revalued: only it (and its text) moves.
    let before = layout_of(&board, "eth");
    ryueda(
        &board,
        1,
        &["component", "edit", "eth/r41", "--value", "4.7k"],
    );
    let after = layout_of(&board, "eth");
    unchanged(
        &before,
        &after,
        &[s("r41")],
        &nets_of(&board, "eth", "r41"),
        "r41 revalued",
    );
    // Its text asked left: only its text moves.
    let before = after;
    ryueda(&board, 1, &["place", "eth", "text R26 both left"]);
    let after = layout_of(&board, "eth");
    assert_eq!(before["placed"], after["placed"], "text moves no part");
    unchanged(&before, &after, &[s("r26")], &[], "text R26 both left");
    // An edge released: R41 back where it stood.
    let before = after;
    ryueda(&board, 1, &["place", "eth", "edge R41 left"]);
    let moved = layout_of(&board, "eth");
    assert_ne!(
        moved["placed"]["r41"], before["placed"]["r41"],
        "the edge moves R41"
    );
    ryueda(&board, 1, &["place", "eth", "release R41"]);
    let after = layout_of(&board, "eth");
    assert_eq!(
        after["placed"], before["placed"],
        "released, R41 stands where it stood"
    );
    assert!(
        after
            .get("before")
            .is_none_or(|b| b.as_object().is_none_or(|o| o.is_empty()))
    );
    // The buck's compensation network near COMP moves with U1.
    let board = circuit(dir.path(), "buck");
    ryueda(&board, 1, &["layout"]);
    ryueda(&board, 1, &["place", "buck", "near C5 R1 C6 U1.COMP"]);
    let first = layout_of(&board, "buck");
    ryueda(&board, 1, &["place", "buck", "--move", "shift U1 down 4"]);
    let second = layout_of(&board, "buck");
    let rel = |l: &Value, k: &str| {
        let (a, u) = (&l["placed"][k]["at"], &l["placed"]["u1"]["at"]);
        [
            a[0].as_i64().unwrap() - u[0].as_i64().unwrap(),
            a[1].as_i64().unwrap() - u[1].as_i64().unwrap(),
        ]
    };
    assert_ne!(first["placed"]["u1"], second["placed"]["u1"], "U1 moved");
    for k in ["c5", "r1", "c6"] {
        assert_eq!(rel(&first, k), rel(&second, k), "{k} moved with U1");
    }
}

/// Scripted style edits over each circuit laid out from nothing (plan
/// 2.E): the built-in look has no contrast finding; a resistor's larger
/// text moves only its text (and the frames round it); a palette colour
/// and a tag move nothing.
#[test]
#[cfg_attr(debug_assertions, ignore)]
fn style_edits_move_only_what_they_draw() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["breakout", "rp2040", "buck", "frontend", "ethernet"] {
        let (board, _) = fresh(dir.path(), name);
        let s = ryueda(&board, 1, &["style"]);
        assert!(
            !s["findings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f["code"] == "sch_contrast"),
            "{name}: {s}"
        );
        // A resistor of some block, its block and its component's ID.
        let p = ryueda::project::Project::load(&board).unwrap();
        let (block, id, refdes) = p
            .conn
            .blocks
            .iter()
            .filter(|(_, b)| matches!(&b.layout, Some(Ok(_))))
            .find_map(|(bid, b)| {
                b.components.iter().find_map(|(cid, c)| {
                    let r = c.item.as_ref().ok()?.refdes.clone()?;
                    let digits = r.trim_start_matches('R');
                    (r.starts_with('R') && digits.starts_with(|c: char| c.is_ascii_digit()))
                        .then(|| (bid.to_string(), cid.to_string(), r))
                })
            })
            .unwrap_or_else(|| panic!("{name} has a resistor"));
        let read = || -> Value {
            serde_json::from_slice(
                &std::fs::read(board.join(format!("blocks/{block}/layout.json"))).unwrap(),
            )
            .unwrap()
        };
        let before = read();
        ryueda(
            &board,
            1,
            &["style", "palette", "set", "wire", "#000000/#ffffff"],
        );
        assert_eq!(read(), before, "{name}: a colour moves no layout");
        ryueda(
            &board,
            1,
            &["tag", &refdes, "--block", &block, "--add", "dnp"],
        );
        assert_eq!(read(), before, "{name}: a tag moves no layout");
        ryueda(
            &board,
            1,
            &[
                "style",
                "set",
                &refdes,
                "text_size=large",
                "--block",
                &block,
            ],
        );
        let after = read();
        // Everything but its text (each unit's) and region frames as it was.
        let strip = |v: &Value| {
            let mut v = v.clone();
            v.as_object_mut().unwrap().remove("regions");
            if let Some(t) = v["text"].as_object_mut() {
                t.retain(|k, _| k != &id && !k.starts_with(&format!("{id}:")));
            }
            v
        };
        assert_eq!(
            strip(&after),
            strip(&before),
            "{name}: {refdes}'s text alone"
        );
    }
}

/// Plan 2.E's measurements (`cargo test -p ryueda --release --test
/// schematic_corpus style_measurements -- --ignored --nocapture`): the
/// cascade for the Ethernet PHY through the CLI and in process, its PDF,
/// and each corpus block laid out from nothing. Printed, never a bar in CI.
#[test]
#[ignore]
fn style_measurements() {
    use std::time::Instant;
    let ms = |t: Instant| t.elapsed().as_secs_f64() * 1000.0;
    let dir = tempfile::tempdir().unwrap();
    let board = circuit(dir.path(), "ethernet");
    ryueda(&board, 1, &["layout"]);
    // A style of ten rules.
    for (sel, set) in [
        ("kind=net", "line_weight=normal"),
        ("kind=rail", "colour=power"),
        ("component_class=resistor", "fill=body"),
        ("component_class=capacitor", "colour=ink"),
        ("component_class=ic", "emphasis=false"),
        ("tag=hv", "dash=false"),
        ("tag=critical", "colour=critical"),
        ("kind=region", "visible.frame=true"),
        ("kind=port", "fill=port_fill"),
        ("kind=component", "visible.pin_numbers=true"),
    ] {
        ryueda(&board, 1, &["style", "rule", "add", sel, set]);
    }
    let p = ryueda::project::Project::load(&board).unwrap();
    for (bid, b) in &p.conn.blocks {
        let refs: Vec<String> = b
            .components
            .values()
            .filter_map(|c| c.item.as_ref().ok()?.refdes.clone())
            .collect();
        let t = Instant::now();
        for r in &refs {
            ryueda(&board, 1, &["style", "explain", r, "--block", bid.as_str()]);
        }
        eprintln!(
            "ethernet/{bid}: style explain of {} components {:.0} ms ({:.1} ms each, a process each)",
            refs.len(),
            ms(t),
            ms(t) / refs.len().max(1) as f64
        );
        let t = Instant::now();
        ryueda(
            &board,
            1,
            &["render", "--block", bid.as_str(), "--out", "x.svg"],
        );
        eprintln!("ethernet/{bid}: render {:.0} ms (a process)", ms(t));
        // In process: the layers and each sheet's look, 100 times.
        let laid = ryueda::schem::lay(&p, b, None, &[], ryusch::input::Relayout::None).unwrap();
        let mut times: Vec<f64> = (0..100)
            .map(|_| {
                let t = Instant::now();
                let layers = ryueda::cascade::Layers::of(&p);
                let objects = ryueda::cascade::objects(&p, b, &laid.built);
                for (sid, s) in &laid.outcome.layout.sheets {
                    std::hint::black_box(ryueda::cascade::look(
                        &layers,
                        &objects,
                        &laid.built,
                        (sid, &s.name),
                        ryusch::style::Theme::Light,
                    ));
                }
                ms(t)
            })
            .collect();
        times.sort_by(f64::total_cmp);
        eprintln!(
            "ethernet/{bid}: cascade looks, median of 100 {:.3} ms (bar 5 ms)",
            times[50]
        );
    }
    let t = Instant::now();
    ryueda(&board, 1, &["output", "--out", "x.pdf"]);
    eprintln!("ethernet: output PDF {:.0} ms (bar 1 s)", ms(t));
    for name in ["breakout", "rp2040", "buck", "frontend", "ethernet"] {
        let at = dir.path().join(format!("m-{name}"));
        std::fs::create_dir_all(&at).unwrap();
        let board = circuit(&at, name);
        let p = ryueda::project::Project::load(&board).unwrap();
        for bid in p.conn.blocks.keys() {
            let t = Instant::now();
            ryueda(
                &board,
                1,
                &["layout", "--relayout", bid.as_str(), "--dry-run"],
            );
            eprintln!("{name}/{bid}: from nothing {:.0} ms (bar 2 s)", ms(t));
        }
    }
}

/// The breakout styled (plan 2.E's visual review): a palette entry, a
/// rule by tag and two tagged parts (critical, dnp), drawn light and dark and
/// paged into `target/ryueda-look`.
#[test]
#[ignore]
fn styled_breakout_look() {
    let dir = tempfile::tempdir().unwrap();
    let board = circuit(dir.path(), "breakout");
    ryueda(&board, 1, &["layout"]);
    let b = "breakout";
    ryueda(
        &board,
        1,
        &["style", "palette", "set", "brand", "#0055aa/#66aaff"],
    );
    ryueda(
        &board,
        1,
        &[
            "style",
            "rule",
            "add",
            "tag=critical",
            "colour=brand",
            "emphasis=true",
        ],
    );
    let shown = ryueda(&board, 1, &["block", "show", b]);
    let refs: Vec<String> = shown["components"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["refdes"].as_str().map(str::to_owned))
        .collect();
    eprintln!("critical: {}, dnp: {}", refs[0], refs[1]);
    ryueda(
        &board,
        1,
        &["tag", &refs[0], "--block", b, "--add", "critical"],
    );
    ryueda(&board, 1, &["tag", &refs[1], "--block", b, "--add", "dnp"]);
    ryueda(&board, 1, &["layout"]);
    let look = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/ryueda-look");
    std::fs::create_dir_all(&look).unwrap();
    for theme in ["light", "dark"] {
        let out = look.join(format!("styled.breakout.{theme}.svg"));
        ryueda(
            &board,
            1,
            &[
                "render",
                "--block",
                b,
                "--theme",
                theme,
                "--out",
                out.to_str().unwrap(),
            ],
        );
    }
    let out = look.join("styled.breakout.pdf");
    ryueda(&board, 1, &["output", "--out", out.to_str().unwrap()]);
}

/// Plan 2.F: an annotate changes only designators. Over the front end
/// (two stacks of two), every block's parts, wires and labels stay where
/// they were, and only the text of the parts it renumbers may move; each
/// stack's layers keep their own designators through their format, so no
/// two occurrences share one; and annotating again changes nothing.
#[test]
fn an_annotate_changes_only_designators() {
    let dir = tempfile::tempdir().unwrap();
    let board = circuit(dir.path(), "frontend");
    ryueda(&board, 1, &["layout"]);
    let p = ryueda::project::Project::load(&board).unwrap();
    let blocks: Vec<String> = p.conn.blocks.keys().map(|b| b.to_string()).collect();
    let before: Vec<Value> = blocks.iter().map(|b| layout_of(&board, b)).collect();
    let a = ryueda(&board, 1, &["annotate", "--reset", "all"]);
    let changes = a["changes"].as_array().unwrap();
    assert!(!changes.is_empty(), "{a}");
    assert_eq!(a["erc"], serde_json::json!([]), "{a}");
    for (b, was) in blocks.iter().zip(&before) {
        let now = layout_of(&board, b);
        let renumbered: Vec<String> = changes
            .iter()
            .filter_map(|c| c["component"].as_str()?.strip_prefix(&format!("{b}/")))
            .map(str::to_owned)
            .collect();
        for field in ["placed", "routes", "labels", "sheets"] {
            assert_eq!(was[field], now[field], "{b}: {field}");
        }
        // A region's frame is drawn round its text, so it may narrow or
        // widen with a designator; its origin, title and parts stay.
        let held = |v: &Value| -> Value {
            let mut v = v["regions"].clone();
            for r in v.as_object_mut().into_iter().flat_map(|m| m.values_mut()) {
                r.as_object_mut().unwrap().remove("frame");
            }
            v
        };
        assert_eq!(held(was), held(&now), "{b}: regions");
        for (k, v) in was["text"].as_object().unwrap() {
            let c = k.split(':').next().unwrap();
            if !renumbered.iter().any(|r| r == c) {
                assert_eq!(&now["text"][k], v, "{b}: text of {k}");
            }
        }
    }
    let n = ryueda(&board, 1, &["netlist"]);
    let mut seen = BTreeSet::new();
    for o in n["occurrences"].as_array().unwrap() {
        let r = o["refdes"].as_str().unwrap();
        assert!(seen.insert(r.to_owned()), "{r} twice");
    }
    let again = ryueda(&board, 1, &["annotate", "--reset", "all"]);
    assert_eq!(again["changes"], serde_json::json!([]), "{again}");
}

/// A net drawn with labels on a sheet is wired between regions only where
/// the wire is short (design 348: "a wire where the regions are
/// neighbours and the channel is free and short, under LOCAL_REACH, else
/// labels"): every longer run of such a net lies inside one region's
/// frame. The RP2040's `qspi_ss` ran 155 mm from R2 (region J3 Header-1)
/// to R1's label (region U3C RP2040), crossing two wires (#718, plan 2.G).
#[test]
#[cfg_attr(debug_assertions, ignore)]
fn the_corpus_from_nothing_wires_labelled_nets_long_only_inside_a_region() {
    use ryusch::geom::{GRID, Rect};
    let reach = 16 * GRID;
    let dir = tempfile::tempdir().unwrap();
    let mut out = Vec::new();
    for name in ["breakout", "rp2040", "buck", "frontend", "ethernet"] {
        let (board, _) = fresh(dir.path(), name);
        let p = ryueda::project::Project::load(&board).unwrap();
        for b in p.conn.blocks.values() {
            let laid = ryueda::schem::lay(&p, b, None, &[], ryusch::input::Relayout::None).unwrap();
            let l = &laid.outcome.layout;
            for (net, by) in &l.routes {
                for (sid, runs) in by {
                    let labelled = l
                        .labels
                        .get(net)
                        .is_some_and(|ls| ls.iter().any(|x| &x.sheet == sid));
                    if !labelled {
                        continue;
                    }
                    for run in runs {
                        if ryusch::route::length(run) <= reach {
                            continue;
                        }
                        let span = run
                            .windows(2)
                            .map(|w| Rect::new(w[0], w[1]))
                            .reduce(Rect::union)
                            .unwrap();
                        let inside = l
                            .regions
                            .values()
                            .any(|r| &r.sheet == sid && r.frame_on_sheet().contains(&span));
                        if !inside {
                            out.push(format!(
                                "{name}/{}/{sid}: {net} runs {} mm across regions",
                                b.id,
                                ryusch::route::length(run) / 1_000_000
                            ));
                        }
                    }
                }
            }
        }
    }
    assert!(out.is_empty(), "{out:#?}");
}

/// #712 (plan 2.G): every template placed in one block, as plan 2.D's
/// visual drew them: no part's designator or value covers one of its own
/// pins' lines or the room in front of its end (the regulator's
/// designator stood on its VOUT pin; plan 2.E's guard keeps it off).
#[test]
fn a_templates_designator_stands_off_its_pins() {
    let dir = tempfile::tempdir().unwrap();
    let board = dir.path().join("t");
    std::fs::create_dir_all(&board).unwrap();
    ryueda(&board, 1, &["init"]);
    for class in ["resistor", "capacitor", "inductor", "diode", "led"] {
        ryueda(&board, 1, &["symbol", "create", class, "--template", class]);
    }
    ryueda(
        &board,
        1,
        &[
            "symbol",
            "create",
            "reg",
            "--template",
            "regulator",
            "--pins",
            r#"[{"number":"1","name":"VIN","type":"power_in"},{"number":"2","name":"GND","type":"power_in"},{"number":"3","name":"VOUT","type":"power_out"},{"number":"4","name":"EN","type":"input"}]"#,
        ],
    );
    ryueda(
        &board,
        1,
        &[
            "symbol",
            "create",
            "mcu",
            "--template",
            "ic",
            "--pins",
            r#"[{"number":"1","name":"VDD","type":"power_in"},{"number":"2","name":"IOVDD","type":"power_in"},{"number":"3","name":"GND","type":"power_in"},{"number":"4","name":"AGND","type":"power_in"},{"number":"5","name":"RUN","type":"input"},{"number":"6","name":"TX","type":"output"},{"number":"7","name":"SDA","type":"bidirectional"},{"number":"8","name":"SCL","type":"bidirectional"},{"number":"9","name":"MOSI","type":"bidirectional"},{"number":"10","name":"MISO","type":"bidirectional"},{"number":"11","name":"SCK","type":"bidirectional"},{"number":"12","name":"CS","type":"bidirectional"},{"number":"13","name":"USB_D+","type":"bidirectional"},{"number":"14","name":"USB_D-","type":"bidirectional"}]"#,
        ],
    );
    ryueda(
        &board,
        1,
        &[
            "symbol",
            "create",
            "conn",
            "--template",
            "connector",
            "--pins",
            r#"[{"number":"1","name":"~","type":"passive"},{"number":"2","name":"~","type":"passive"},{"number":"3","name":"~","type":"passive"},{"number":"4","name":"~","type":"passive"}]"#,
        ],
    );
    for (id, prefix, value) in [
        ("conn", "J", "Conn_01x04"),
        ("resistor", "R", "10k"),
        ("capacitor", "C", "100n"),
        ("inductor", "L", "10u"),
        ("diode", "D", "1N4148"),
        ("led", "D", "red"),
        ("mcu", "U", "MCU"),
        ("reg", "U", "AP2112K-3.3"),
    ] {
        ryueda(
            &board,
            1,
            &[
                "libcomp", "create", id, "--id", id, "--symbol", id, "--prefix", prefix, "--value",
                value,
            ],
        );
    }
    ryueda(&board, 1, &["block", "create", "Templates", "--id", "top"]);
    for id in [
        "conn",
        "resistor",
        "capacitor",
        "inductor",
        "diode",
        "led",
        "mcu",
        "reg",
    ] {
        ryueda(&board, 1, &["component", "add", "top", "--of", id]);
    }
    let p = ryueda::project::Project::load(&board).unwrap();
    let mut over = Vec::new();
    let mut checked = 0;
    for b in p.conn.blocks.values() {
        let laid = ryueda::schem::lay(&p, b, None, &[], ryusch::input::Relayout::None).unwrap();
        let (block, l) = (&laid.built.input, &laid.outcome.layout);
        for part in &block.parts {
            let (Some(x), Some(fields)) = (l.placed.get(&part.key), l.text.get(&part.key)) else {
                continue;
            };
            let shape = ryusch::shape::Shape::of(
                part,
                ryusch::geom::Place::new(x.at, x.rotation, x.mirror),
            );
            for (name, line) in part.lines() {
                let Some(at) = fields.get(name) else { continue };
                let b = line.boxed(*at);
                checked += 1;
                for (k, pin) in shape.pins.iter().enumerate() {
                    // Its line (a hard rule already) and the room in front
                    // of its end, where its wire or label goes.
                    use ryusch::geom::{GRID, Rect, Side};
                    let e = pin.end;
                    let front = match pin.side {
                        Side::Right => {
                            Rect::new([e[0], e[1] - GRID], [e[0] + 3 * GRID, e[1] + GRID])
                        }
                        Side::Left => {
                            Rect::new([e[0] - 3 * GRID, e[1] - GRID], [e[0], e[1] + GRID])
                        }
                        Side::Up => Rect::new([e[0] - GRID, e[1]], [e[0] + GRID, e[1] + 3 * GRID]),
                        Side::Down => {
                            Rect::new([e[0] - GRID, e[1] - 3 * GRID], [e[0] + GRID, e[1]])
                        }
                    };
                    if Rect::new(pin.base, pin.end).grow(1).overlaps(&b) || front.overlaps(&b) {
                        over.push(format!(
                            "{}'s {name} over its pin {}",
                            part.refdes, part.pins[k].number
                        ));
                    }
                }
            }
        }
    }
    // Eight parts, a designator and a value each.
    assert_eq!(checked, 16);
    assert!(over.is_empty(), "{over:#?}");
}

/// A circuit committed laid out in a repository with ryueda's driver and
/// hook, a spare net pair AUX_A/AUX_B in its main block with a capacitor
/// on each, then branches `theirs` and `main` running their commands and
/// `git merge --no-commit theirs`. Answers the board, the repository and
/// the base's files.
fn corpus_branches(
    dir: &Path,
    name: &str,
    block: &str,
    cap: &str,
    ours: &[Vec<String>],
    theirs: &[Vec<String>],
) -> (
    std::path::PathBuf,
    std::path::PathBuf,
    std::collections::BTreeMap<String, Vec<u8>>,
) {
    let top = dir.join("repo");
    std::fs::create_dir_all(&top).unwrap();
    gitrepo::git(&top, &["init", "-q"]);
    // `circuit` runs `init` inside the repository: the driver and the
    // hook go into this clone.
    let board = circuit(&top, name);
    let s = |x: &str| x.to_owned();
    let mut base = vec![
        vec![
            s("net"),
            s("add"),
            s(block),
            s("AUX_A"),
            s("--id"),
            s("aux_a"),
        ],
        vec![
            s("net"),
            s("add"),
            s(block),
            s("AUX_B"),
            s("--id"),
            s("aux_b"),
        ],
    ];
    for (id, net) in [("c80", "AUX_A"), ("c81", "AUX_B")] {
        base.push(vec![
            s("component"),
            s("add"),
            s(block),
            s("--of"),
            s(cap),
            s("--id"),
            s(id),
            s("--refdes"),
            id.to_uppercase(),
        ]);
        base.push(vec![s("connect"), format!("{block}/{id}/1"), s(net)]);
        base.push(vec![s("connect"), format!("{block}/{id}/2"), s("rail:GND")]);
    }
    for args in &base {
        ryueda(
            &board,
            1,
            &args.iter().map(String::as_str).collect::<Vec<_>>(),
        );
    }
    ryueda(&board, 1, &["layout"]);
    let commit = |m: &str| {
        gitrepo::git(&top, &["add", "-A"]);
        gitrepo::git(&top, &["commit", "-q", "-m", m]);
    };
    commit("base");
    let before = files(&board);
    gitrepo::git(&top, &["checkout", "-q", "-b", "theirs"]);
    for args in theirs {
        ryueda(
            &board,
            1,
            &args.iter().map(String::as_str).collect::<Vec<_>>(),
        );
    }
    commit("theirs");
    gitrepo::git(&top, &["checkout", "-q", "main"]);
    for args in ours {
        ryueda(
            &board,
            1,
            &args.iter().map(String::as_str).collect::<Vec<_>>(),
        );
    }
    commit("ours");
    let _ = gitrepo::git_try(&top, &[], &["merge", "--no-commit", "-q", "theirs"]);
    (board, top, before)
}

/// #859's round: ours renames VSNS to FB, theirs draws VSNS as a wire; the
/// merger takes theirs' layout whole and lays it out again over the merged
/// connectivity. R9 stays joined to the net by a wire, not a label.
#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn a_relayout_after_a_rename_keeps_the_nets_wires() {
    let dir = tempfile::tempdir().unwrap();
    let s = |x: &str| x.to_owned();
    let (board, _top, _) = corpus_branches(
        dir.path(),
        "buck",
        "buck",
        "c_0_1uf",
        &[vec![s("net"), s("rename"), s("buck/VSNS"), s("FB")]],
        &[vec![s("place"), s("buck"), s("net VSNS wire")]],
    );
    let status = ryueda(&board, 1, &["merge", "status"]);
    let ids: Vec<String> = status["conflicts"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|c| c["id"].as_str().unwrap().to_owned())
        .collect();
    if ids.iter().any(|i| i == "buck#layout") {
        ryueda(&board, 1, &["merge", "resolve", "buck#layout", "--theirs"]);
    }
    let again = ryueda(&board, 1, &["merge", "status"]);
    for c in again["conflicts"].as_array().cloned().unwrap_or_default() {
        if c["kind"] == "layout_stale" {
            ryueda(
                &board,
                1,
                &[
                    "merge",
                    "resolve",
                    c["id"].as_str().unwrap(),
                    "--repair",
                    "relayout",
                ],
            );
        }
    }
    let l = layout_of(&board, "buck");
    let labels = l["labels"]["vsns"].as_array().cloned().unwrap_or_default();
    let labelled: Vec<&str> = labels.iter().map(|x| x["on"].as_str().unwrap()).collect();
    // Theirs labels R8 and U1 and wires R9 to R8's junction.
    assert!(
        !labelled.iter().any(|on| on.starts_with("r9/")),
        "R9 takes a label: {labelled:?}"
    );
    assert!(
        !labels.is_empty() && labels.iter().all(|x| x["text"] == "FB"),
        "{labels:?}"
    );
}

/// Settles every item of the merge by its first repair (a block's areas
/// together); answers the kinds met.
fn settle_by_first_repairs(board: &Path) -> Vec<String> {
    let mut met = Vec::new();
    for _ in 0..10 {
        let list = ryueda(board, 1, &["merge", "status"])["conflicts"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let Some(c) = list
            .iter()
            .find(|c| c["repairs"].as_array().is_some_and(|r| !r.is_empty()))
        else {
            assert!(list.is_empty(), "items with no repair: {list:#?}");
            return met;
        };
        met.push(c["kind"].as_str().unwrap().to_owned());
        let repair = c["repairs"][0]["id"].as_str().unwrap().to_owned();
        let ids: Vec<String> = match c["with"].as_array() {
            Some(all) => all.iter().map(|x| x.as_str().unwrap().to_owned()).collect(),
            None => vec![c["id"].as_str().unwrap().to_owned()],
        };
        let mut args = vec!["merge", "resolve"];
        args.extend(ids.iter().map(String::as_str));
        args.extend(["--repair", repair.as_str()]);
        ryueda(board, 1, &args);
    }
    panic!("not settled in ten rounds");
}

/// The merged board as each side was: every design flattens, ERC finds
/// no error code neither side had, every laid-out block keeps every hard
/// rule and reads current, and the blocks' layout files neither side
/// changed keep their bytes.
fn merged_as_well_as_each_side(board: &Path, before: &std::collections::BTreeMap<String, Vec<u8>>) {
    // The merge's sides by commit, as `merge status` names them (the
    // merge is still in progress: nothing is committed here).
    let status = ryueda(board, 1, &["merge", "status"]);
    let commit = |side: &str| status[side]["commit"].as_str().unwrap().to_owned();
    let (ours_c, theirs_c) = (commit("ours"), commit("theirs"));
    let p = ryueda::project::Project::load(board).unwrap();
    let codes = |p: &ryueda::project::Project| -> BTreeSet<String> {
        p.conn
            .designs
            .keys()
            .flat_map(|d| ryueda::erc::check_design(p, d).unwrap())
            .filter(|f| f.severity == ryueda::fault::Severity::Error && f.waived.is_none())
            .map(|f| serde_json::json!(f.code).as_str().unwrap().to_owned())
            .collect()
    };
    for d in p.conn.designs.keys() {
        ryueda::netlist::flatten(&p, d).unwrap();
    }
    let at = |c: &str| ryueda::git::revision(board, c).unwrap();
    let (ours, theirs) = (at(&ours_c), at(&theirs_c));
    let load = |r: &ryueda::git::Revision| {
        ryueda::project::Project::load_from(board, &r.files, &r.aliases, &ryueda::pin::NoPins)
            .unwrap()
    };
    let allowed: BTreeSet<String> = codes(&load(&ours))
        .union(&codes(&load(&theirs)))
        .cloned()
        .collect();
    let now = codes(&p);
    assert!(
        now.is_subset(&allowed),
        "ERC errors neither side had: {:?}",
        now.difference(&allowed).collect::<Vec<_>>()
    );
    for b in p.conn.blocks.values() {
        if !matches!(b.layout, Some(Ok(_))) {
            continue;
        }
        let laid = ryueda::schem::lay(&p, b, None, &[], ryusch::input::Relayout::None).unwrap();
        assert!(
            !laid.stale && laid.invalid.is_none(),
            "{}: {:?}",
            b.id,
            laid.invalid
        );
        let broken = ryusch::rules::check(&laid.built.input, &laid.outcome.layout);
        assert!(broken.is_empty(), "{}: {broken:#?}", b.id);
        let path = format!("blocks/{}/layout.json", b.id);
        let side = |r: &ryueda::git::Revision| r.files.get(&path).map(|x| x.to_vec());
        if side(&ours).as_ref() == before.get(&path) && side(&theirs).as_ref() == before.get(&path)
        {
            assert_eq!(
                std::fs::read(board.join(&path)).ok().as_ref(),
                before.get(&path),
                "{path} kept its bytes"
            );
        }
    }
}

/// Two branches of each corpus circuit merged through Git (plan 4.D) and
/// settled by their first repairs: a designator both took, a pin on a
/// net the other side joined away, a name both gave, and distant edits.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test schematic_corpus corpus_branches"
)]
fn corpus_branches_merge_by_their_first_repairs() {
    // (circuit, its main block, a 100 nF capacitor's library component,
    // a net to hang new parts on, a part to revalue, a net to rename)
    let cases = [
        ("breakout", "breakout", "c_100n", "SCL", "r1", "SDA"),
        ("buck", "buck", "c_0_1uf", "SS", "r9", "VSNS"),
        ("rp2040", "mitayi", "c_0_1uf", "RUN", "r9", "XOUT"),
    ];
    let s = |x: &str| x.to_owned();
    for (name, block, cap, hang, revalue, rename) in cases {
        // 1. Each side adds a capacitor as C90 (a refdes clash), and ours
        // joins AUX_A into AUX_B while theirs hangs its C90 on AUX_A
        // (follow); both on `hang` too, so the layout merges as well.
        let dir = tempfile::tempdir().unwrap();
        let add = |id: &str, net: &str| {
            vec![
                vec![
                    s("component"),
                    s("add"),
                    s(block),
                    s("--of"),
                    s(cap),
                    s("--id"),
                    s(id),
                    s("--refdes"),
                    s("C90"),
                ],
                vec![s("connect"), format!("{block}/{id}/1"), s(net)],
                vec![s("connect"), format!("{block}/{id}/2"), s(hang)],
            ]
        };
        let mut ours = add("c90o", "AUX_B");
        ours.push(vec![
            s("net"),
            s("join"),
            format!("{block}/AUX_A"),
            s("AUX_B"),
        ]);
        let theirs = add("c90t", "AUX_A");
        let (board, _top, before) = corpus_branches(dir.path(), name, block, cap, &ours, &theirs);
        let met = settle_by_first_repairs(&board);
        assert!(
            met.contains(&"refdes_clash".to_owned()) && met.contains(&"delete_edit".to_owned()),
            "{name}: {met:?}"
        );
        let c: Value = serde_json::from_slice(
            &std::fs::read(board.join(format!("blocks/{block}/components/c90t.json"))).unwrap(),
        )
        .unwrap();
        assert_eq!(c["pins"]["1"], "aux_b", "{name}: followed");
        assert_ne!(c["refdes"], "C90", "{name}: theirs renumbered");
        merged_as_well_as_each_side(&board, &before);

        // 2. Both name a new net alike (joined), and edit distant parts
        // (a value, a net's name): clean but for the layout and the name.
        let dir = tempfile::tempdir().unwrap();
        let ours = vec![
            vec![
                s("net"),
                s("add"),
                s(block),
                s("TEST"),
                s("--id"),
                s("test_o"),
            ],
            vec![
                s("component"),
                s("edit"),
                format!("{block}/{revalue}"),
                s("--value"),
                s("47k"),
            ],
        ];
        let theirs = vec![
            vec![
                s("net"),
                s("add"),
                s(block),
                s("TEST"),
                s("--id"),
                s("test_t"),
            ],
            vec![
                s("net"),
                s("rename"),
                format!("{block}/{rename}"),
                format!("{rename}_X"),
            ],
        ];
        let (board, _top, before) = corpus_branches(dir.path(), name, block, cap, &ours, &theirs);
        let met = settle_by_first_repairs(&board);
        assert!(met.contains(&"name_clash".to_owned()), "{name}: {met:?}");
        assert!(
            !board
                .join(format!("blocks/{block}/nets/test_t.json"))
                .exists(),
            "{name}: joined"
        );
        merged_as_well_as_each_side(&board, &before);
    }
}

/// #878: a net the RP2040 draws only through bus entries (the QSPI data
/// lines) has an owner on the sheet, with a box, so a window's selection,
/// highlight and compare marks paint it.
#[test]
fn a_net_drawn_only_through_a_bus_has_an_owner() {
    let dir = tempfile::tempdir().unwrap();
    let rp = circuit(dir.path(), "rp2040");
    ryueda(&rp, 1, &["layout"]);
    let first = ryueda(&rp, 1, &["scene", "--block", "mitayi"]);
    let sheets: Vec<String> = first["sheets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["sheet"].as_str().unwrap().to_owned())
        .collect();
    let mut found = false;
    for s in &sheets {
        let v = ryueda(&rp, 1, &["scene", "--block", "mitayi", "--sheet", s]);
        let owners = v["owners"].as_array().unwrap();
        if let Some(o) = owners.iter().find(|o| o["ref"] == "mitayi/qspi_sd1") {
            assert_eq!(o["kind"], "net", "{o}");
            assert!(o["box"].is_array(), "{o}");
            found = true;
        }
    }
    assert!(found, "mitayi/qspi_sd1 is owned on some sheet");
}

/// The board's DRC errors not waived, by code and references: `board drc`
/// fails (and `ryueda` with it) on any, its report in the error's
/// details.
fn drc_errors(board: &Path) -> std::collections::BTreeSet<(String, Vec<String>)> {
    let v = ryueda_envelope(board, &["board", "drc", buck_board::BOARD]);
    let report = if v["ok"] == true {
        &v["result"]
    } else {
        assert_eq!(v["error"]["code"], "check_failed", "{v}");
        &v["error"]["details"]["report"]
    };
    report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["severity"] == "error" && f["waived"].is_null())
        .map(|f| {
            let mut refs: Vec<String> = f["refs"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| r.as_str().unwrap().to_owned())
                .collect();
            refs.sort();
            (f["code"].as_str().unwrap().to_owned(), refs)
        })
        .collect()
}

/// The buck laid out (ryueda 7.G's fixture) and merged on two branches
/// (plan 14.C, `buck_board::sides`): each side's track clears the
/// other's too little, and ours moves TP3 onto theirs' track. Settled by
/// first repairs, the merged board has no DRC error that neither side
/// had. (Each side's tracks touch no pad, so since `copper_dangling`
/// became an error, ryueda release 3.A, each side has those; #1545.)
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test schematic_corpus corpus_board"
)]
fn corpus_board_branches_merge_by_their_first_repairs() {
    let dir = tempfile::tempdir().unwrap();
    let top = dir.path().join("repo");
    std::fs::create_dir_all(&top).unwrap();
    gitrepo::git(&top, &["init", "-q"]);
    // `circuit` runs `init` inside the repository: the driver and the
    // hook go into this clone.
    let board = circuit(&top, "buck");
    for (path, text) in buck_parts::footprints() {
        let at = board.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
    for args in buck_parts::script().into_iter().chain(buck_board::script()) {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        ryueda(&board, 1, &args);
    }
    let commit = |m: &str| {
        gitrepo::git(&top, &["add", "-A"]);
        gitrepo::git(&top, &["commit", "-q", "-m", m]);
    };
    commit("buck laid out");
    let (ours, theirs) = buck_board::sides();
    let run = |cmds: &[Vec<String>]| {
        for args in cmds {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            ryueda(&board, 1, &args);
        }
    };
    gitrepo::git(&top, &["checkout", "-q", "-b", "theirs"]);
    run(&theirs);
    commit("theirs");
    let theirs_errors = drc_errors(&board);
    gitrepo::git(&top, &["checkout", "-q", "main"]);
    run(&ours);
    commit("ours");
    let ours_errors = drc_errors(&board);
    let _ = gitrepo::git_try(&top, &[], &["merge", "--no-commit", "-q", "theirs"]);
    let met = settle_by_first_repairs(&board);
    assert!(
        met.iter().filter(|k| *k == "board_clash").count() >= 2,
        "{met:?}"
    );
    let merged = drc_errors(&board);
    let new: Vec<&(String, Vec<String>)> = merged
        .iter()
        .filter(|e| !ours_errors.contains(e) && !theirs_errors.contains(e))
        .collect();
    assert!(
        new.is_empty(),
        "the merge's errors that neither side had: {new:?} (ours {ours_errors:?}, theirs {theirs_errors:?})"
    );
    gitrepo::git(&top, &["add", "-A"]);
    let (committed, said) = gitrepo::git_try(&top, &[], &["commit", "-q", "-m", "merge"]);
    assert!(committed, "{said}");
}

/// ryueda 18.D: a rule file merges by value through ryueda's driver. One
/// branch sets `project:x`'s weight, the other its fix; the merge takes
/// both with no conflict, and `check` reads the merged rule.
#[test]
fn two_branches_edit_one_rule_by_value() {
    let dir = tempfile::tempdir().unwrap();
    let top = dir.path().join("repo");
    std::fs::create_dir_all(&top).unwrap();
    gitrepo::git(&top, &["init", "-q"]);
    let board = circuit(&top, "breakout");
    ryueda(
        &board,
        1,
        &[
            "lint",
            "rule",
            "add",
            "--json",
            r#"{"id":"x","what":"Every net named","select":{"kind":"net"},"require":{"name":"*"}}"#,
        ],
    );
    let out = gitrepo::git_command(&top)
        .args(["check-attr", "merge", "--", "breakout/rules/x.json"])
        .output()
        .unwrap();
    let attr = String::from_utf8_lossy(&out.stdout);
    assert!(attr.trim_end().ends_with("merge: ryueda"), "{attr}");
    let commit = |m: &str| {
        gitrepo::git(&top, &["add", "-A"]);
        gitrepo::git(&top, &["commit", "-q", "-m", m]);
    };
    commit("base");
    gitrepo::git(&top, &["checkout", "-q", "-b", "theirs"]);
    ryueda(
        &board,
        1,
        &["lint", "rule", "edit", "project:x", "--weight", "3"],
    );
    commit("theirs");
    gitrepo::git(&top, &["checkout", "-q", "main"]);
    ryueda(
        &board,
        1,
        &["lint", "rule", "edit", "project:x", "--fix", "Name it"],
    );
    commit("ours");
    gitrepo::git(&top, &["merge", "-q", "--no-edit", "theirs"]);
    let text = std::fs::read_to_string(board.join("rules/x.json")).unwrap();
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        (v["weight"].clone(), v["fix"].clone()),
        (3.into(), "Name it".into()),
        "{text}"
    );
    assert_eq!(text, ryueda::canonical::to_string(&v), "merged canonical");
    let shown = ryueda(&board, 1, &["lint", "rule", "show", "project:x"]);
    assert_eq!(shown["effective"]["weight"], 3, "{shown}");
    let checked = ryueda(&board, 1, &["check"]);
    assert!(!checked.to_string().contains("rules/x.json"), "{checked}");
}

/// A committed fixture's folders (`tests/data/cli-fixtures/<name>`: its
/// board and the passives library it names) copied under `dir`; the
/// board's folder.
fn committed(dir: &Path, name: &str) -> std::path::PathBuf {
    fn copy(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for e in std::fs::read_dir(from).unwrap() {
            let e = e.unwrap();
            let at = to.join(e.file_name());
            if e.file_type().unwrap().is_dir() {
                copy(&e.path(), &at);
            } else {
                std::fs::copy(e.path(), at).unwrap();
            }
        }
    }
    let from = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/cli-fixtures")
        .join(name);
    copy(&from, dir);
    dir.join("board")
}

/// ryueda 18.E: each built-in correctness rule's findings on the
/// committed designs (the fixtures, parts data and all), by code, count
/// and refs, against a reviewed manifest. UPDATE_MANIFEST=1 writes it
/// after a deliberate change (review it).
#[test]
fn the_correctness_rules_on_the_committed_designs() {
    let mut lines = Vec::new();
    for name in ["rp2040", "rp2040-tc", "breakout", "buck"] {
        let dir = tempfile::tempdir().unwrap();
        let at = committed(dir.path(), name);
        ryueda(
            &at,
            1,
            &[
                "lint",
                "configure",
                "--severity",
                "sch_testpoint_missing=warning",
            ],
        );
        ryueda(&at, 1, &["layout"]);
        let d = ryueda(&at, 1, &["describe"]);
        let mut by: std::collections::BTreeMap<String, Vec<String>> = Default::default();
        for b in d["blocks"].as_array().unwrap() {
            for s in b["sheets"].as_array().unwrap() {
                for f in s["findings"].as_array().into_iter().flatten() {
                    let Some(c) = f["code"]
                        .as_str()
                        .filter(|c| ryueda::correct::rule(c).is_some())
                    else {
                        continue;
                    };
                    let refs: Vec<&str> = f["refs"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .collect();
                    by.entry(c.to_owned()).or_default().push(refs.join("+"));
                }
            }
        }
        for r in ryueda::correct::RULES.iter() {
            let mut refs = by.remove(r.code).unwrap_or_default();
            refs.sort();
            lines.push(
                format!("{name} {} {} {}", r.code, refs.len(), refs.join(" "))
                    .trim_end()
                    .to_owned(),
            );
        }
    }
    let text = lines.join("\n") + "\n";
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/corpus/correctness.txt");
    if std::env::var_os("UPDATE_MANIFEST").is_some() {
        std::fs::create_dir_all(Path::new(path).parent().unwrap()).unwrap();
        std::fs::write(path, &text).unwrap();
    }
    assert_eq!(
        std::fs::read_to_string(path).unwrap_or_default(),
        text,
        "UPDATE_MANIFEST=1 after a deliberate change"
    );
}
