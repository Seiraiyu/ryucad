//! ryueda's pinned KiCad projects (`crates/ryueda/tests/import/pinned.txt`,
//! fetched by `scripts/fetch-import-corpus.sh` into `target/import-corpus`
//! or `$RYUEDA_IMPORT_CORPUS`): each imports into a new project, its counts
//! match its block of `tests/import/manifest.txt`, `import check` passes,
//! and `import update` of the unchanged source writes nothing. Release
//! builds, once fetched:
//!
//! ```sh
//! sh scripts/fetch-import-corpus.sh --no-kicad
//! cargo test -p ryueda --release --test import_corpus -- --ignored
//! UPDATE_MANIFEST=1 cargo test -p ryueda --release --test import_corpus -- --ignored   # after a deliberate change (review it)
//! ```

#[path = "support/d356.rs"]
mod d356;
#[path = "support/gate_altium.rs"]
mod gate_altium;
#[path = "support/gate_kicad.rs"]
mod gate_kicad;
#[path = "support/gerbv.rs"]
mod gerbv_support;
#[path = "support/strokes.rs"]
mod strokes;

use assert_cmd::Command;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Projects whose `import check` failure is printed rather than asserted,
/// each with the issue that holds it.
const KNOWN_CHECK: &[(&str, &str)] = &[];

fn here() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn corpus() -> PathBuf {
    std::env::var_os("RYUEDA_IMPORT_CORPUS")
        .map(PathBuf::from)
        .unwrap_or_else(|| here().join("../../target/import-corpus"))
}

/// Every `kicad` line's name.
fn pinned() -> Vec<String> {
    std::fs::read_to_string(here().join("tests/import/pinned.txt"))
        .unwrap()
        .lines()
        .filter_map(|l| l.strip_prefix("kicad "))
        .map(|l| l.split_whitespace().next().unwrap().to_owned())
        .collect()
}

/// `ryueda` in `dir` (no daemon), its exit code and JSON answer.
fn ryueda(dir: &Path, args: &[&str]) -> (i32, Value) {
    let out = Command::cargo_bin("ryueda")
        .unwrap()
        .current_dir(dir)
        .env("RYUEDA_NO_DAEMON", "1")
        .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
        .args(args)
        .output()
        .unwrap();
    let v: Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|_| {
        panic!(
            "{args:?}: {}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    });
    (out.status.code().unwrap_or(-1), v)
}

fn ok(dir: &Path, args: &[&str]) -> Value {
    let (code, v) = ryueda(dir, args);
    assert_eq!((code, &v["ok"]), (0, &json!(true)), "{args:?}: {v}");
    v["result"].clone()
}

/// A written path's kind: its folders, the block's or board's ID as `*`
/// (`boards/*/tracks`, `blocks/*/components`).
fn kind_of(path: &str) -> String {
    let mut parts: Vec<&str> = path.split('/').collect();
    parts.pop();
    if matches!(parts.first(), Some(&("blocks" | "boards"))) && parts.len() > 1 {
        parts[1] = "*";
    }
    parts.join("/")
}

/// The import's notes on rules it left out, whole or in part.
fn dropped_rules(import: &Value) -> Vec<&Value> {
    import["notes"]["list"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|n| n["code"] == "import_rule_dropped")
        .collect()
}

/// One project's manifest block.
fn block_of(name: &str, import: &Value, check: (i64, i64)) -> String {
    let mut written: BTreeMap<String, usize> = BTreeMap::new();
    for p in import["written"].as_array().unwrap() {
        *written.entry(kind_of(p.as_str().unwrap())).or_default() += 1;
    }
    let notes: BTreeMap<String, i64> = import["notes"]["counts"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, v)| (k.clone(), v.as_i64().unwrap()))
        .collect();
    // Each rule left out, by its kind and why (ryueda 16.J), so one a
    // later change starts to drop shows here by name of kind.
    let mut dropped: BTreeMap<String, usize> = BTreeMap::new();
    for n in dropped_rules(import) {
        // A whole rule left out may name neither kind nor constraint; why
        // is always said.
        let said = |k: &str| n["details"][k].as_str().map(|v| v.replace(' ', "_"));
        let what = said("kind").or_else(|| said("constraint"));
        let why = said("reason").unwrap_or_else(|| panic!("{name}: left out with no reason: {n}"));
        *dropped
            .entry(format!("{}:{why}", what.as_deref().unwrap_or("rule")))
            .or_default() += 1;
    }
    let line = |m: Vec<String>| m.join(" ");
    format!(
        "project {name}\n  written {}\n  notes {}\n  rules-dropped {}\n  board-check errors {} warnings {}\n",
        line(written.iter().map(|(k, v)| format!("{k}={v}")).collect()),
        line(notes.iter().map(|(k, v)| format!("{k}={v}")).collect()),
        line(dropped.iter().map(|(k, v)| format!("{k}={v}")).collect()),
        check.0,
        check.1
    )
}

/// `board drc`'s error and warning counts (it fails `check_failed` with
/// errors; the report is the same either way).
/// A board's DRC findings counted by code (errors and warnings alike).
fn drc_codes(dir: &Path, board: &str) -> BTreeMap<String, usize> {
    let (_, v) = ryueda(dir, &["board", "drc", board]);
    let r = if v["ok"] == json!(true) {
        v["result"].clone()
    } else {
        v["error"]["details"]["report"].clone()
    };
    let mut out: BTreeMap<String, usize> = BTreeMap::new();
    for f in r["findings"].as_array().into_iter().flatten() {
        *out.entry(f["code"].as_str().unwrap_or("?").to_owned())
            .or_default() += 1;
    }
    out
}

fn drc_counts(dir: &Path, board: &str) -> (i64, i64) {
    let (_, v) = ryueda(dir, &["check"]);
    let mut by: BTreeMap<String, usize> = BTreeMap::new();
    let mut of: Vec<String> = Vec::new();
    fn walk(v: &Value, by: &mut BTreeMap<String, usize>, of: &mut Vec<String>) {
        match v {
            Value::Object(m) => {
                if let (Some(c), Some(_)) = (v["code"].as_str(), v["message"].as_str()) {
                    *by.entry(c.to_owned()).or_default() += 1;
                    if ["board_layer_not_found", "unknown_file"].contains(&c) {
                        of.push(v.to_string());
                    }
                }
                m.values().for_each(|x| walk(x, by, of));
            }
            Value::Array(a) => a.iter().for_each(|x| walk(x, by, of)),
            _ => {}
        }
    }
    walk(&v, &mut by, &mut of);
    let of_import: Vec<_> = (std::fs::read_dir(dir.join("imports")).into_iter().flatten())
        .filter_map(|e| Some(e.ok()?.file_name()))
        .collect();
    println!("FAULTSCAN {of_import:?} {board} codes {by:?}");
    println!("FAULTSCAN {of_import:?} {board} FOUND {} {:?}", of.len(), of.iter().take(5).collect::<Vec<_>>());
    let (_, v) = ryueda(dir, &["board", "drc", board]);
    let r = if v["ok"] == json!(true) {
        v["result"].clone()
    } else {
        v["error"]["details"]["report"].clone()
    };
    (
        r["errors"].as_i64().unwrap_or(-1),
        r["warnings"].as_i64().unwrap_or(-1),
    )
}

#[test]
#[ignore = "needs scripts/fetch-import-corpus.sh: run in release once fetched"]
fn pinned_projects_import_check_and_update_clean() {
    let dir = corpus();
    let mut got = String::new();
    let mut failed = Vec::new();
    for name in pinned() {
        let project = dir.join(&name).join("PROJECT");
        let project = std::fs::read_to_string(&project).unwrap_or_else(|_| {
            panic!(
                "no {}: run scripts/fetch-import-corpus.sh",
                project.display()
            )
        });
        let project = project.trim();
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("p");
        std::fs::create_dir_all(&root).unwrap();
        ok(&root, &["init"]);
        let t = std::time::Instant::now();
        let a = ok(&root, &["import", "design", project]);
        println!("{name}: imported in {:?}", t.elapsed());
        let iname = a["name"].as_str().unwrap().to_owned();
        let check = a["boards"]
            .as_array()
            .unwrap()
            .first()
            .map_or((0, 0), |b| drc_counts(&root, b.as_str().unwrap()));
        got.push_str(&block_of(&name, &a, check));
        let t = std::time::Instant::now();
        let (code, c) = ryueda(&root, &["import", "check", &iname]);
        println!("{name}: checked in {:?}", t.elapsed());
        if code != 0 {
            match KNOWN_CHECK.iter().find(|(n, _)| *n == name) {
                Some((_, issue)) => println!("{name}: import check fails ({issue}): {c}"),
                None => failed.push(format!("{name}: import check: {c}")),
            }
        }
        let t = std::time::Instant::now();
        let u = ok(&root, &["import", "update", &iname]);
        println!("{name}: updated in {:?}", t.elapsed());
        if u["revision"] != a["revision"] {
            failed.push(format!(
                "{name}: an update of the unchanged source wrote: {u}"
            ));
        }
    }
    let path = here().join("tests/import/manifest.txt");
    let head = "# ryueda's import corpus (tests/import_corpus.rs): a block per pinned\n\
                # project, written by `UPDATE_MANIFEST=1`: the files the import wrote\n\
                # by kind, its notes by code, the rules it left out by kind\n\
                # and reason, and its board's DRC counts.\n\n";
    if std::env::var_os("UPDATE_MANIFEST").is_some() {
        std::fs::write(&path, format!("{head}{got}")).unwrap();
    } else {
        let want = std::fs::read_to_string(&path).unwrap();
        let want = want.strip_prefix(head).unwrap_or(&want);
        assert_eq!(
            got, want,
            "tests/import/manifest.txt is out of step: UPDATE_MANIFEST=1 and review"
        );
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// Altium projects whose schematic netlist differs from their own
/// board's pads, each with how many pins may differ and why.
const KNOWN_ALTIUM: &[(&str, usize, &str)] = &[(
    "mems-instrumentation",
    16,
    "the board's H1 and H2 swapped in channels C2 to C5 against C1, one sheet's channels",
)];

/// A netlist's pins related: each pin (`designator.pin`) to the set it
/// shares a net with.
fn partition(nets: &[BTreeSet<String>]) -> BTreeMap<String, BTreeSet<String>> {
    let mut out = BTreeMap::new();
    for n in nets {
        for p in n {
            out.insert(p.clone(), n.clone());
        }
    }
    out
}

/// The netlist Altium wrote onto the board's pads: each net's pads as
/// `designator.number` (the designator its text gives).
fn board_netlist(pcbdoc: &Path) -> Vec<BTreeSet<String>> {
    let d = ryueda::altium::pcb::read(&std::fs::read(pcbdoc).unwrap()).unwrap();
    let des = ryueda::altium::board::designators(&d);
    let mut by: BTreeMap<u16, BTreeSet<String>> = BTreeMap::new();
    for (_, _, pre, p) in &d.prims {
        if let (ryueda::altium::pcblib::Prim::Pad(pd), Some(n), Some(c)) =
            (p, pre.net, pre.component)
            && let Some(r) = des.get(&usize::from(c))
            && !pd.name.is_empty()
        {
            by.entry(n).or_default().insert(format!("{r}.{}", pd.name));
        }
    }
    by.into_values().collect()
}

/// The design's netlist: each net's pins as `designator.number`.
fn design_netlist(nl: &Value) -> Vec<BTreeSet<String>> {
    nl["nets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| {
            n["members"]
                .as_array()
                .unwrap()
                .iter()
                .map(|m| {
                    format!(
                        "{}.{}",
                        m["refdes"].as_str().unwrap_or("?"),
                        m["number"].as_str().unwrap_or("?")
                    )
                })
                .collect()
        })
        .collect()
}

/// The pins on both sides whose nets differ: a pin whose fellow pins
/// (those on both sides) aren't the same.
fn netlist_differs(sch: &[BTreeSet<String>], board: &[BTreeSet<String>]) -> BTreeSet<String> {
    let (a, b) = (partition(sch), partition(board));
    let both: BTreeSet<&String> = a.keys().filter(|k| b.contains_key(*k)).collect();
    let mut out = BTreeSet::new();
    for p in &both {
        let fa: BTreeSet<&String> = a[*p].iter().filter(|x| both.contains(x)).collect();
        let fb: BTreeSet<&String> = b[*p].iter().filter(|x| both.contains(x)).collect();
        if fa != fb {
            out.insert((*p).clone());
        }
    }
    out
}

/// Each pinned Altium project (ryueda 11.D) imported into a new project,
/// its counts in its block of `tests/import/altium-projects.txt`,
/// `import check` passing and `import update` of the unchanged source
/// writing nothing; and the design's netlist against the one Altium
/// wrote onto the project's own board's pads (the corpus' strongest
/// check: two independent reads of one design), pins compared as nets of
/// the pins on both sides, so names don't count.
#[test]
#[ignore = "needs scripts/fetch-import-corpus.sh: run in release once fetched"]
fn pinned_altium_projects_import_check_and_update_clean() {
    let dir = corpus().join("altium-projects");
    let lines = altium_project_lines();
    let sets: BTreeSet<String> = lines.iter().map(|l| l.0.clone()).collect();
    let mut got = String::new();
    let mut failed = Vec::new();
    let only = std::env::var("RYUEDA_ALTIUM_SET").ok();
    for set in &sets {
        if only.as_ref().is_some_and(|o| o != set) {
            continue;
        }
        let file = |ext: &str| {
            lines
                .iter()
                .find(|l| &l.0 == set && l.1.to_ascii_lowercase().ends_with(ext))
                .map(|l| dir.join(set).join(&l.1))
        };
        let prj = file(".prjpcb").expect("a project");
        if !prj.is_file() {
            if std::env::var_os("RYUEDA_REQUIRE_ALTIUM").is_some() {
                panic!("no {}: run scripts/fetch-import-corpus.sh", prj.display());
            }
            println!("{set}: not fetched, skipped");
            continue;
        }
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("p");
        std::fs::create_dir_all(&root).unwrap();
        ok(&root, &["init"]);
        let t = std::time::Instant::now();
        let a = ok(&root, &["import", "design", prj.to_str().unwrap()]);
        println!("{set}: imported in {:?}", t.elapsed());
        let iname = a["name"].as_str().unwrap().to_owned();
        let board = a["boards"].as_array().unwrap().first().cloned();
        let check = board
            .as_ref()
            .map_or((0, 0), |b| drc_counts(&root, b.as_str().unwrap()));
        got.push_str(&block_of(&format!("altium {set}"), &a, check).replacen("project ", "", 1));
        // What the board check finds, by code: opens and shorts would
        // show a track or via the import lost (printed, not asserted:
        // the manifest holds the totals).
        if let Some(b) = board.as_ref().and_then(|b| b.as_str()) {
            let codes = drc_codes(&root, b);
            println!(
                "{set}: board check by code: {}",
                codes
                    .iter()
                    .map(|(c, n)| format!("{c}={n}"))
                    .collect::<Vec<_>>()
                    .join(" ")
            );
        }
        let (code, c) = ryueda(&root, &["import", "check", &iname]);
        if code != 0 {
            failed.push(format!("{set}: import check: {c}"));
        }
        let u = ok(&root, &["import", "update", &iname]);
        if u["revision"] != a["revision"] {
            failed.push(format!(
                "{set}: an update of the unchanged source wrote: {u}"
            ));
        }
        // Schematic against board.
        if board.is_some() {
            let design = a["design"].as_str().unwrap();
            let nl = ok(&root, &["netlist", design]);
            // The board the import took: the one named as the project, or
            // the only one.
            let stem = prj
                .file_stem()
                .unwrap()
                .to_string_lossy()
                .to_ascii_lowercase();
            let boards: Vec<&(String, String, String)> = lines
                .iter()
                .filter(|l| &l.0 == set && l.1.to_ascii_lowercase().ends_with(".pcbdoc"))
                .collect();
            let pick = if boards.len() == 1 {
                boards[0]
            } else {
                boards
                    .iter()
                    .find(|l| {
                        Path::new(&l.1)
                            .file_stem()
                            .is_some_and(|s| s.to_string_lossy().to_ascii_lowercase() == stem)
                    })
                    .copied()
                    .unwrap_or(boards[0])
            };
            let (sn, bn) = (
                design_netlist(&nl),
                board_netlist(&dir.join(set).join(&pick.1)),
            );
            let differs = netlist_differs(&sn, &bn);
            if std::env::var_os("RYUEDA_DETAIL").is_some() {
                let (a, b) = (partition(&sn), partition(&bn));
                let n = std::env::var("RYUEDA_DETAIL")
                    .ok()
                    .and_then(|n| n.parse().ok())
                    .unwrap_or(8);
                for p in differs.iter().take(n) {
                    println!("  {p}: ours {:?}\n      board {:?}", a.get(p), b.get(p));
                }
            }
            let allowed = KNOWN_ALTIUM.iter().find(|k| k.0 == set);
            println!("{set}: {} pins differ from the board's", differs.len());
            match allowed {
                Some((_, n, why)) if differs.len() <= *n => {
                    println!("{set}: known ({why})");
                }
                _ if differs.is_empty() => {}
                _ => failed.push(format!(
                    "{set}: {} pins on another net than the board's: {:?}",
                    differs.len(),
                    differs.iter().take(12).collect::<Vec<_>>()
                )),
            }
        }
    }
    let path = here().join("tests/import/altium-projects.txt");
    let head = "# ryueda's Altium project corpus (tests/import_corpus.rs,\n\
                # pinned_altium_projects_import_check_and_update_clean): a block per\n\
                # set, written by `UPDATE_MANIFEST=1`: the files the import wrote by\n\
                # kind, its notes by code, the rules it left out by kind\n\
                # and reason, and its board's DRC counts.\n\n";
    if std::env::var_os("UPDATE_MANIFEST").is_some() {
        std::fs::write(&path, format!("{head}{got}")).unwrap();
    } else {
        let want = std::fs::read_to_string(&path).unwrap_or_default();
        let want = want.strip_prefix(head).unwrap_or(&want);
        assert_eq!(
            got, want,
            "tests/import/altium-projects.txt is out of step: UPDATE_MANIFEST=1 and review"
        );
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// The import's via-in-pad rule alone (`drc::via_in_pad_of`, ryueda 23.C)
/// finds what the whole check finds, byte for byte: the same
/// `drc_via_in_pad` findings, IDs and waivers. Checked on pinned Altium
/// boards whose vias in pads the import waived: once as imported (every
/// one waived), and once with the waivers taken out.
#[test]
#[ignore = "needs scripts/fetch-import-corpus.sh: run in release once fetched"]
fn the_via_in_pad_rule_alone_finds_what_the_whole_check_does() {
    let dir = corpus().join("altium-projects");
    let lines = altium_project_lines();
    let mut checked = 0;
    for set in ["mirocard", "us-plus-cpm"] {
        let Some(l) = lines
            .iter()
            .find(|l| l.0 == set && l.1.to_ascii_lowercase().ends_with(".prjpcb"))
        else {
            panic!("{set} isn't pinned");
        };
        let prj = dir.join(set).join(&l.1);
        if !prj.is_file() {
            if std::env::var_os("RYUEDA_REQUIRE_ALTIUM").is_some() {
                panic!("no {}: run scripts/fetch-import-corpus.sh", prj.display());
            }
            println!("{set}: not fetched, skipped");
            continue;
        }
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("p");
        std::fs::create_dir_all(&root).unwrap();
        ok(&root, &["init"]);
        let a = ok(&root, &["import", "design", prj.to_str().unwrap()]);
        let board = a["boards"][0].as_str().unwrap().to_owned();
        let rules = root.join("boards").join(&board).join("rules.json");
        let same = |waived: bool| {
            let p = ryueda::project::Project::load(&root).unwrap();
            let b = p
                .boards
                .iter()
                .find(|(k, _)| k.as_str() == board)
                .unwrap()
                .1;
            let whole: Vec<_> = ryueda::board::drc::check(&p, b)
                .unwrap()
                .findings
                .into_iter()
                .filter(|f| f.code == ryueda::error::Code::DrcViaInPad)
                .collect();
            let shapes = ryueda::board::shapes::build(&p, b).unwrap();
            let alone = ryueda::board::drc::via_in_pad_of(&p, b, &shapes).unwrap();
            assert!(!whole.is_empty(), "{set}: no via in a pad");
            assert!(
                whole.iter().all(|f| f.waived.is_some() == waived),
                "{set}: {whole:#?}"
            );
            assert_eq!(alone, whole, "{set}, waived {waived}");
        };
        same(true);
        let mut r: Value = serde_json::from_str(&std::fs::read_to_string(&rules).unwrap()).unwrap();
        r.as_object_mut().unwrap().remove("waivers");
        std::fs::write(&rules, serde_json::to_string_pretty(&r).unwrap()).unwrap();
        same(false);
        checked += 1;
    }
    println!("{checked} boards checked");
}

/// Every `altium` line's set, in order, each once.
fn altium_sets() -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for l in std::fs::read_to_string(here().join("tests/import/pinned.txt"))
        .unwrap()
        .lines()
    {
        if let Some(set) = l
            .strip_prefix("altium ")
            .and_then(|r| r.split_whitespace().next())
            && !out.iter().any(|s| s == set)
        {
            out.push(set.to_owned());
        }
    }
    out
}

/// The pinned Altium libraries (ryueda 11.C), fetched by
/// `scripts/fetch-import-corpus.sh`: each set's files imported together
/// into a new project with `import altium`, no file refused, and the
/// objects written, items refused and notices by code matching
/// `tests/import/altium-manifest.txt` (`UPDATE_MANIFEST=1` writes it;
/// review). Without the corpus it says so and passes, unless
/// `RYUEDA_REQUIRE_ALTIUM=1`.
#[test]
#[ignore = "needs scripts/fetch-import-corpus.sh: run in release once fetched"]
fn pinned_altium_libraries_import() {
    let dir = corpus().join("altium");
    let require = std::env::var("RYUEDA_REQUIRE_ALTIUM").is_ok_and(|v| v == "1");
    if !dir.is_dir() {
        assert!(
            !require,
            "no {}: run scripts/fetch-import-corpus.sh",
            dir.display()
        );
        println!("no {}: run scripts/fetch-import-corpus.sh", dir.display());
        return;
    }
    let mut got = String::new();
    for set in altium_sets() {
        let sdir = dir.join(&set);
        let mut files: Vec<String> = std::fs::read_dir(&sdir)
            .unwrap_or_else(|_| panic!("no {}: run scripts/fetch-import-corpus.sh", sdir.display()))
            .flatten()
            .map(|e| e.path().to_string_lossy().into_owned())
            .collect();
        files.sort();
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("p");
        std::fs::create_dir_all(&root).unwrap();
        ok(&root, &["init"]);
        let mut args = vec!["import", "altium"];
        args.extend(files.iter().map(String::as_str));
        let t = std::time::Instant::now();
        let a = ok(&root, &args);
        println!("{set}: imported in {:?}", t.elapsed());
        let count = |k: &str| -> usize {
            ["added", "updated"]
                .iter()
                .map(|w| a[k][w].as_array().map_or(0, Vec::len))
                .sum::<usize>()
                + a[k]["unchanged"].as_u64().unwrap_or(0) as usize
        };
        let by_code = |list: &Value, key: &str| -> String {
            let mut m: BTreeMap<String, usize> = BTreeMap::new();
            for x in list.as_array().into_iter().flatten() {
                *m.entry(x[key].as_str().unwrap_or("?").to_owned())
                    .or_default() += 1;
            }
            if m.is_empty() {
                return "none".to_owned();
            }
            m.iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join(" ")
        };
        let refused: Value = a["refused"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| json!({"code": r["error"]["code"]}))
            .collect();
        for r in a["refused"].as_array().unwrap() {
            println!(
                "{set}: refused {} {}: {}",
                r["kind"], r["item"], r["error"]["message"]
            );
        }
        got.push_str(&format!(
            "altium {set}\n  symbols {} footprints {} components {} models {}\n  refused {}\n  notices {}\n",
            count("symbols"),
            count("footprints"),
            count("components"),
            a["models"]["added"].as_array().map_or(0, Vec::len),
            by_code(&refused, "code"),
            by_code(&a["notices"], "code"),
        ));
    }
    let path = here().join("tests/import/altium-manifest.txt");
    let head = "# ryueda's pinned Altium libraries (tests/import_corpus.rs,\n\
                # pinned_altium_libraries_import): a block per set, written by\n\
                # `UPDATE_MANIFEST=1`: the objects written by kind, the items refused\n\
                # and the notices, each by code.\n\n";
    if std::env::var_os("UPDATE_MANIFEST").is_some() {
        std::fs::write(&path, format!("{head}{got}")).unwrap();
    } else {
        let want = std::fs::read_to_string(&path).unwrap_or_default();
        let want = want.strip_prefix(head).unwrap_or(&want);
        assert_eq!(
            got, want,
            "tests/import/altium-manifest.txt is out of step: UPDATE_MANIFEST=1 and review"
        );
    }
}

/// Every `altium-project` line: its set, path (spaces as written) and
/// licence.
fn altium_project_lines() -> Vec<(String, String, String)> {
    std::fs::read_to_string(here().join("tests/import/pinned.txt"))
        .unwrap()
        .lines()
        .filter_map(|l| l.strip_prefix("altium-project "))
        .map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            (f[0].to_owned(), f[3].replace("%20", " "), f[4].to_owned())
        })
        .collect()
}

/// ryueda 25.A's bar on real boards (#2055): limesdr-usb (Altium, 1,395
/// vias leaving unused copper out) and zuken-t4 (IPC-2581), imported, then
/// four judged writes of a hole off the board through a warm daemon. Such
/// a write reaches no copper, so each takes under 1 s with
/// `RYUEDA_BARS=1` (Q2437), ten times that without, and none assembles
/// the board whole. A miss prints the stages over 5 ms.
///
/// ```sh
/// RYUEDA_BARS=1 RYUEDA_REQUIRE_ALTIUM=1 RYUEDA_REQUIRE_IPC2581=1 cargo test -p ryueda --release --test import_corpus -- --ignored pinned_judged_writes --nocapture
/// ```
#[test]
#[ignore = "needs scripts/fetch-import-corpus.sh: run in release once fetched"]
fn pinned_judged_writes() {
    let prj = altium_project_lines()
        .into_iter()
        .find(|l| l.0 == "limesdr-usb" && l.1.to_ascii_lowercase().ends_with(".prjpcb"))
        .map(|l| corpus().join("altium-projects").join(l.0).join(l.1))
        .expect("limesdr-usb is pinned");
    let cvg = ipc2581_sets()
        .into_iter()
        .find(|x| x.0 == "zuken-t4")
        .map(|x| x.1)
        .expect("zuken-t4 is pinned");
    let strict = std::env::var("RYUEDA_BARS").is_ok_and(|v| v == "1");
    let bar = std::time::Duration::from_secs(if strict { 1 } else { 10 });
    let mut missed = Vec::new();
    for (set, file, require) in [
        ("limesdr-usb", prj, "RYUEDA_REQUIRE_ALTIUM"),
        ("zuken-t4", cvg, "RYUEDA_REQUIRE_IPC2581"),
    ] {
        if !file.is_file() {
            if std::env::var(require).is_ok_and(|v| v == "1") {
                panic!("no {}: run scripts/fetch-import-corpus.sh", file.display());
            }
            println!("{set}: not fetched, skipped");
            continue;
        }
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("p");
        std::fs::create_dir_all(&root).unwrap();
        ok(&root, &["init"]);
        let a = ok(&root, &["import", "design", file.to_str().unwrap()]);
        let board = a["boards"][0].as_str().unwrap().to_owned();
        let profile = tmp.path().join("profile.txt");
        // Through the project's daemon, its stages in `profile`.
        let warm = |args: &[&str]| -> Value {
            let out = Command::cargo_bin("ryueda")
                .unwrap()
                .current_dir(&root)
                .env_remove("RYUEDA_NO_DAEMON")
                .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
                .env("RYUEDA_RUNTIME_DIR", tmp.path().join("run"))
                .env("RYUEDA_CONFIG_DIR", tmp.path().join("config"))
                .env("RYUEDA_IDLE_TIMEOUT", "120")
                .env("RYUEDA_PROFILE", &profile)
                .args(args)
                .output()
                .unwrap();
            serde_json::from_slice(&out.stdout).unwrap()
        };
        // Its own findings fail the check: only the daemon's warmth is
        // wanted here.
        warm(&["board", "drc", &board, "--brief"]);
        for i in 0..4 {
            std::fs::write(&profile, "").unwrap();
            let at = format!("-900,-90{i}");
            let t = std::time::Instant::now();
            let v = warm(&[
                "board",
                "hole",
                "add",
                &board,
                "--at",
                &at,
                "--drill",
                "1",
                "--allow-errors",
            ]);
            let took = t.elapsed();
            assert_eq!(v["ok"], true, "{set}: hole {i}: {v}");
            println!("{set}: off-board hole write {i}: {took:?}");
            let stages = std::fs::read_to_string(&profile).unwrap();
            assert!(
                stages.contains(" live.assemble "),
                "{set}: write {i} wasn't judged by the daemon: {stages}"
            );
            assert!(
                !stages.contains("live.assemble_whole"),
                "{set}: write {i} assembled the board whole"
            );
            if took >= bar {
                for l in stages.lines() {
                    let ms = l.rsplit(' ').next().and_then(|x| x.parse::<f64>().ok());
                    if ms.is_some_and(|x| x > 5.0) {
                        println!("  {l}");
                    }
                }
                missed.push(format!("{set}: write {i}: {took:?} against {bar:?}"));
            }
        }
        warm(&["daemon", "stop"]);
    }
    assert!(missed.is_empty(), "{}", missed.join("\n"));
}

/// Each pinned Altium project set has one `.PrjPcb`, and (once fetched)
/// every sheet and board it names is pinned too (ryueda 11.D).
/// The Cadence lines (ryueda 11.E): kind, set, and the rest.
fn cadence_lines() -> Vec<(String, String, Vec<String>)> {
    std::fs::read_to_string(here().join("tests/import/pinned.txt"))
        .unwrap()
        .lines()
        .filter_map(|l| {
            let mut w = l.split_whitespace();
            let kind = w.next()?;
            ["ipc2581", "ipc2581-zip", "edif", "kicad-pair"]
                .contains(&kind)
                .then(|| {
                    (
                        kind.to_owned(),
                        w.next().unwrap_or("").to_owned(),
                        w.map(str::to_owned).collect(),
                    )
                })
        })
        .collect()
}

#[test]
fn cadence_lines_are_whole() {
    let lines = cadence_lines();
    let hex = |s: &str| {
        s.len() == 64
            && s.bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    };
    let commit = |s: &str| s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit());
    for (kind, set, rest) in &lines {
        assert!(!set.is_empty(), "{kind}: no set");
        match kind.as_str() {
            "ipc2581-zip" => {
                let [url, zhash, member, mhash, terms] = &rest[..] else {
                    panic!("{kind} {set}: {rest:?}")
                };
                assert!(
                    url.starts_with("https://www.ipc2581.com/wp-content/uploads/")
                        && url.ends_with(".zip"),
                    "{set}: {url}"
                );
                assert!(hex(zhash) && hex(mhash) && !member.is_empty(), "{set}");
                assert_eq!(terms, "consortium-test-case", "{set}");
            }
            _ => {
                let [repo, sha, path, licence, hash] = &rest[..] else {
                    panic!("{kind} {set}: {rest:?}")
                };
                assert!(
                    repo.contains('/') && commit(sha) && hex(hash),
                    "{kind} {set}"
                );
                assert!(
                    !path.contains(' ') && !licence.is_empty(),
                    "{kind} {set}: {path}"
                );
            }
        }
    }
    let sets = |k: &str| {
        lines
            .iter()
            .filter(|l| l.0 == k)
            .map(|l| l.1.clone())
            .collect::<BTreeSet<_>>()
    };
    assert!(sets("ipc2581").len() + sets("ipc2581-zip").len() >= 12);
    // A KiCad pair is a board and its IPC-2581, each set.
    for s in sets("kicad-pair") {
        let paths: Vec<&String> = lines
            .iter()
            .filter(|l| l.0 == "kicad-pair" && l.1 == s)
            .map(|l| &l.2[2])
            .collect();
        assert!(
            paths.iter().any(|p| p.ends_with(".kicad_pcb"))
                && paths.iter().any(|p| p.ends_with(".xml")),
            "{s}"
        );
    }
    assert!(sets("edif").contains("clay"));
}

/// A pinned Cadence set's file: where the fetch put it.
fn cadence_file(set: &str, path: &str) -> PathBuf {
    let name = Path::new(path)
        .file_name()
        .unwrap()
        .to_string_lossy()
        .replace("%20", " ");
    corpus().join("cadence").join(set).join(name)
}

/// The IPC-2581 sets the manifest covers, each with its file (testcase1
/// is the bars' alone).
fn ipc2581_sets() -> Vec<(String, PathBuf)> {
    cadence_lines()
        .into_iter()
        .filter_map(|(kind, set, rest)| match kind.as_str() {
            "ipc2581" => Some((set.clone(), cadence_file(&set, &rest[2]))),
            "ipc2581-zip" if set != "testcase1" => {
                Some((set.clone(), cadence_file(&set, &rest[2])))
            }
            _ => None,
        })
        .collect()
}

/// A board's model read by the library: each designator's place, side
/// and turn, and its pins' partition (pins as `designator.pin`).
#[allow(clippy::type_complexity)]
fn ipc_model(
    file: &Path,
) -> (
    BTreeMap<String, ([i64; 2], bool, i64)>,
    BTreeSet<BTreeSet<String>>,
) {
    let (m, _) = ryueda::ipc2581::read(file, &ryu_session::job::Job::default()).unwrap();
    let d = m.design.as_ref().unwrap();
    let root = &d.blocks[&d.root];
    let b = m.boards.values().next().unwrap();
    let mut places = BTreeMap::new();
    let mut nets: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (k, c) in &root.components {
        if let Some(pl) = b.placements.get(&vec![k.clone()]) {
            places.insert(
                c.refdes.clone(),
                (pl.at, pl.side.is_top(), pl.rotation_mdeg),
            );
        }
        for (pin, to) in &c.pins {
            if matches!(to, ryueda::import::model::To::Nc) {
                continue;
            }
            nets.entry(format!("{to:?}"))
                .or_default()
                .insert(format!("{}.{pin}", c.refdes));
        }
    }
    (places, nets.into_values().collect())
}

/// IPC-2581 boards whose `PhyNet`s and import differ, each with how many
/// pins may differ and why.
const KNOWN_IPC2581: &[(&str, usize, &str)] = &[];

/// The file's own physical netlist: each `PhyNet`'s pins (`designator.pin`),
/// a pin being one whose pad (a set's pad naming it) lies within half a
/// mil of one of the net's `PhyNetPoint`s on the point's layer. `None`
/// when the file writes no `PhyNet` (Zuken's, KiCad's).
fn phy_netlist(text: &str) -> Option<Vec<BTreeSet<String>>> {
    use ryu_ipc2581::parse::{Units, length};
    let doc = ryu_ipc2581::parse::parse(text).unwrap();
    if doc.step.phy_nets == 0 {
        return None;
    }
    let xml = roxmltree::Document::parse_with_options(
        text,
        roxmltree::ParsingOptions {
            nodes_limit: u32::MAX,
            ..Default::default()
        },
    )
    .unwrap();
    let units = xml
        .descendants()
        .find(|n| n.has_tag_name("CadHeader"))
        .and_then(|n| n.attribute("units"))
        .and_then(Units::from_attr)
        .unwrap_or(Units::Millimeter);
    // Each layer's pin pads by a coarse grid cell.
    const NEAR: i64 = 12_701;
    let cell = |p: [i64; 2]| (p[0].div_euclid(NEAR), p[1].div_euclid(NEAR));
    type Cells = BTreeMap<(String, (i64, i64)), Vec<([i64; 2], String)>>;
    let mut pads: Cells = BTreeMap::new();
    for f in &doc.step.features {
        for s in &f.sets {
            for p in &s.pads {
                if let Some((c, pin)) = &p.pin
                    && !c.is_empty()
                {
                    pads.entry((f.layer.clone(), cell(p.at)))
                        .or_default()
                        .push((p.at, format!("{c}.{pin}")));
                }
            }
        }
    }
    let mut out = Vec::new();
    for net in xml.descendants().filter(|n| n.has_tag_name("PhyNet")) {
        let mut pins = BTreeSet::new();
        for pt in net.children().filter(|n| n.has_tag_name("PhyNetPoint")) {
            let mut r = (0, 0);
            let (Some(x), Some(y), Some(layer)) = (
                pt.attribute("x")
                    .and_then(|v| length(v, units, &mut r).ok()),
                pt.attribute("y")
                    .and_then(|v| length(v, units, &mut r).ok()),
                pt.attribute("layerRef"),
            ) else {
                continue;
            };
            let (cx, cy) = cell([x, y]);
            for dx in -1..=1 {
                for dy in -1..=1 {
                    for (at, pin) in pads
                        .get(&(layer.to_owned(), (cx + dx, cy + dy)))
                        .into_iter()
                        .flatten()
                    {
                        if (at[0] - x).abs() <= NEAR && (at[1] - y).abs() <= NEAR {
                            pins.insert(pin.clone());
                        }
                    }
                }
            }
        }
        if !pins.is_empty() {
            out.push(pins);
        }
    }
    Some(out)
}

/// Revisions of one board known to differ: the set, the designator
/// prefix of the parts it leaves out, and why.
const KNOWN_REVISIONS: &[(&str, &str, &str)] = &[
    (
        "testcase3-c",
        "OR",
        "revision C writes no part-less mechanical symbol (OR1, the SHIELD); A and B do",
    ),
    (
        "testcase5-c",
        "OR",
        "revision C writes no part-less mechanical symbol (OR1 to OR7, the WEEE marks and logos); A and B do",
    ),
];

/// The pinned IPC-2581 boards (ryueda 11.E): each imported with its check
/// clean and an update writing nothing, against
/// tests/import/ipc2581-manifest.txt; and testcase3's and testcase5's
/// revisions A, B and C read alike (designators' places within inch
/// rounding, sides, turns, and pin partitions).
#[test]
#[ignore = "needs scripts/fetch-import-corpus.sh: run in release once fetched"]
fn pinned_ipc2581_boards_import_check_and_update_clean() {
    let mut got = String::new();
    let mut failed = Vec::new();
    let only = std::env::var("RYUEDA_IPC2581_SET").ok();
    for (set, file) in ipc2581_sets() {
        if only.as_ref().is_some_and(|o| *o != set) {
            continue;
        }
        if !file.is_file() {
            if std::env::var_os("RYUEDA_REQUIRE_IPC2581").is_some() {
                panic!("no {}: run scripts/fetch-import-corpus.sh", file.display());
            }
            println!("{set}: not fetched, skipped");
            continue;
        }
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("p");
        std::fs::create_dir_all(&root).unwrap();
        ok(&root, &["init"]);
        let t = std::time::Instant::now();
        let a = ok(&root, &["import", "design", file.to_str().unwrap()]);
        println!("{set}: imported in {:?}", t.elapsed());
        let iname = a["name"].as_str().unwrap().to_owned();
        let board = a["boards"][0].as_str().unwrap().to_owned();
        got.push_str(&block_of(
            &format!("ipc2581 {set}"),
            &a,
            drc_counts(&root, &board),
        ));
        let codes = drc_codes(&root, &board);
        println!(
            "{set}: board check by code: {}",
            codes
                .iter()
                .map(|(c, n)| format!("{c}={n}"))
                .collect::<Vec<_>>()
                .join(" ")
        );
        let (code, c) = ryueda(&root, &["import", "check", &iname]);
        if code != 0 {
            failed.push(format!("{set}: import check: {c}"));
        }
        // Its planes came in with no copper (#2477): the reference check is
        // off, and DRC and `import check` go on saying so.
        let off = json!(["drc_reference_void"]);
        if set == "testcase10" {
            let (_, v) = ryueda(&root, &["board", "drc", &board]);
            let r = [&v["result"], &v["error"]["details"]["report"]];
            assert!(r.iter().any(|r| r["off"] == off), "{v}");
            assert_eq!(c["result"]["off"][&board], off, "{c}");
        } else {
            assert_eq!(c["result"]["off"], Value::Null, "{set}: {c}");
        }
        let u = ok(&root, &["import", "update", &iname]);
        if u["revision"] != a["revision"] {
            failed.push(format!(
                "{set}: an update of the unchanged source wrote: {u}"
            ));
        }
        // The oracle: the file's PhyNets against the import's nets.
        match phy_netlist(&std::fs::read_to_string(&file).unwrap()) {
            None => println!("{set}: no PhyNet: its nets go unchecked"),
            Some(phy) => {
                let ours: Vec<BTreeSet<String>> = ipc_model(&file).1.into_iter().collect();
                let theirs = partition(&phy);
                let shared = partition(&ours)
                    .keys()
                    .filter(|k| theirs.contains_key(*k))
                    .count();
                let d = netlist_differs(&ours, &phy);
                println!(
                    "{set}: {} PhyNets, {shared} pins on both sides, {} differ",
                    phy.len(),
                    d.len()
                );
                for p in d.iter().take(8) {
                    println!("  {p}: ours {:?}", partition(&ours).get(p));
                }
                let allowed = KNOWN_IPC2581.iter().find(|k| k.0 == set).map_or(0, |k| k.1);
                if shared == 0 || d.len() > allowed {
                    failed.push(format!(
                        "{set}: {} of {shared} pins' nets differ from its PhyNets",
                        d.len()
                    ));
                }
            }
        }
    }
    if only.is_none() {
        for board in ["testcase3", "testcase5"] {
            let files: Vec<(String, PathBuf)> = ["a", "b", "c"]
                .iter()
                .map(|r| {
                    let set = format!("{board}-{r}");
                    let f = ipc2581_sets().into_iter().find(|s| s.0 == set).unwrap().1;
                    (set, f)
                })
                .filter(|(_, f)| f.is_file())
                .collect();
            if files.len() < 3 {
                continue;
            }
            let models: Vec<_> = files.iter().map(|(_, f)| ipc_model(f)).collect();
            for (i, (set, _)) in files.iter().enumerate().skip(1) {
                let (want, got_) = (&models[0], &models[i]);
                let mut moved = Vec::new();
                let left_out = KNOWN_REVISIONS
                    .iter()
                    .find(|k| k.0 == set.as_str())
                    .map(|k| k.1);
                for (r, (at, top, rot)) in &want.0 {
                    match got_.0.get(r) {
                        None if left_out.is_some_and(|p| r.starts_with(p)) => {}
                        Some((a, t, ro))
                            if (a[0] - at[0]).abs() <= 25_400
                                && (a[1] - at[1]).abs() <= 25_400
                                && t == top
                                && ro == rot => {}
                        other => moved.push(format!("{r}: {:?} against {other:?}", (at, top, rot))),
                    }
                }
                // Pins compared on both sides, so a part one revision
                // leaves out doesn't count twice.
                let (w, g): (Vec<_>, Vec<_>) = (
                    want.1.iter().cloned().collect(),
                    got_.1.iter().cloned().collect(),
                );
                let parts = (want.1.len(), got_.1.len(), netlist_differs(&w, &g).len());
                println!(
                    "{set} against {}: {} parts differ, nets {} and {}, {} pins' nets differ",
                    files[0].0,
                    moved.len(),
                    parts.0,
                    parts.1,
                    parts.2
                );
                for m in moved.iter().take(5) {
                    println!("  {m}");
                }
                if !moved.is_empty() || parts.2 > 0 {
                    failed.push(format!(
                        "{set}: {} parts and {} pins' nets differ from {}",
                        moved.len(),
                        parts.2,
                        files[0].0
                    ));
                }
            }
        }
    }
    let path = here().join("tests/import/ipc2581-manifest.txt");
    let head = "# ryueda's IPC-2581 corpus (tests/import_corpus.rs,\n\
                # pinned_ipc2581_boards_import_check_and_update_clean): a block per\n\
                # set, written by `UPDATE_MANIFEST=1`: the files the import wrote by\n\
                # kind, its notes by code, the rules it left out by kind\n\
                # and reason, and its board's DRC counts.\n\n";
    if only.is_none() {
        if std::env::var_os("UPDATE_MANIFEST").is_some() {
            std::fs::write(&path, format!("{head}{got}")).unwrap();
        } else {
            let want = std::fs::read_to_string(&path).unwrap_or_default();
            let want = want.strip_prefix(head).unwrap_or(&want);
            assert_eq!(
                got, want,
                "tests/import/ipc2581-manifest.txt is out of step: UPDATE_MANIFEST=1 and review"
            );
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// A board read through the import model, for comparing two reads of
/// one board: each designator's place, side and turn; its pins'
/// partition; per copper layer its tracks' count and summed length; its
/// vias by place and drill; its pours by layer and the pins of their net.
#[derive(Debug, Default)]
struct Summary {
    places: BTreeMap<String, ([i64; 2], bool, i64)>,
    nets: Vec<BTreeSet<String>>,
    tracks: BTreeMap<String, (usize, f64)>,
    vias: BTreeSet<([i64; 2], i64)>,
    pours: BTreeSet<(String, BTreeSet<String>)>,
}

fn summary(m: &ryueda::import::model::Import) -> Summary {
    use ryueda::board::file::Op;
    use ryueda::import::model::{NetRef, To};
    let d = m.design.as_ref().unwrap();
    let b = m.boards.values().next().unwrap();
    let mut s = Summary::default();
    let mut refdes = BTreeMap::new();
    let mut nets: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    // Every occurrence: its path from the root (instances, then the
    // component), its designator (the root-most instance's override, else
    // its own) and each pin's net resolved up through instance ports to
    // the net or rail it is at the root (a net by its block's path).
    #[allow(clippy::too_many_arguments)]
    fn walk(
        d: &ryueda::import::model::Design,
        block: &ryueda::import::model::Key,
        path: &[ryueda::import::model::Key],
        ports: &BTreeMap<ryueda::import::model::Key, Option<String>>,
        overrides: &[(usize, &BTreeMap<Vec<ryueda::import::model::Key>, String>)],
        refdes: &mut BTreeMap<Vec<ryueda::import::model::Key>, String>,
        nets: &mut BTreeMap<String, BTreeSet<String>>,
    ) {
        let b = &d.blocks[block];
        // `ports` also holds a bus port's member nets (plan 18.C), each by
        // its net's key: what the parent's bus member in its place is.
        let node = |to: &To| -> Option<String> {
            match to {
                To::Net(k) => ports
                    .get(k)
                    .cloned()
                    .unwrap_or_else(|| Some(format!("{path:?}/{k:?}"))),
                To::Rail(r) => Some(format!("rail {r}")),
                To::Port(p) => ports.get(p).cloned().flatten(),
                To::Bus(_) | To::Harness(_) | To::Nc => None,
            }
        };
        for (k, c) in &b.components {
            let mut full = path.to_vec();
            full.push(k.clone());
            let r = overrides
                .iter()
                .find_map(|(at, o)| o.get(&full[*at..]).cloned())
                .unwrap_or_else(|| c.refdes.clone());
            for (pin, to) in &c.pins {
                if let Some(n) = node(to) {
                    nets.entry(n).or_default().insert(format!("{r}.{pin}"));
                }
            }
            refdes.insert(full, r);
        }
        for (k, i) in &b.instances {
            let mut full = path.to_vec();
            full.push(k.clone());
            let mut inner: BTreeMap<_, _> = i
                .ports
                .iter()
                .map(|(p, to)| (p.clone(), node(to)))
                .collect();
            let child = &d.blocks[&i.of];
            for (p, to) in &i.ports {
                if let (To::Bus(pb), Some(cb)) =
                    (to, child.ports.get(p).and_then(|x| x.bus.as_ref()))
                {
                    for (cn, pn) in child.buses[cb].nets.iter().zip(&b.buses[pb].nets) {
                        inner.insert(cn.clone(), node(&To::Net(pn.clone())));
                    }
                }
                // A harness port's leaves likewise, by leaf.
                if let (To::Harness(ph), Some(ch)) =
                    (to, child.ports.get(p).and_then(|x| x.bus.as_ref()))
                {
                    for (leaf, cn) in &child.harnesses[ch].bind {
                        if let Some(pn) = b.harnesses[ph].bind.get(leaf) {
                            inner.insert(cn.clone(), node(&To::Net(pn.clone())));
                        }
                    }
                }
            }
            let mut o = overrides.to_vec();
            o.push((full.len(), &i.overrides));
            walk(d, &i.of, &full, &inner, &o, refdes, nets);
        }
    }
    walk(
        d,
        &d.root,
        &[],
        &BTreeMap::new(),
        &[],
        &mut refdes,
        &mut nets,
    );
    for (path, pl) in &b.placements {
        if let Some(r) = refdes.get(path) {
            s.places.insert(
                r.clone(),
                (
                    pl.at,
                    pl.side.is_top(),
                    pl.rotation_mdeg.rem_euclid(360_000),
                ),
            );
        }
    }
    // A net reference as the pins of its net (a rail's own name when it
    // holds none).
    let pins_of = |n: &NetRef| -> BTreeSet<String> {
        match n {
            NetRef::Pad(path, pin) => {
                let r = refdes.get(path).cloned().unwrap_or_default();
                let p = format!("{r}.{pin}");
                nets.values()
                    .find(|v| v.contains(&p))
                    .cloned()
                    .unwrap_or_else(|| BTreeSet::from([p]))
            }
            NetRef::Rail(r) => nets
                .get(&format!("rail {r}"))
                .cloned()
                .unwrap_or_else(|| BTreeSet::from([format!("rail {r}")])),
        }
    };
    let dist =
        |a: [i64; 2], b: [i64; 2]| ryu_math::hypot((a[0] - b[0]) as f64, (a[1] - b[1]) as f64);
    for (_, t) in b.tracks.values() {
        let mut len = 0.0;
        for w in t.points.windows(2) {
            len += dist(w[0], w[1]);
        }
        if let Some(p) = &t.path {
            let mut at = p.start;
            for e in &p.edges {
                match e {
                    Op::Line { to } => {
                        len += dist(at, *to);
                        at = *to;
                    }
                    Op::Arc { mid, to } => {
                        // The arc through three points: its angle about
                        // the circle's centre times its radius.
                        let (a, m_, c) = (at, *mid, *to);
                        let (ax, ay, bx, by, cx, cy) = (
                            a[0] as f64,
                            a[1] as f64,
                            m_[0] as f64,
                            m_[1] as f64,
                            c[0] as f64,
                            c[1] as f64,
                        );
                        let dd = 2.0 * (ax * (by - cy) + bx * (cy - ay) + cx * (ay - by));
                        if dd.abs() < 1e-6 {
                            len += dist(a, c);
                        } else {
                            let sq = |x: f64, y: f64| x * x + y * y;
                            let ux = (sq(ax, ay) * (by - cy)
                                + sq(bx, by) * (cy - ay)
                                + sq(cx, cy) * (ay - by))
                                / dd;
                            let uy = (sq(ax, ay) * (cx - bx)
                                + sq(bx, by) * (ax - cx)
                                + sq(cx, cy) * (bx - ax))
                                / dd;
                            let r = ryu_math::hypot(ax - ux, ay - uy);
                            let ang = |x: f64, y: f64| ryu_math::atan2(y - uy, x - ux);
                            let tau = std::f64::consts::TAU;
                            let (t0, t1, t2) = (ang(ax, ay), ang(bx, by), ang(cx, cy));
                            let ccw = |from: f64, to: f64| (to - from).rem_euclid(tau);
                            let sweep = if ccw(t0, t1) <= ccw(t0, t2) {
                                ccw(t0, t2)
                            } else {
                                tau - ccw(t0, t2)
                            };
                            len += r * sweep;
                        }
                        at = *to;
                    }
                }
            }
        }
        let e = s.tracks.entry(format!("{:?}", t.layer)).or_default();
        e.0 += 1;
        e.1 += len;
    }
    for (_, v) in b.vias.values() {
        s.vias.insert((v.at, v.drill_nm));
    }
    for (n, p) in b.pours.values() {
        s.pours.insert((format!("{:?}", p.layer), pins_of(n)));
    }
    s.nets = nets.into_values().collect();
    s
}

/// What a KiCad board read directly and through its IPC-2581 export
/// differ in, each named.
fn summaries_differ(kicad: &Summary, ipc: &Summary) -> Vec<String> {
    let mut out = Vec::new();
    for (r, (at, top, rot)) in &kicad.places {
        match ipc.places.get(r) {
            Some((a, t, ro))
                if (a[0] - at[0]).abs() <= 1_000
                    && (a[1] - at[1]).abs() <= 1_000
                    && t == top
                    && ro == rot => {}
            other => out.push(format!(
                "{r}: placed {:?}, through IPC-2581 {other:?}",
                (at, top, rot)
            )),
        }
    }
    for r in ipc.places.keys().filter(|r| !kicad.places.contains_key(*r)) {
        out.push(format!("{r}: only through IPC-2581"));
    }
    for p in netlist_differs(&kicad.nets, &ipc.nets) {
        out.push(format!("pin {p}: its net differs"));
    }
    let layers: BTreeSet<&String> = kicad.tracks.keys().chain(ipc.tracks.keys()).collect();
    for l in layers {
        let (a, b) = (
            kicad.tracks.get(l).copied().unwrap_or_default(),
            ipc.tracks.get(l).copied().unwrap_or_default(),
        );
        if a.0 != b.0 || (a.1 - b.1).abs() > 1_000.0 * a.0.max(1) as f64 {
            out.push(format!(
                "{l}: {} tracks of {:.0} nm, through IPC-2581 {} of {:.0} nm",
                a.0, a.1, b.0, b.1
            ));
        }
    }
    let side = |direct: bool| {
        if direct {
            "only read directly"
        } else {
            "only through IPC-2581"
        }
    };
    for v in kicad.vias.symmetric_difference(&ipc.vias) {
        let s = side(kicad.vias.contains(v));
        out.push(format!("via at {:?} drill {}: {s}", v.0, v.1));
    }
    for p in kicad.pours.symmetric_difference(&ipc.pours) {
        let s = side(kicad.pours.contains(p));
        out.push(format!("pour on {} of {:?}: {s}", p.0, p.1));
    }
    out
}

/// KiCad boards whose two reads differ, each difference's start and why.
const KNOWN_KICAD_IPC: &[(&str, &str, &str)] = &[
    ("vna-se-probe", "U?: only through IPC-2581", PLACEHOLDER_REF),
    (
        "osm-l-bmc-som",
        "U?: only through IPC-2581",
        PLACEHOLDER_REF,
    ),
    (
        "lpddr4-test-board",
        "U?: only through IPC-2581",
        PLACEHOLDER_REF,
    ),
    (
        "osm-l-bmc-som",
        "pin R45.2:",
        "#1384: JTAG_{IN}.TDO, one net on the board, two in the direct import",
    ),
    (
        "osm-l-bmc-som",
        "pin R48.2:",
        "#1384: JTAG_{IN}.TDO, one net on the board, two in the direct import",
    ),
    (
        "osm-l-bmc-som",
        "pin U19.R17:",
        "#1384: JTAG_{IN}.TDO, one net on the board, two in the direct import",
    ),
    (
        "osm-l-bmc-som",
        "pin U19.AA18:",
        "#1386: stacked V_BAT pins, two nets on the board, joined by the direct import",
    ),
    (
        "osm-l-bmc-som",
        "pin U19.AB18:",
        "#1386: stacked V_BAT pins, two nets on the board, joined by the direct import",
    ),
    (
        "lpddr4-test-board",
        "via at [216336328, -82509422] drill 200000: only through IPC-2581",
        NETLESS_VIA,
    ),
    (
        "lpddr4-test-board",
        "via at [216340000, -88423772] drill 200000: only through IPC-2581",
        NETLESS_VIA,
    ),
    (
        "lpddr4-test-board",
        "via at [216340000, -86947168] drill 200000: only through IPC-2581",
        NETLESS_VIA,
    ),
    (
        "lpddr4-test-board",
        "via at [216340000, -85470564] drill 200000: only through IPC-2581",
        NETLESS_VIA,
    ),
    (
        "lpddr4-test-board",
        "via at [216340000, -83993960] drill 200000: only through IPC-2581",
        NETLESS_VIA,
    ),
    (
        "lpddr4-test-board",
        "via at [216340000, -81033396] drill 200000: only through IPC-2581",
        NETLESS_VIA,
    ),
    (
        "lpddr4-test-board",
        "via at [216340000, -79556792] drill 200000: only through IPC-2581",
        NETLESS_VIA,
    ),
    (
        "lpddr4-test-board",
        "MH",
        "MH1 to MH4 are board_only mounting holes: the direct import keeps them as holes \
         (11.A), kicad-cli writes them as components",
    ),
];

/// Why one of lpddr4-test-board's seven stitching vias on no net (at x
/// 216.34 mm, each by its full place so its netted neighbours in the
/// same column stay checked) is a via only through IPC-2581.
const NETLESS_VIA: &str = "#2052: a stitching via on no net: through IPC-2581 it takes the one \
     net its copper touches (#1520), the direct import still leaves it out";

/// Why a footprint named by a placeholder is a part only through IPC-2581.
const PLACEHOLDER_REF: &str = "a graphic footprint with a placeholder reference (G***, REF**, \
     kibuzzard-*): kicad-cli writes it as a component U?, the direct import keeps it as drawings";

/// The bottom parts of an IPC-2581 file whose own pads are drawn half a
/// turn from their rotation: each pin of the part's package placed by
/// Mx·R(rot + 180°) lies within 10 µm of the pad the file draws for it,
/// and placed by Mx·R(rot) doesn't. A part with no pad drawn is left be.
fn turned_half(doc: &ryu_ipc2581::parse::Doc) -> BTreeSet<String> {
    use ryu_ipc2581::parse::geom::{Xform, place};
    let mut drawn: BTreeMap<(String, String), Vec<[i64; 2]>> = BTreeMap::new();
    for f in &doc.step.features {
        for s in &f.sets {
            for p in &s.pads {
                if let Some((c, pin)) = &p.pin {
                    drawn
                        .entry((c.clone(), pin.clone()))
                        .or_default()
                        .push(p.at);
                }
            }
        }
    }
    let near =
        |a: [i64; 2], b: [i64; 2]| (a[0] - b[0]).abs() <= 10_000 && (a[1] - b[1]).abs() <= 10_000;
    let mut out = BTreeSet::new();
    for c in doc.step.components.iter().filter(|c| c.xform.mirror) {
        let Some(pkg) = doc.step.packages.get(&c.package) else {
            continue;
        };
        let at = |extra: i64, local: [i64; 2]| {
            let x = Xform {
                offset: c.at,
                rotation_mdeg: c.xform.rotation_mdeg + extra,
                ..c.xform
            };
            place(local, &x)
        };
        let (mut plain, mut half, mut seen) = (0, 0, 0);
        for pin in &pkg.pins {
            let Some(pads) = drawn.get(&(c.refdes.clone(), pin.number.clone())) else {
                continue;
            };
            seen += 1;
            if pads.iter().any(|&q| near(q, at(0, pin.at))) {
                plain += 1;
            }
            if pads.iter().any(|&q| near(q, at(180_000, pin.at))) {
                half += 1;
            }
        }
        if seen > 0 && half == seen && plain < seen {
            out.insert(c.refdes.clone());
        }
    }
    out
}

/// What KiCad's IPC-2581 export does to a board, undone before the two
/// reads are compared, each as KiCad does it:
/// - it makes every name in the file unique across kinds, appending
///   `_<n>` to a designator or pin name another name already took
///   (osm-l-bmc-som's C10 becomes C10_1 beside U2's BGA pin C10, and U2's
///   C18 becomes C18_1): a name that ends so, which the direct read
///   doesn't have and whose stem it has and the export doesn't, is taken
///   back to its stem;
/// - some KiCad 9 builds write a bottom part's rotation half a turn from
///   where they draw its pads (9.0.8, the devcontainer's, and 9.0.9 draw
///   them at Mx·R(rot + 180°); 9.0.6 and KiCad 10 at Mx·R(rot), as
///   Allegro does): the parts in `turned`, found by `turned_half`, are
///   turned back.
fn undo_kicad_export(ipc: &mut Summary, direct: &Summary, turned: &BTreeSet<String>) {
    let stem = |n: &str| -> Option<String> {
        let (b, k) = n.rsplit_once('_')?;
        (!b.is_empty() && !k.is_empty() && k.bytes().all(|c| c.is_ascii_digit()))
            .then(|| b.to_owned())
    };
    let direct_pins: BTreeSet<&String> = direct.nets.iter().flatten().collect();
    let ipc_refs: BTreeSet<String> = ipc.places.keys().cloned().collect();
    let refdes = |r: &str| -> String {
        match stem(r) {
            Some(b)
                if !direct.places.contains_key(r)
                    && direct.places.contains_key(&b)
                    && !ipc_refs.contains(&b) =>
            {
                b
            }
            _ => r.to_owned(),
        }
    };
    let pin = |p: &str| -> String {
        let Some((r, n)) = p.split_once('.') else {
            return p.to_owned();
        };
        let r = refdes(r);
        let whole = format!("{r}.{n}");
        match stem(n) {
            Some(b)
                if !direct_pins.contains(&whole) && direct_pins.contains(&format!("{r}.{b}")) =>
            {
                format!("{r}.{b}")
            }
            _ => whole,
        }
    };
    ipc.places = std::mem::take(&mut ipc.places)
        .into_iter()
        .map(|(r, (at, top, rot))| {
            let rot = if !top && turned.contains(&r) {
                (rot + 180_000).rem_euclid(360_000)
            } else {
                rot
            };
            (refdes(&r), (at, top, rot))
        })
        .collect();
    ipc.nets = std::mem::take(&mut ipc.nets)
        .into_iter()
        .map(|n| n.iter().map(|p| pin(p)).collect())
        .collect();
    ipc.pours = std::mem::take(&mut ipc.pours)
        .into_iter()
        .map(|(l, n)| (l, n.iter().map(|p| pin(p)).collect()))
        .collect();
}

#[test]
fn kicads_unique_names_and_half_turned_bottom_parts_are_undone() {
    let set = |v: &[&str]| {
        v.iter()
            .map(|x| x.to_string())
            .collect::<BTreeSet<String>>()
    };
    let direct = Summary {
        places: [
            ("C10".to_owned(), ([0, 0], true, 0)),
            ("R1".to_owned(), ([5, 5], false, 90_000)),
            ("C10_2".to_owned(), ([9, 9], true, 0)),
        ]
        .into_iter()
        .collect(),
        nets: vec![set(&["C10.1", "U2.C10"]), set(&["R1.2", "C10_2.1"])],
        ..Summary::default()
    };
    let mut ipc = Summary {
        places: [
            ("C10_1".to_owned(), ([0, 0], true, 0)),
            ("R1".to_owned(), ([5, 5], false, 270_000)),
            ("C10_2".to_owned(), ([9, 9], true, 0)),
        ]
        .into_iter()
        .collect(),
        nets: vec![set(&["C10_1.1", "U2.C10_1"]), set(&["R1.2", "C10_2.1"])],
        ..Summary::default()
    };
    undo_kicad_export(&mut ipc, &direct, &BTreeSet::from(["R1".to_owned()]));
    assert_eq!(
        ipc.places, direct.places,
        "names back, a half-turned bottom part turned back"
    );
    assert_eq!(ipc.nets, direct.nets);
    assert!(summaries_differ(&direct, &ipc).is_empty());
    // A part its pads don't show turned is taken as written.
    let mut ten = Summary {
        places: [("R1".to_owned(), ([5, 5], false, 270_000))]
            .into_iter()
            .collect(),
        ..Summary::default()
    };
    undo_kicad_export(&mut ten, &direct, &BTreeSet::new());
    assert_eq!(ten.places["R1"].2, 270_000);
}

/// Each KiCad board read two ways (ryueda 11.E): directly, and through
/// the IPC-2581 KiCad wrote of it (PDNLab's committed pairs; in the
/// devcontainer, `kicad-cli`'s export of each pinned KiCad project). The
/// components at the same places within a micrometre, sides and turns;
/// the same pin partition; per copper layer the same track count and
/// lengths within a micrometre a track; the same vias by place and
/// drill; pours by layer and net.
#[test]
#[ignore = "needs scripts/fetch-import-corpus.sh: run in release once fetched"]
fn kicad_boards_through_ipc2581_match_their_direct_import() {
    let job = ryu_session::job::Job::default();
    let mut pairs: Vec<(String, PathBuf, PathBuf)> = Vec::new();
    let mut seen = BTreeSet::new();
    for (kind, set, rest) in cadence_lines() {
        if kind == "kicad-pair" && seen.insert(set.clone()) {
            let files: Vec<PathBuf> = cadence_lines()
                .into_iter()
                .filter(|l| l.0 == "kicad-pair" && l.1 == set)
                .map(|l| cadence_file(&set, &l.2[2]))
                .collect();
            let pcb = files
                .iter()
                .find(|f| f.extension().is_some_and(|e| e == "kicad_pcb"));
            let xml = files
                .iter()
                .find(|f| f.extension().is_some_and(|e| e == "xml"));
            if let (Some(p), Some(x)) = (pcb, xml) {
                pairs.push((set.clone(), p.clone(), x.clone()));
            }
            let _ = rest;
        }
    }
    // kicad-cli's exports beside the pinned KiCad projects, when the
    // devcontainer's fetch made them.
    for name in pinned() {
        let dir = corpus().join(&name);
        let xml = dir.join("ipc2581.xml");
        // The fetch records the project's .kicad_pro in PROJECT.
        let pro = std::fs::read_to_string(dir.join("PROJECT"))
            .ok()
            .map(|p| PathBuf::from(p.trim()));
        if let (true, Some(pro)) = (xml.is_file(), pro) {
            pairs.push((name, pro, xml));
        } else if std::env::var_os("RYUEDA_REQUIRE_KICAD_CLI").is_some() {
            panic!(
                "no {}: run scripts/fetch-import-corpus.sh in the devcontainer",
                xml.display()
            );
        }
    }
    let mut failed = Vec::new();
    let mut compared = 0;
    for (set, pcb, xml) in &pairs {
        if !pcb.is_file() || !xml.is_file() {
            if std::env::var_os("RYUEDA_REQUIRE_IPC2581").is_some() {
                panic!("no {}: run scripts/fetch-import-corpus.sh", xml.display());
            }
            println!("{set}: not fetched, skipped");
            continue;
        }
        // A read that fails is a difference, so one run shows every set's.
        let (k, i) = match (
            ryueda::kicad::project::read_project(pcb, &job),
            ryueda::ipc2581::read(xml, &job),
        ) {
            (Ok((k, _)), Ok((i, _))) => (k, i),
            (k, i) => {
                for e in [k.err(), i.err()].into_iter().flatten() {
                    println!("{set}: unreadable: {e}");
                    failed.push(format!("{set}: unreadable: {e}"));
                }
                continue;
            }
        };
        let turned = std::fs::read_to_string(xml)
            .ok()
            .and_then(|t| ryu_ipc2581::parse::parse(&t).ok())
            .map(|d| turned_half(&d))
            .unwrap_or_default();
        if !turned.is_empty() {
            println!(
                "{set}: {} bottom parts drawn half a turn from their rotation",
                turned.len()
            );
        }
        let direct = summary(&k);
        let mut through = summary(&i);
        undo_kicad_export(&mut through, &direct, &turned);
        let d = summaries_differ(&direct, &through);
        compared += 1;
        println!("{set}: {} differences", d.len());
        if !d.is_empty() {
            // What the IPC-2581 read left out, and each differing pin's net
            // both ways, so a run in CI says why.
            for n in &i.notes {
                println!("  ipc2581 note: {}", n.0.error.message);
            }
            let (a, b) = (partition(&direct.nets), partition(&through.nets));
            for x in &d {
                if let Some(p) = x.strip_prefix("pin ").and_then(|x| x.split(':').next()) {
                    println!(
                        "  {p}: directly {:?}, through IPC-2581 {:?}",
                        a.get(p),
                        b.get(p)
                    );
                }
            }
        }
        for x in &d {
            println!("  {x}");
            let known = KNOWN_KICAD_IPC
                .iter()
                .find(|(s, start, _)| s == set && x.starts_with(start));
            if known.is_none() {
                failed.push(format!("{set}: {x}"));
            }
        }
    }
    if std::env::var_os("RYUEDA_REQUIRE_IPC2581").is_some() {
        assert!(compared > 0, "no pair compared");
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// Allegro's expanded netlist (`pstxnet.dat`): each `NET_NAME`'s
/// `NODE_NAME` lines' pins as `designator.pin`. A test-only reader of
/// only those lines.
fn pstxnet(text: &str) -> Vec<BTreeSet<String>> {
    let mut out: Vec<BTreeSet<String>> = Vec::new();
    for line in text.lines() {
        if line.starts_with("NET_NAME") {
            out.push(BTreeSet::new());
        } else if let Some(rest) = line.strip_prefix("NODE_NAME") {
            let mut w = rest.split_whitespace();
            if let (Some(r), Some(pin), Some(net)) = (w.next(), w.next(), out.last_mut()) {
                net.insert(format!("{r}.{pin}"));
            }
        }
    }
    out.retain(|n| !n.is_empty());
    out
}

/// The pinned Capture design (ryueda 11.E): Clay R6, the one licensed
/// Capture export found (a search of 2026-12-07 found no other: every
/// other public Capture EDIF is in a repository with no licence),
/// imported with its check clean and an update writing nothing, against
/// tests/import/edif-manifest.txt; its structure as planning found it.
#[test]
#[ignore = "needs scripts/fetch-import-corpus.sh: run in release once fetched"]
fn pinned_capture_designs_import() {
    let edf = cadence_file("clay", "CLAYR6.EDF");
    if !edf.is_file() {
        if std::env::var_os("RYUEDA_REQUIRE_EDIF").is_some() {
            panic!("no {}: run scripts/fetch-import-corpus.sh", edf.display());
        }
        println!("clay: not fetched, skipped");
        return;
    }
    // Its structure, read by the library.
    let (m, _) = ryueda::edif::read(&edf, &ryu_session::job::Job::default()).unwrap();
    let d = m.design.as_ref().unwrap();
    let root = &d.blocks[&d.root];
    assert_eq!(root.components.len(), 18);
    assert_eq!(root.instances.len(), 10);
    let rails: Vec<&str> = d.rails.iter().map(String::as_str).collect();
    assert_eq!(rails, ["GND", "GND_EARTH", "VBAT", "VCC"]);
    let reason = |r: &str| {
        m.notes
            .iter()
            .filter(|n| n.0.error.details["reason"] == r)
            .count()
    };
    assert_eq!(reason("block_without_pages"), 10);
    let empty = m
        .notes
        .iter()
        .find(|n| n.0.error.details["reason"] == "empty_net")
        .unwrap();
    assert_eq!(empty.0.error.details["count"], 24);
    // Through the CLI.
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("p");
    std::fs::create_dir_all(&root).unwrap();
    ok(&root, &["init"]);
    let a = ok(&root, &["import", "design", edf.to_str().unwrap()]);
    let iname = a["name"].as_str().unwrap().to_owned();
    let got = block_of("edif clay", &a, (0, 0));
    let (code, c) = ryueda(&root, &["import", "check", &iname]);
    assert_eq!(code, 0, "import check: {c}");
    let u = ok(&root, &["import", "update", &iname]);
    assert_eq!(
        u["revision"], a["revision"],
        "an update of the unchanged source wrote: {u}"
    );
    // Allegro's netlist beside it is four weeks newer than the EDIF: the
    // pins both hold are compared and printed, not asserted.
    let dat = cadence_file("clay", "pstxnet.dat");
    if dat.is_file() {
        let design = a["design"].as_str().unwrap();
        let ours = design_netlist(&ok(&root, &["netlist", design]));
        let theirs = pstxnet(&std::fs::read_to_string(&dat).unwrap());
        let (po, pt) = (partition(&ours), partition(&theirs));
        let shared = po.keys().filter(|k| pt.contains_key(*k)).count();
        let d = netlist_differs(&ours, &theirs);
        println!(
            "clay: {} nets in pstxnet.dat, {shared} pins on both sides, {} differ (the netlist is newer)",
            theirs.len(),
            d.len()
        );
        for p in &d {
            println!("  {p}: EDIF {:?}, pstxnet {:?}", po.get(p), pt.get(p));
        }
    }
    let path = here().join("tests/import/edif-manifest.txt");
    let head = "# ryueda's Capture EDIF corpus (tests/import_corpus.rs,\n\
                # pinned_capture_designs_import): a block per design, written by\n\
                # `UPDATE_MANIFEST=1`: the files the import wrote by kind and its\n\
                # notes by code.\n\n";
    if std::env::var_os("UPDATE_MANIFEST").is_some() {
        std::fs::write(&path, format!("{head}{got}")).unwrap();
    } else {
        let want = std::fs::read_to_string(&path).unwrap_or_default();
        let want = want.strip_prefix(head).unwrap_or(&want);
        assert_eq!(
            got, want,
            "tests/import/edif-manifest.txt is out of step: UPDATE_MANIFEST=1 and review"
        );
    }
}

#[test]
fn altium_project_lines_are_whole() {
    let lines = altium_project_lines();
    let sets: BTreeSet<&String> = lines.iter().map(|l| &l.0).collect();
    assert!(sets.len() >= 8, "{sets:?}");
    for set in sets {
        let prj: Vec<&String> = lines
            .iter()
            .filter(|l| &l.0 == set && l.1.to_ascii_lowercase().ends_with(".prjpcb"))
            .map(|l| &l.1)
            .collect();
        assert_eq!(prj.len(), 1, "{set}: {prj:?}");
        let fetched = corpus().join("altium-projects").join(set).join(prj[0]);
        let Ok(text) = std::fs::read(&fetched) else {
            continue;
        };
        let text = String::from_utf8_lossy(&text);
        let folder = Path::new(prj[0]).parent().unwrap_or(Path::new(""));
        // `[Document<n>]` sections only (`[GeneratedDocument<n>]` are
        // outputs).
        let mut docs: Vec<&str> = Vec::new();
        let mut in_doc = false;
        for l in text.lines().map(|l| l.trim_end_matches('\r')) {
            if let Some(sec) = l.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                in_doc = sec
                    .strip_prefix("Document")
                    .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
            } else if in_doc && let Some(d) = l.strip_prefix("DocumentPath=") {
                docs.push(d);
            }
        }
        for doc in docs.into_iter().filter(|d| {
            let d = d.to_ascii_lowercase();
            d.ends_with(".schdoc") || d.ends_with(".pcbdoc")
        }) {
            let want = folder.join(doc.replace('\\', "/"));
            let want = want.to_string_lossy().replace('\\', "/");
            assert!(
                lines
                    .iter()
                    .any(|l| &l.0 == set && l.1.eq_ignore_ascii_case(&want)),
                "{set}: {want} isn't pinned"
            );
        }
    }
}

#[test]
fn kinds_are_folders_with_ids_starred() {
    assert_eq!(
        kind_of("boards/hsrwhs2wz3/tracks/47zgr34g32.json"),
        "boards/*/tracks"
    );
    assert_eq!(kind_of("library/symbols/device_r.json"), "library/symbols");
    assert_eq!(kind_of("presets/ryu_demo.json"), "presets");
    assert_eq!(
        kind_of("blocks/7bnnhb757y/components/27uz4qufso.json"),
        "blocks/*/components"
    );
    assert_eq!(kind_of("blocks/7bnnhb757y/layout.json"), "blocks/*");
}

/// KiCad nets ryueda splits or joins for a known reason, printed rather
/// than asserted: (project, KiCad's net, the issue).
const KNOWN_NET: &[(&str, &str, &str)] = &[];

/// Opens and shorts printed rather than asserted, by project and key (an
/// open's KiCad net, a short's KiCad nets joined by spaces), each with the
/// issue that holds it.
const KNOWN_DRC: &[(&str, &str, &str)] = &[
    // Stacked V_BAT pins: one net in KiCad's own netlist (kicad-cli 9.0.8)
    // and in ryueda's, two in the saved board, which disagrees with its
    // schematic; ryueda follows the schematic (#1386, settled).
    ("osm-l-bmc-som", "unconnected-(U19A-V_BAT-PadAA18)", "#1386"),
    // KiCad 9.0.8 reports the In4 and In6 GND zones unconnected, at the
    // zones' anchor (217, 136), on the board's saved fill only: refilled
    // by KiCad itself (pcbnew's ZONE_FILLER on every zone, then the same
    // DRC) the item is gone. ryueda refills every pour (design 1145), and
    // its fill covers every polygon of KiCad's saved In4 fill, so the item
    // is the saved fill's staleness, a documented difference (#1399,
    // closed so in ryueda-release 4.A). The TMS_JTAG vias KiCad counts are
    // ryueda's copper_dangling since #1388.
    ("lpddr4-test-board", "GND", "#1399"),
];

/// A DRC item's net, as KiCad brackets it (`Pad 2 [GND] of U1 on F.Cu`).
fn bracketed(description: &str) -> Option<String> {
    let a = description.find('[')?;
    let b = description[a..].find(']')? + a;
    Some(description[a + 1..b].to_owned())
}

/// KiCad's DRC report's opens (by net) and shorts (by nets joined).
fn kicad_drc(report: &Value) -> (BTreeSet<String>, BTreeSet<String>) {
    let nets_of = |v: &Value| -> Vec<String> {
        v["items"]
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .filter_map(|i| bracketed(i["description"].as_str()?))
                    .collect()
            })
            .unwrap_or_default()
    };
    let opens = report["unconnected_items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|u| nets_of(u).into_iter().next())
        .collect();
    let shorts = report["violations"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|v| v["type"] == "shorting_items")
        .map(|v| {
            let set: BTreeSet<String> = nets_of(v).into_iter().collect();
            set.into_iter().collect::<Vec<_>>().join(" ")
        })
        .collect();
    (opens, shorts)
}

type Rect = ryu_board::geom::Rect;

fn grown(r: Rect, by: i64) -> Rect {
    Rect {
        min: r.min.offset(-by, -by),
        max: r.max.offset(by, by),
    }
}

fn meet(a: Rect, b: Rect) -> bool {
    a.min.x <= b.max.x && b.min.x <= a.max.x && a.min.y <= b.max.y && b.min.y <= a.max.y
}

/// Whether a zone's outline has any of `r` inside it: a corner in it, or
/// an edge of it whose box meets `r`'s (at most too many).
fn zone_meets(zone: &[[i64; 2]], r: Rect) -> bool {
    inside(zone, r.min.x as f64, r.min.y as f64)
        || zone.iter().zip(zone.iter().cycle().skip(1)).any(|(a, b)| {
            let edge = Rect {
                min: ryu_board::geom::Point::new(a[0].min(b[0]), a[1].min(b[1])),
                max: ryu_board::geom::Point::new(a[0].max(b[0]), a[1].max(b[1])),
            };
            meet(edge, r)
        })
}

/// Copper texts an import drew, one or several that run into each other.
#[derive(Clone)]
struct CopperText {
    string: String,
    char_h: i64,
    /// Its ink's bounds as ryueda draws it.
    drawn: Rect,
    /// The layer's copper that is no board text: whose, and its pieces'
    /// bounds.
    beside: std::rc::Rc<Vec<(String, Vec<Rect>)>>,
}

impl CopperText {
    /// The other copper with a piece whose bounds meet `r`.
    fn others(&self, r: Rect) -> Vec<String> {
        self.beside
            .iter()
            .filter(|(_, bs)| bs.iter().any(|b| meet(*b, r)))
            .map(|(o, _)| o.clone())
            .collect()
    }
}

/// `texts` with those that lie within a third of a character of each other
/// as one.
fn joined(texts: &[CopperText]) -> Vec<CopperText> {
    let mut out: Vec<CopperText> = Vec::new();
    for t in texts {
        let mut t = t.clone();
        while let Some(k) = out
            .iter()
            .position(|o| meet(grown(o.drawn, o.char_h.min(t.char_h) / 3), t.drawn))
        {
            let o = out.remove(k);
            t.string = format!("{} + {}", o.string, t.string);
            t.char_h = t.char_h.min(o.char_h);
            t.drawn = t.drawn.union(o.drawn);
        }
        out.push(t);
    }
    out
}

/// The texts an import drew on copper layer `layer` (`top`, `in1` …), by
/// their files' names.
fn copper_texts(root: &Path, board: &str, layer: &str) -> Vec<CopperText> {
    let p = ryueda::project::Project::load(root).unwrap();
    let files = &p.boards[&ryueda::id::Id::parse(board, "board").unwrap()];
    let shapes = ryueda::board::shapes::build(&p, files).unwrap();
    let layer = format!("copper.{layer}");
    let none = Vec::new();
    let list = shapes.layers.get(&layer).unwrap_or(&none);
    let mut paths: Vec<PathBuf> =
        std::fs::read_dir(root.join("boards").join(board).join("drawings"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .collect();
    paths.sort();
    let mut found = Vec::new();
    for path in paths {
        let d: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        if d["type"] != "text" || d["layer"] != layer {
            continue;
        }
        let id = path.file_stem().unwrap().to_str().unwrap();
        let owner = format!("{board}:drawing/{id}");
        let (_, s) = list.iter().find(|(o, _)| *o == owner).unwrap();
        found.push((
            owner,
            d["text"].as_str().unwrap().to_owned(),
            d["size_nm"][1].as_i64().unwrap(),
            s.bounds().unwrap(),
        ));
    }
    let beside = std::rc::Rc::new(
        list.iter()
            .filter(|(o, _)| found.iter().all(|(t, ..)| t != o))
            .map(|(o, s)| {
                let piece = |p: &ryu_board::shape::Part| {
                    let one = ryu_board::shape::Shape {
                        parts: vec![p.clone()],
                        ..Default::default()
                    };
                    one.bounds().unwrap()
                };
                (o.clone(), s.parts.iter().map(piece).collect())
            })
            .collect::<Vec<_>>(),
    );
    found
        .into_iter()
        .map(|(_, string, char_h, drawn)| CopperText {
            string,
            char_h,
            drawn,
            beside: beside.clone(),
        })
        .collect()
}

/// Copper layers whose Gerber differs from KiCad's for a known reason,
/// printed rather than asserted: (project, KiCad layer, the issues).
const KNOWN_GERBER: &[(&str, &str, &str)] = &[
    // None now. osm-l-bmc-som's inner rings (#1382) went with ryueda 22.B,
    // which reads its vias' remove_unused_layers: In2/In4/In5/In7 differ
    // by 28, 226, 384 and 2 pixels, under FEW_PX. lpddr4-test-board's
    // plated mounting holes (#1383) are plated holes, and its seven net-0
    // through vias and copper gr_text (#2052) import since ryueda 25.B.
];

/// Differing pixels too few to judge a layer's share by (about a square
/// millimetre at the comparison's 33 µm).
const FEW_PX: usize = 1_000;

/// What the comparison reads of a `.kicad_pcb` itself.
struct KicadBoard {
    /// The auxiliary axis origin IPC-D-356's places are from, y up.
    aux: [i64; 2],
    /// Each pad (`R1.2`) and its net's whole name; none for no net.
    pads: BTreeMap<String, Option<String>>,
    /// A copper layer's user name (`In1.Cu` to `In1_GND`), which KiCad
    /// names its Gerber by.
    layer_names: BTreeMap<String, String>,
}

fn kicad_board(text: &str) -> KicadBoard {
    use ryueda::kicad::sexpr::{self, Sexpr};
    let root = sexpr::parse(text).unwrap();
    let mm = |s: &str| (s.parse::<f64>().unwrap() * 1e6).round() as i64;
    let aux = root
        .child("setup")
        .and_then(|s| s.child("aux_axis_origin"))
        .map_or([0, 0], |a| {
            [mm(a.arg(0, "x").unwrap()), -mm(a.arg(1, "y").unwrap())]
        });
    let mut layer_names = BTreeMap::new();
    for l in root.child("layers").map(Sexpr::items).unwrap_or_default() {
        let t: Vec<&str> = l.items().iter().filter_map(Sexpr::text).collect();
        if let [name, _, user, ..] = t[..]
            && name.ends_with(".Cu")
        {
            layer_names.insert(name.to_owned(), user.to_owned());
        }
    }
    let mut pads = BTreeMap::new();
    for f in root
        .items()
        .iter()
        .filter(|s| matches!(s.head(), Some("footprint" | "module")))
    {
        let reference = f
            .children("property")
            .chain(f.children("fp_text"))
            .find(|p| matches!(p.arg(0, "").ok(), Some("Reference" | "reference")))
            .and_then(|p| p.arg(1, "").ok())
            .unwrap_or("")
            .to_owned();
        for pad in f.children("pad") {
            let number = pad.arg(0, "").unwrap_or("");
            if number.is_empty() || reference.is_empty() {
                continue;
            }
            let net = pad
                .child("net")
                .and_then(|n| n.items().iter().rev().find_map(Sexpr::text))
                .filter(|n| !n.is_empty() && n.parse::<u32>().is_err())
                .map(str::to_owned);
            pads.insert(format!("{reference}.{number}"), net);
        }
    }
    KicadBoard {
        aux,
        pads,
        layer_names,
    }
}

/// The boxes of what a KiCad board draws on copper layer `layer` but its
/// own texts, read from its file (#2207): tracks, vias, footprints' pads,
/// graphics and texts, and the board's graphics, y up, each at least as
/// large as its copper. An import that lost one still answers for it here.
fn kicad_copper(text: &str, layer: &str) -> Vec<(String, Rect)> {
    use ryueda::kicad::sexpr::{self, Sexpr};
    let num = |s: &Sexpr, i: usize| -> f64 {
        (s.arg(i, "a number").ok())
            .and_then(|t| t.parse().ok())
            .unwrap_or(0.0)
    };
    let on = |s: &Sexpr| {
        let mut names = (s.child("layer").into_iter())
            .chain(s.child("layers"))
            .flat_map(|l| l.items().iter().filter_map(Sexpr::text));
        names.any(|n| n == layer || n == "*.Cu" || n == "F&B.Cu" && !layer.starts_with("In"))
    };
    // The points of a drawn thing in its own frame, and how far its ink
    // reaches from them: an arc or a circle within twice its span.
    let drawn = |s: &Sexpr| -> (Vec<[f64; 2]>, f64) {
        let mut pts: Vec<[f64; 2]> = ["start", "mid", "end", "center"]
            .iter()
            .filter_map(|k| s.child(k))
            .map(|p| [num(p, 0), num(p, 1)])
            .collect();
        if let Some(p) = s.child("pts") {
            pts.extend(p.children("xy").map(|p| [num(p, 0), num(p, 1)]));
        }
        let wide = s
            .child("width")
            .map_or(0.0, |w| num(w, 0))
            .max((s.child("stroke").and_then(|k| k.child("width"))).map_or(0.0, |w| num(w, 0)))
            / 2.0;
        let round = s
            .head()
            .is_some_and(|h| h.ends_with("arc") || h.ends_with("circle"));
        let span = pts.iter().flat_map(|a| {
            pts.iter()
                .map(move |b| ryu_math::hypot(a[0] - b[0], a[1] - b[1]))
        });
        let reach = if round { span.fold(0.0, f64::max) } else { 0.0 };
        (pts, wide + reach)
    };
    let boxed = |pts: &[[f64; 2]], by: f64| -> Rect {
        let nm = |v: f64| (v * 1e6).round() as i64;
        let least = |k: usize| pts.iter().map(|p| p[k]).fold(f64::MAX, f64::min) - by;
        let most = |k: usize| pts.iter().map(|p| p[k]).fold(f64::MIN, f64::max) + by;
        // KiCad's y runs down.
        Rect {
            min: ryu_board::geom::Point::new(nm(least(0)), -nm(most(1))),
            max: ryu_board::geom::Point::new(nm(most(0)), -nm(least(1))),
        }
    };
    let mut out = Vec::new();
    let root = sexpr::parse(text).unwrap();
    for s in root.items() {
        let Some(head) = s.head() else { continue };
        match head {
            "segment" | "arc" | "gr_line" | "gr_rect" | "gr_arc" | "gr_circle" | "gr_poly"
            | "gr_curve"
                if on(s) =>
            {
                let (pts, by) = drawn(s);
                out.push((head.to_owned(), boxed(&pts, by)));
            }
            "via" => {
                let at = s.child("at").map_or([0.0; 2], |a| [num(a, 0), num(a, 1)]);
                let size = s.child("size").map_or(0.0, |w| num(w, 0));
                out.push((head.to_owned(), boxed(&[at], size / 2.0)));
            }
            "footprint" | "module" => {
                let at = s
                    .child("at")
                    .map_or([0.0; 3], |a| [num(a, 0), num(a, 1), num(a, 2)]);
                let (sin, cos) = ryu_math::sin_cos(at[2].to_radians());
                let place = |p: [f64; 2]| {
                    [
                        at[0] + p[0] * cos + p[1] * sin,
                        at[1] - p[0] * sin + p[1] * cos,
                    ]
                };
                for i in s.items() {
                    let Some(kind) = i.head() else { continue };
                    if !(kind == "pad" || kind.starts_with("fp_")) || !on(i) {
                        continue;
                    }
                    let (pts, by) = if kind == "pad" {
                        // Its angle is the board's; a custom one's shapes
                        // are drawn about its place.
                        let own = i
                            .child("at")
                            .map_or([0.0; 3], |a| [num(a, 0), num(a, 1), num(a, 2)]);
                        let c = place([own[0], own[1]]);
                        let half = i
                            .child("size")
                            .map_or([0.0; 2], |z| [num(z, 0) / 2.0, num(z, 1) / 2.0]);
                        let (sin, cos) = ryu_math::sin_cos(own[2].to_radians());
                        let mut pts = vec![
                            [-half[0], -half[1]],
                            [half[0], -half[1]],
                            [half[0], half[1]],
                            [-half[0], half[1]],
                        ];
                        let mut by = 0.0;
                        for g in i.child("primitives").map(Sexpr::items).unwrap_or_default() {
                            let (p, b) = drawn(g);
                            pts.extend(p);
                            by = b.max(by);
                        }
                        let turned = |p: &[f64; 2]| {
                            [
                                c[0] + p[0] * cos + p[1] * sin,
                                c[1] - p[0] * sin + p[1] * cos,
                            ]
                        };
                        (pts.iter().map(turned).collect::<Vec<_>>(), by)
                    } else {
                        let (pts, by) = drawn(i);
                        (pts.into_iter().map(place).collect(), by)
                    };
                    if !pts.is_empty() {
                        out.push((kind.to_owned(), boxed(&pts, by)));
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// #2207: what a board file draws beside its texts is read from the file,
/// placed as KiCad places it, a text of the board's never among it.
#[test]
fn a_board_files_own_copper_is_read_for_its_texts() {
    let pcb = r#"(kicad_pcb (version 20241229) (generator "pcbnew")
  (segment (start 10 10) (end 12 10) (width 0.2) (layer "F.Cu") (net 1))
  (segment (start 10 20) (end 12 20) (width 0.2) (layer "B.Cu") (net 1))
  (via (at 5 5) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net 1))
  (gr_line (start 1 2) (end 1 3) (stroke (width 0.1) (type solid)) (layer "F.Cu"))
  (gr_text "T" (at 30 30) (layer "F.Cu"))
  (footprint "x:R" (layer "F.Cu") (at 100 50 90)
    (fp_line (start 0 0) (end 2 0) (stroke (width 0.2) (type solid)) (layer "F.Cu"))
    (pad "1" smd rect (at 1 0 90) (size 2 1) (layers "F.Cu" "F.Mask"))
    (pad "2" thru_hole circle (at -1 0 90) (size 1 1) (drill 0.5) (layers "*.Cu" "*.Mask"))))"#;
    let mm = |v: [f64; 4]| v.map(|x| (x * 1e6).round() as i64);
    let read = |layer: &str| -> Vec<(String, [i64; 4])> {
        (kicad_copper(pcb, layer).into_iter())
            .map(|(k, r)| (k, [r.min.x, r.min.y, r.max.x, r.max.y]))
            .collect()
    };
    let of = |k: &str, v: [f64; 4]| (k.to_owned(), mm(v));
    assert_eq!(
        read("F.Cu"),
        [
            of("segment", [9.9, -10.1, 12.1, -9.9]),
            of("via", [4.7, -5.3, 5.3, -4.7]),
            of("gr_line", [0.95, -3.05, 1.05, -1.95]),
            // Turned a quarter: along x becomes up the board.
            of("fp_line", [99.9, -50.1, 100.1, -47.9]),
            of("pad", [99.5, -50.0, 100.5, -48.0]),
            of("pad", [99.5, -51.5, 100.5, -50.5]),
        ]
    );
    assert_eq!(
        read("B.Cu"),
        [
            of("segment", [9.9, -20.1, 12.1, -19.9]),
            of("via", [4.7, -5.3, 5.3, -4.7]),
            of("pad", [99.5, -51.5, 100.5, -50.5]),
        ]
    );
}

/// `board:R1/2` as `R1.2`.
fn pad_key(reference: &str) -> String {
    let r = reference.split_once(':').map_or(reference, |(_, x)| x);
    r.replace('/', ".")
}

/// A KiCad copper layer's name as ryueda's Gerber names it.
fn our_layer(kicad: &str) -> String {
    match kicad {
        "F.Cu" => "top".into(),
        "B.Cu" => "bottom".into(),
        k => format!("in{}", k.trim_start_matches("In").trim_end_matches(".Cu")),
    }
}

/// Whether (x, y) lies inside a polygon of points (even-odd).
fn inside(poly: &[[i64; 2]], x: f64, y: f64) -> bool {
    let mut c = false;
    let n = poly.len();
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + n - 1) % n]);
        let (ax, ay, bx, by) = (a[0] as f64, a[1] as f64, b[0] as f64, b[1] as f64);
        if (ay > y) != (by > y) && x < (bx - ax) * (y - ay) / (by - ay) + ax {
            c = !c;
        }
    }
    c
}

/// The pinned projects against KiCad's own outputs (the fetch script's
/// kicad-cli exports): every pad on the net KiCad's IPC-D-356 puts it,
/// grouped as KiCad groups them; KiCad's DRC opens and shorts against
/// ours, by KiCad's nets; and each copper layer's Gerber, KiCad's and
/// ours rasterised by gerbv, alike outside every zone's outline (fills
/// are refilled by design). The devcontainer, after the fetch with
/// kicad-cli:
///
/// ```sh
/// sh scripts/fetch-import-corpus.sh
/// RYUEDA_REQUIRE_KICAD_CLI=1 cargo test -p ryueda --release --test import_corpus -- --ignored --nocapture against_kicad
/// ```
#[test]
#[ignore = "needs the fetch's kicad-cli exports and gerbv: the devcontainer"]
fn pinned_projects_against_kicad() {
    use gerbv_support::{EDGE_REACH, MAX_SHARE, compare, gerbv_raster, have_gerbv};
    let require = std::env::var("RYUEDA_REQUIRE_KICAD_CLI").is_ok_and(|v| v == "1");
    let dir = corpus();
    let mut failed = Vec::new();
    for name in pinned() {
        let out = dir.join(&name);
        if !out.join("netlist.d356").is_file() {
            assert!(
                !require,
                "{name}: no kicad-cli exports: run scripts/fetch-import-corpus.sh with kicad-cli"
            );
            println!("{name}: no kicad-cli exports, skipped");
            continue;
        }
        let project = std::fs::read_to_string(out.join("PROJECT")).unwrap();
        let project = Path::new(project.trim());
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("p");
        std::fs::create_dir_all(&root).unwrap();
        ok(&root, &["init"]);
        let a = ok(&root, &["import", "design", project.to_str().unwrap()]);
        let Some(board) = a["boards"][0].as_str().map(str::to_owned) else {
            continue;
        };
        // The netlist: each pad KiCad lists, ours where it puts it and on
        // a net grouping the same pads. IPC-D-356's places are from the
        // board's auxiliary origin and its names cut to 14 characters, so
        // the nets are the board file's own, whole.
        let pcb_path = project.with_extension("kicad_pcb");
        let pcb_text = std::fs::read_to_string(&pcb_path).unwrap();
        let kb = kicad_board(&pcb_text);
        let kicad = d356::pads(&std::fs::read_to_string(out.join("netlist.d356")).unwrap());
        let net_of: BTreeMap<String, String> = kb
            .pads
            .iter()
            .filter_map(|(k, n)| Some((k.clone(), n.clone()?)))
            .collect();
        let show = ok(&root, &["board", "show", &board, "--pads"]);
        let mut ours_of: BTreeMap<String, Option<String>> = BTreeMap::new();
        let mut kicad_of: BTreeMap<String, String> = BTreeMap::new();
        for pd in show["pads"].as_array().unwrap() {
            let r = pad_key(pd["reference"].as_str().unwrap());
            let Some(((x, y), _)) = kicad.get(&r) else {
                continue;
            };
            let (x, y) = (x + kb.aux[0], y + kb.aux[1]);
            let Some(knet) = kb.pads.get(&r).cloned().flatten() else {
                continue;
            };
            let (ox, oy) = (pd["at"][0].as_i64().unwrap(), pd["at"][1].as_i64().unwrap());
            if (ox - x).abs() > 2_540 || (oy - y).abs() > 2_540 {
                failed.push(format!("{name}: {r} at ({ox}, {oy}), KiCad's ({x}, {y})"));
            }
            let ours = pd["net"].as_str().map(str::to_owned);
            if knet.starts_with("unconnected-(") {
                continue;
            }
            let known = KNOWN_NET
                .iter()
                .find(|(n, k, _)| *n == name && *k == knet)
                .map(|(_, _, issue)| *issue);
            match ours_of.get(&knet) {
                Some(prev) if *prev != ours => match known {
                    Some(issue) => println!("{name}: KiCad's net {knet} splits at {r} ({issue})"),
                    None => failed.push(format!(
                        "{name}: KiCad's net {knet} splits in ryueda at {r}"
                    )),
                },
                _ => {
                    ours_of.insert(knet.clone(), ours.clone());
                }
            }
            if let Some(o) = ours
                && let Some(prev) = kicad_of.insert(o.clone(), knet.clone())
                && prev != knet
            {
                failed.push(format!(
                    "{name}: ryueda's net {o} joins KiCad's {prev} and {knet}"
                ));
            }
        }
        // DRC: opens and shorts by KiCad's nets.
        let report: Value =
            serde_json::from_str(&std::fs::read_to_string(out.join("drc.json")).unwrap()).unwrap();
        let (k_opens, k_shorts) = kicad_drc(&report);
        let (_, v) = ryueda(&root, &["board", "drc", &board]);
        let r = if v["ok"] == json!(true) {
            v["result"].clone()
        } else {
            v["error"]["details"]["report"].clone()
        };
        let kicad_net = |pads: &Value| -> Option<String> {
            pads.as_array()?
                .iter()
                .filter_map(|p| net_of.get(&pad_key(p.as_str()?)))
                .next()
                .cloned()
        };
        let mut r_opens = BTreeSet::new();
        let mut r_shorts = BTreeSet::new();
        for f in r["findings"].as_array().into_iter().flatten() {
            match f["code"].as_str() {
                Some("net_open") => {
                    if let Some(n) = f["details"]["islands"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .find_map(|i| kicad_net(&i["pads"]))
                    {
                        r_opens.insert(n);
                    }
                }
                // Copper reaching none of its net's pads: KiCad's unconnected
                // item on that net (#1388).
                Some("copper_dangling") => {
                    if let Some(n) = f["details"]["net"].as_str().and_then(|n| kicad_of.get(n)) {
                        r_opens.insert(n.clone());
                    }
                }
                Some("net_short") => {
                    let set: BTreeSet<String> = f["details"]["nets"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|n| kicad_net(&n["pads"]))
                        .collect();
                    r_shorts.insert(set.into_iter().collect::<Vec<_>>().join(" "));
                }
                _ => {}
            }
        }
        for (what, ours, theirs) in [
            ("open", &r_opens, &k_opens),
            ("short", &r_shorts, &k_shorts),
        ] {
            for k in ours.symmetric_difference(theirs) {
                let side = if ours.contains(k) {
                    "ryueda only"
                } else {
                    "KiCad only"
                };
                match KNOWN_DRC.iter().find(|(n, key, _)| *n == name && key == k) {
                    Some((_, _, issue)) => println!("{name}: {what} {k} ({side}, {issue})"),
                    None => failed.push(format!("{name}: {what} {k}: {side}")),
                }
            }
        }
        println!(
            "{name}: KiCad DRC {} violations, {} unconnected; ours {} errors, {} warnings",
            report["violations"].as_array().map_or(0, Vec::len),
            report["unconnected_items"].as_array().map_or(0, Vec::len),
            r["errors"],
            r["warnings"]
        );
        // lpddr4-test-board's seven net-0 vias (#2052), tented both sides in
        // KiCad, are plated holes under the mask. The exports hold copper
        // only, so the flag is read, not a mask's Gerber.
        if name == "lpddr4-test-board" {
            let holes = root.join("boards").join(&board).join("holes");
            let tented = std::fs::read_dir(holes)
                .unwrap()
                .flatten()
                .filter(|e| {
                    let v: Value =
                        serde_json::from_slice(&std::fs::read(e.path()).unwrap()).unwrap();
                    v["tented"] == true && v["plated"] == true && v.get("net").is_none()
                })
                .count();
            if tented != 7 {
                failed.push(format!(
                    "{name}: {tented} tented holes, not its 7 net-0 vias"
                ));
            }
        }
        // Gerbers: each copper layer alike outside the zones' outlines.
        if !have_gerbv() {
            continue;
        }
        let fab = tmp.path().join("fab");
        // KiCad's boards carry their own DRC errors: exported regardless.
        ok(
            &root,
            &[
                "board",
                "export",
                &board,
                "--out",
                fab.to_str().unwrap(),
                "--allow-errors",
            ],
        );
        let (pcb, _) =
            ryueda::kicad::pcb::read(&std::fs::read_to_string(&pcb_path).unwrap()).unwrap();
        let stem = pcb_path.file_stem().unwrap().to_string_lossy().into_owned();
        let outline = ok(&root, &["board", "show", &board]);
        let pts: Vec<[i64; 2]> =
            serde_json::from_value::<Vec<Value>>(outline["board"]["outline"]["edges"].clone())
                .unwrap_or_default()
                .iter()
                .filter_map(|e| Some([e["to"][0].as_i64()?, e["to"][1].as_i64()?]))
                .collect();
        let (minx, maxx) = (
            pts.iter().map(|p| p[0]).min().unwrap() - 1_000_000,
            pts.iter().map(|p| p[0]).max().unwrap() + 1_000_000,
        );
        let (miny, maxy) = (
            pts.iter().map(|p| p[1]).min().unwrap() - 1_000_000,
            pts.iter().map(|p| p[1]).max().unwrap() + 1_000_000,
        );
        let long = (maxx - minx).max(maxy - miny) as f64 / 25_400_000.0;
        let dpi = (1900.0 / long).floor().max(1.0) as u32;
        let npp = 25_400_000.0 / f64::from(dpi);
        let (w, h) = (
            ((maxx - minx) as f64 / npp).ceil() as usize,
            ((maxy - miny) as f64 / npp).ceil() as usize,
        );
        let window = ryu_board::geom::Rect {
            min: ryu_board::geom::Point::new(minx, miny),
            max: ryu_board::geom::Point::new(maxx, maxy),
        };
        for layer in &pcb.copper {
            let theirs_file = out.join("gerber").join(format!(
                "{stem}-{}.gbr",
                kb.layer_names.get(layer).unwrap_or(layer).replace('.', "_")
            ));
            let ours_file = std::fs::read_dir(&fab)
                .unwrap()
                .flatten()
                .map(|e| e.path())
                .find(|p| {
                    p.file_name()
                        .unwrap()
                        .to_string_lossy()
                        .contains(&format!("-copper-{}.", our_layer(layer)))
                });
            let (Some(ours_file), true) = (ours_file, theirs_file.is_file()) else {
                failed.push(format!("{name}: no Gerber pair for {layer}"));
                continue;
            };
            let (mut ours, _) = gerbv_raster(&ours_file, dpi, Some((window, w, h)), tmp.path());
            let (mut theirs, _) = gerbv_raster(&theirs_file, dpi, Some((window, w, h)), tmp.path());
            let zones: Vec<Vec<[i64; 2]>> = pcb
                .zones
                .iter()
                .filter(|z| {
                    z.layers.iter().any(|l| {
                        l == layer
                            || l == "*.Cu"
                            || (l == "F&B.Cu" && (layer == "F.Cu" || layer == "B.Cu"))
                    })
                })
                .map(|z| z.polygon.iter().map(|(p, _)| *p).collect())
                .collect();
            for r in [&mut ours, &mut theirs] {
                for py in 0..r.h {
                    for px in 0..r.w {
                        let x = minx as f64 + (px as f64 + 0.5) * npp;
                        let y = maxy as f64 - (py as f64 + 0.5) * npp;
                        if zones.iter().any(|z| inside(z, x, y)) {
                            r.ink[py * r.w + px] = false;
                        }
                    }
                }
            }
            // A copper text (#2052) is judged by its place, not its strokes:
            // ryueda's stroke font isn't KiCad's. Within ours as drawn,
            // grown by a third of a character, no other copper of the
            // board may lie, so all the ink there is the text's; ours and
            // KiCad's must start, top and end within that third of each
            // other, and stop within it and a tenth of the length. Only the
            // box round both inks is then left out: ink of a text outside
            // it still fails below. Texts ryueda draws into each other (its
            // font is the wider) are judged as one.
            let texts = copper_texts(&root, &board, &our_layer(layer));
            let in_kicad = pcb
                .graphics
                .iter()
                .filter(|(l, g)| l == layer && g.head() == Some("gr_text"))
                .count();
            if texts.len() != in_kicad {
                failed.push(format!(
                    "{name}: {layer}: {} copper texts of KiCad's {in_kicad}",
                    texts.len()
                ));
            }
            // The board file's own copper too, so a track the import lost
            // beside a text isn't hidden with the text's ink (#2207).
            let source = match texts.is_empty() {
                true => Vec::new(),
                false => kicad_copper(&pcb_text, layer),
            };
            for t in joined(&texts) {
                let third = t.char_h / 3;
                let near = grown(t.drawn, third);
                let mut others: Vec<String> = t.others(near);
                others.extend(
                    (source.iter())
                        .filter(|(_, r)| meet(*r, near))
                        .map(|(k, r)| format!("KiCad's {k} at {r:?}")),
                );
                others.extend(
                    zones
                        .iter()
                        .filter(|z| zone_meets(z, near))
                        .map(|_| "a zone".to_owned()),
                );
                let px = |x: i64| ((x - minx) as f64 / npp).max(0.0) as usize;
                let py = |y: i64| ((maxy - y) as f64 / npp).max(0.0) as usize;
                // Each one's ink: its columns' and rows' least and most.
                let ink = [&ours, &theirs].map(|r| {
                    let mut b: Option<[usize; 4]> = None;
                    for y in py(near.max.y)..=py(near.min.y).min(r.h - 1) {
                        for x in px(near.min.x)..=px(near.max.x).min(r.w - 1) {
                            if r.ink[y * r.w + x] {
                                let b = b.get_or_insert([x, x, y, y]);
                                *b = [b[0].min(x), b[1].max(x), b[2].min(y), b[3].max(y)];
                            }
                        }
                    }
                    b
                });
                let mm = |n: usize| n as f64 * npp / 1e6;
                println!(
                    "{name}: {layer}: text {:?} judged by place: ours and KiCad's left, right, top, bottom in mm from the raster's corner: {:.2?}, allowed {:.2}",
                    t.string,
                    ink.map(|b| b.map(|b| b.map(mm))),
                    third as f64 / 1e6
                );
                let ([Some(a), Some(b)], true) = (ink, others.is_empty()) else {
                    failed.push(format!(
                        "{name}: {layer}: text {:?}: ink {ink:?}, beside {others:?}",
                        t.string
                    ));
                    continue;
                };
                // The two fonts' lengths differ, so the right edge is held to
                // a tenth of the text's length more (#2207).
                let long = (t.drawn.max.x - t.drawn.min.x) / 10;
                if [(0, 0), (1, long), (2, 0), (3, 0)]
                    .iter()
                    .any(|(k, more)| a[*k].abs_diff(b[*k]) as f64 * npp > (third + more) as f64)
                {
                    failed.push(format!(
                        "{name}: {layer}: text {:?} isn't where KiCad draws it",
                        t.string
                    ));
                    continue;
                }
                for r in [&mut ours, &mut theirs] {
                    for y in a[2].min(b[2])..=a[3].max(b[3]) {
                        let row = y * r.w;
                        r.ink[row + a[0].min(b[0])..=row + a[1].max(b[1])].fill(false);
                    }
                }
            }
            println!(
                "{name}: {layer}: {} copper texts judged by place",
                texts.len()
            );
            let c = compare(&ours, &theirs);
            // Where they differ: ink only ours has and only KiCad's has,
            // each with its box in board millimetres.
            let mut only = [(0usize, [f64::MAX, f64::MAX, f64::MIN, f64::MIN]); 2];
            for py in 0..ours.h.min(theirs.h) {
                for px in 0..ours.w.min(theirs.w) {
                    let (a, b) = (ours.ink[py * ours.w + px], theirs.ink[py * theirs.w + px]);
                    if a == b {
                        continue;
                    }
                    let (x, y) = (
                        (minx as f64 + (px as f64 + 0.5) * npp) / 1e6,
                        (maxy as f64 - (py as f64 + 0.5) * npp) / 1e6,
                    );
                    let o = &mut only[usize::from(b)];
                    o.0 += 1;
                    o.1 = [o.1[0].min(x), o.1[1].min(y), o.1[2].max(x), o.1[3].max(y)];
                }
            }
            let at = |(n, b): (usize, [f64; 4])| {
                if n == 0 {
                    "none".to_owned()
                } else {
                    format!(
                        "{n} px in ({:.2}, {:.2})..({:.2}, {:.2}) mm",
                        b[0], b[1], b[2], b[3]
                    )
                }
            };
            println!(
                "{name}: {layer}: {:.4} of the ink differs; ours only {}, KiCad's only {}",
                c.share(),
                at(only[0]),
                at(only[1])
            );
            // A layer with next to no ink outside the zones makes any
            // pixel a large share: there only a shape missing (`far`)
            // fails, never a few pixels along edges.
            let differs = (c.share() > MAX_SHARE && c.diff > FEW_PX) || c.far.is_some();
            if differs
                && let Some((_, _, issue)) = KNOWN_GERBER
                    .iter()
                    .find(|(n, l, _)| *n == name && l == layer)
            {
                println!("{name}: {layer} differs, known ({issue})");
            } else if differs {
                failed.push(format!(
                    "{name}: {layer}'s copper differs from KiCad's: {:.4} of the ink, far from an edge at {:?} (edge reach {EDGE_REACH})",
                    c.share(),
                    c.far
                ));
            }
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// Every `altium-ref` line: its set, path and kind (`gerber-zip`, `pnp`).
fn altium_ref_lines() -> Vec<(String, String, String)> {
    std::fs::read_to_string(here().join("tests/import/pinned.txt"))
        .unwrap()
        .lines()
        .filter_map(|l| l.strip_prefix("altium-ref "))
        .map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            (f[0].to_owned(), f[3].replace("%20", " "), f[6].to_owned())
        })
        .collect()
}

/// A length as Altium writes it (`12.5mm`, `3937.0079mil`) in nanometres.
fn altium_length(text: &str) -> Option<i64> {
    let t = text.trim().trim_matches('"');
    let (v, per) = if let Some(v) = t.strip_suffix("mm") {
        (v, 1e6)
    } else {
        (t.strip_suffix("mil")?, 25_400.0)
    };
    let v: f64 = v.trim().parse().ok()?;
    Some((v * per).round() as i64)
}

/// A pick-and-place row: designator, reference point (nm, from the
/// board's origin), bottom, rotation (degrees).
#[derive(Debug)]
struct PnpRow {
    designator: String,
    at: [i64; 2],
    bottom: bool,
    rotation: f64,
}

/// Altium's pick-and-place, CSV (quoted, comma separated) or text
/// (columns by spaces): the designator, then six lengths (`Mid X`,
/// `Mid Y`, `Ref X`, `Ref Y`, `Pad X`, `Pad Y`), the side (`T`, `B`,
/// `Top`, `Bottom`) and the rotation; headers and blank lines skipped.
fn altium_pnp(text: &str) -> Vec<PnpRow> {
    let mut out = Vec::new();
    for line in text.lines() {
        let tokens: Vec<String> = if line.contains('"') {
            line.split(',')
                .map(|t| t.trim().trim_matches('"').to_owned())
                .collect()
        } else {
            line.split_whitespace().map(str::to_owned).collect()
        };
        let Some(j) = (1..tokens.len().saturating_sub(7))
            .find(|&j| tokens[j..j + 6].iter().all(|t| altium_length(t).is_some()))
        else {
            continue;
        };
        let len = |i: usize| altium_length(&tokens[j + i]).unwrap();
        let side = tokens[j + 6].to_ascii_uppercase();
        let Ok(rotation) = tokens[j + 7].parse::<f64>() else {
            continue;
        };
        out.push(PnpRow {
            designator: tokens[0].clone(),
            at: [len(2), len(3)],
            bottom: side.starts_with('B'),
            rotation,
        });
    }
    out
}

/// Pick-and-place rows of the Altium projects whose difference is
/// printed rather than asserted: (set, designator, why).
const KNOWN_ALTIUM_PNP: &[(&str, &str, &str)] = &[];

/// Copper layers of the Altium projects whose Gerber differs from ours
/// where it may not: (set, our layer, the most pixels of ours that may
/// lack Altium's copper, why). The ceiling sits a little over what the
/// difference is (LimeSDR's 12,867 to 16,763 since 22.B read its vias'
/// removed pads, 42,481 to 47,937 before), so a regression still fails.
const KNOWN_ALTIUM_GERBER: &[(&str, &str, usize, &str)] = &[
    ("limesdr-usb", "in1", 18_500, OUTPUT_LEFT_OUT),
    ("limesdr-usb", "in2", 17_500, OUTPUT_LEFT_OUT),
    ("limesdr-usb", "in3", 18_000, OUTPUT_LEFT_OUT),
    ("limesdr-usb", "in4", 14_500, OUTPUT_LEFT_OUT),
    ("limesdr-usb", "in5", 18_000, OUTPUT_LEFT_OUT),
    ("limesdr-usb", "in6", 18_500, OUTPUT_LEFT_OUT),
    ("limesdr-usb", "in7", 17_000, OUTPUT_LEFT_OUT),
    ("limesdr-usb", "in8", 17_500, OUTPUT_LEFT_OUT),
    ("limesdr-usb", "in9", 18_500, OUTPUT_LEFT_OUT),
    ("limesdr-usb", "in10", 18_500, OUTPUT_LEFT_OUT),
];

/// What LimeSDR's Gerbers still leave out that its PcbDoc doesn't say
/// (ryueda 22.B, #1402): on every inner layer, about 14 through pads
/// (J13–J21, LEDS1 and LEDS2) and vias with no removal flag that connect
/// to nothing there, which Altium's output removed (its CAM's
/// unconnected mid-layer pads option; no Pads6 field or other stream
/// says so). The vias' own flags (1,401 vias) are read, and `flashed`
/// judges the rest; checked by matching ours' flashes against Altium's.
const OUTPUT_LEFT_OUT: &str =
    "Altium's output removed unconnected inner pads its PcbDoc doesn't record (#1402)";

/// The pinned Altium projects against the outputs their repositories
/// publish (ryueda 11.D): each pick-and-place row (gbpp's and LimeSDR's
/// zips, us-plus-cpm's CSV) where the import placed that designator,
/// within 1 µm and 0.01° after the board's origin, on its side; and each
/// copper layer's Gerber (`GTL`, `G1`… inner in order, `GBL`) against
/// ryueda's own package, both rasterised by gerbv at about 0.05 mm: every
/// pixel of ryueda's copper, its pours deleted (they are refilled), is
/// copper in Altium's within one pixel. Without gerbv the Gerbers are
/// skipped, saying so, unless `RYUEDA_REQUIRE_GERBV=1` (the devcontainer);
/// without the fetch, the sets, unless `RYUEDA_REQUIRE_ALTIUM=1`.
///
/// ```sh
/// sh scripts/fetch-import-corpus.sh --no-kicad
/// RYUEDA_REQUIRE_GERBV=1 RYUEDA_REQUIRE_ALTIUM=1 cargo test -p ryueda --release --test import_corpus -- --ignored pinned_altium_projects_against --nocapture
/// ```
#[test]
#[ignore = "needs scripts/fetch-import-corpus.sh, and gerbv for the Gerbers: the devcontainer"]
fn pinned_altium_projects_against_their_outputs() {
    use gerbv_support::have_gerbv;
    let require = std::env::var("RYUEDA_REQUIRE_ALTIUM").is_ok_and(|v| v == "1");
    let dir = corpus().join("altium-projects");
    let projects = altium_project_lines();
    let refs = altium_ref_lines();
    let sets: BTreeSet<&String> = refs.iter().map(|r| &r.0).collect();
    let gerbv = have_gerbv();
    let mut failed = Vec::new();
    for set in sets {
        let file = |ext: &str| {
            projects
                .iter()
                .filter(|l| &l.0 == set && l.1.to_ascii_lowercase().ends_with(ext))
                .map(|l| dir.join(set).join(&l.1))
                .collect::<Vec<_>>()
        };
        let Some(prj) = file(".prjpcb").into_iter().next() else {
            failed.push(format!("{set}: no project line"));
            continue;
        };
        if !prj.is_file() {
            assert!(
                !require,
                "no {}: run scripts/fetch-import-corpus.sh",
                prj.display()
            );
            println!("{set}: not fetched, skipped");
            continue;
        }
        let stem = prj
            .file_stem()
            .unwrap()
            .to_string_lossy()
            .to_ascii_lowercase();
        let boards = file(".pcbdoc");
        let pcbdoc = boards
            .iter()
            .find(|b| {
                b.file_stem()
                    .unwrap()
                    .to_string_lossy()
                    .to_ascii_lowercase()
                    == stem
            })
            .or(boards.first())
            .expect("a board")
            .clone();
        let doc = ryueda::altium::pcb::read(&std::fs::read(&pcbdoc).unwrap()).unwrap();
        let origin = [
            doc.board
                .get("ORIGINX")
                .and_then(altium_length)
                .unwrap_or(0),
            doc.board
                .get("ORIGINY")
                .and_then(altium_length)
                .unwrap_or(0),
        ];
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("p");
        std::fs::create_dir_all(&root).unwrap();
        ok(&root, &["init"]);
        let a = ok(&root, &["import", "design", prj.to_str().unwrap()]);
        let board = a["boards"][0].as_str().expect("a board").to_owned();
        let show = ok(&root, &["board", "show", &board]);
        let placed: BTreeMap<String, Value> = show["occurrences"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|o| o["placement"].is_object())
            .map(|o| {
                (
                    o["refdes"].as_str().unwrap_or("").to_owned(),
                    o["placement"].clone(),
                )
            })
            .collect();
        for (_, path, kind) in refs.iter().filter(|r| &r.0 == set) {
            let at = dir.join(set).join(path);
            // The rows: a CSV, or a zip's `Pick Place` text.
            let pnp_files: Vec<PathBuf> = match kind.as_str() {
                "pnp" => vec![at.clone()],
                "gerber-zip" => files_under(&PathBuf::from(format!("{}.d", at.display())))
                    .into_iter()
                    .filter(|p| {
                        p.to_string_lossy()
                            .to_ascii_lowercase()
                            .contains("pick place")
                            && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("txt"))
                    })
                    .collect(),
                _ => Vec::new(),
            };
            for f in &pnp_files {
                let text = String::from_utf8_lossy(&std::fs::read(f).unwrap()).into_owned();
                let rows = altium_pnp(&text);
                if rows.is_empty() {
                    failed.push(format!("{set}: no rows read in {}", f.display()));
                }
                let mut bad = 0usize;
                for r in &rows {
                    let known = KNOWN_ALTIUM_PNP
                        .iter()
                        .find(|k| k.0 == set && k.1 == r.designator);
                    let why = match placed.get(&r.designator) {
                        None => Some("not placed".to_owned()),
                        Some(p) => {
                            let ours = [p["at"][0].as_i64().unwrap(), p["at"][1].as_i64().unwrap()];
                            let want = [r.at[0] + origin[0], r.at[1] + origin[1]];
                            let bottom = p["side"].as_str() == Some("bottom");
                            // A bottom part turns Altium's angle plus 180°
                            // in ryueda (`altium::board::placement`).
                            let rot = p["rotation_mdeg"].as_i64().unwrap_or(0) as f64 / 1000.0
                                - if bottom { 180.0 } else { 0.0 };
                            let turn = (rot - r.rotation).rem_euclid(360.0);
                            if (ours[0] - want[0]).abs() > 1_000
                                || (ours[1] - want[1]).abs() > 1_000
                            {
                                Some(format!("at {ours:?}, the file's {want:?}"))
                            } else if turn.min(360.0 - turn) > 0.01 {
                                Some(format!("turned {rot}°, the file's {}°", r.rotation))
                            } else if bottom != r.bottom {
                                Some(format!("bottom {bottom}, the file's {}", r.bottom))
                            } else {
                                None
                            }
                        }
                    };
                    match (why, known) {
                        (None, _) => {}
                        (Some(w), Some(k)) => {
                            println!("{set}: {}: {w} (known: {})", r.designator, k.2)
                        }
                        (Some(w), None) => {
                            bad += 1;
                            if bad <= 12 {
                                failed.push(format!("{set}: {}: {w}", r.designator));
                            }
                        }
                    }
                }
                println!(
                    "{set}: {} pick-and-place rows of {}, {bad} differ",
                    rows.len(),
                    f.file_name().unwrap().to_string_lossy()
                );
                if bad > 12 {
                    failed.push(format!("{set}: … {bad} rows differ in all"));
                }
            }
            if kind != "gerber-zip" {
                continue;
            }
            if !gerbv {
                println!("{set}: gerbv isn't here: the Gerbers skipped (the devcontainer has it)");
                continue;
            }
            altium_gerbers(
                set,
                &root,
                &board,
                &show,
                &PathBuf::from(format!("{}.d", at.display())),
                origin,
                tmp.path(),
                &mut failed,
            );
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// The import's account of its source's rules: mapped, restricting
/// nothing, and dropped whole, by name, sorted.
fn accounted(import: &Value) -> Option<(Vec<String>, Vec<String>)> {
    let note = import["notes"]["list"]
        .as_array()?
        .iter()
        .find(|n| n["code"] == "import_ignored" && n["details"]["item"] == "rules")?;
    let of = |k: &str| -> Vec<String> {
        note["details"][k]
            .as_array()
            .into_iter()
            .flatten()
            .map(|v| v.as_str().unwrap_or("").to_owned())
            .collect()
    };
    let mut all = [of("mapped"), of("no_constraint"), of("dropped")].concat();
    all.sort();
    Some((all, of("dropped")))
}

/// ryueda 16.J (#1577): every rule the pinned projects state and enable is
/// a rule of the board, one that restricts nothing, or named in a note:
/// none is lost in silence.
#[test]
#[ignore = "needs scripts/fetch-import-corpus.sh: run in release once fetched"]
fn every_source_rule_is_accounted() {
    let mut failed = Vec::new();
    let mut judge = |set: &str, want: Vec<String>, project: &Path| {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("p");
        std::fs::create_dir_all(&root).unwrap();
        ok(&root, &["init"]);
        let a = ok(&root, &["import", "design", project.to_str().unwrap()]);
        let named: BTreeSet<&str> = dropped_rules(&a)
            .iter()
            .filter_map(|n| n["details"]["item"].as_str())
            .collect();
        let Some((got, dropped)) = accounted(&a) else {
            // Nothing ignored and nothing disabled: no account is given,
            // so only what is named can be judged.
            println!("{set}: {} rules, {} named", want.len(), named.len());
            return;
        };
        println!(
            "{set}: {} rules, {} dropped whole",
            want.len(),
            dropped.len()
        );
        if got != want {
            failed.push(format!(
                "{set}: the source has {want:?}, the account {got:?}"
            ));
        }
        for d in dropped.iter().filter(|d| !named.contains(d.as_str())) {
            failed.push(format!("{set}: {d} is dropped with no note"));
        }
    };
    let dir = corpus().join("altium-projects");
    let lines = altium_project_lines();
    let sets: BTreeSet<&String> = lines.iter().map(|l| &l.0).collect();
    let mut seen = 0;
    for set in sets {
        let of = |ext: &str| -> Vec<PathBuf> {
            lines
                .iter()
                .filter(|l| &l.0 == set && l.1.to_ascii_lowercase().ends_with(ext))
                .map(|l| dir.join(set).join(&l.1))
                .collect()
        };
        let (prj, boards) = (of(".prjpcb"), of(".pcbdoc"));
        // More than one board: which one the import takes is its choice.
        let ([prj], [board]) = (&prj[..], &boards[..]) else {
            println!("{set}: {} boards, skipped", boards.len());
            continue;
        };
        if !prj.is_file() {
            assert!(
                std::env::var_os("RYUEDA_REQUIRE_ALTIUM").is_none(),
                "no {}: run scripts/fetch-import-corpus.sh",
                prj.display()
            );
            println!("{set}: not fetched, skipped");
            continue;
        }
        let doc = ryueda::altium::pcb::read(&std::fs::read(board).unwrap()).unwrap();
        let mut want: Vec<String> = doc
            .rules
            .iter()
            .filter(|r| {
                !r.get("ENABLED")
                    .is_some_and(|v| v.eq_ignore_ascii_case("FALSE"))
            })
            .map(|r| r.get("NAME").unwrap_or("").to_owned())
            .collect();
        want.sort();
        judge(set, want, prj);
        seen += 1;
    }
    for name in pinned() {
        let Ok(project) = std::fs::read_to_string(corpus().join(&name).join("PROJECT")) else {
            println!("{name}: not fetched, skipped");
            continue;
        };
        let project = PathBuf::from(project.trim());
        let Ok(text) = std::fs::read_to_string(project.with_extension("kicad_dru")) else {
            continue;
        };
        let dru = ryueda::kicad::dru::read(&text, "rules").unwrap();
        let mut want: Vec<String> = dru.rules.iter().map(|r| r.name.clone()).collect();
        want.sort();
        judge(&name, want, &project);
        seen += 1;
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
    println!("{seen} rule files accounted for");
}

/// ryueda 16.C (#1549, the design's gate): gbpp's polygon rules come in
/// as rules (none of its PolygonConnect or PlaneConnect rules dropped,
/// some scoped), and its pours filled under them give each copper layer
/// within 1% of the copper area of Altium's own Gerbers.
/// `RYUEDA_REQUIRE_ALTIUM=1 cargo test -p ryueda --release --test
/// import_corpus -- --ignored gbpp_pours --nocapture`.
#[test]
#[ignore = "needs scripts/fetch-import-corpus.sh, and gerbv: the devcontainer"]
fn gbpp_pours_match_altiums_copper() {
    let require = std::env::var("RYUEDA_REQUIRE_ALTIUM").is_ok_and(|v| v == "1");
    let dir = corpus().join("altium-projects/gbpp");
    let prj = dir.join("001/gbpp.PrjPcb");
    if !prj.is_file() {
        assert!(
            !require,
            "no {}: run scripts/fetch-import-corpus.sh",
            prj.display()
        );
        println!("gbpp: not fetched, skipped");
        return;
    }
    assert!(
        gerbv_support::have_gerbv(),
        "gerbv: the devcontainer has it"
    );
    let doc =
        ryueda::altium::pcb::read(&std::fs::read(dir.join("001/main.PcbDoc")).unwrap()).unwrap();
    let origin = [
        doc.board
            .get("ORIGINX")
            .and_then(altium_length)
            .unwrap_or(0),
        doc.board
            .get("ORIGINY")
            .and_then(altium_length)
            .unwrap_or(0),
    ];
    // The rules that shape poured copper: clearances and connections.
    let shaping = |k: &str| matches!(k, "Clearance" | "PolygonConnect" | "PlaneConnect");
    for r in &doc.rules {
        let kind = r.get("RULEKIND").unwrap_or("");
        if shaping(kind) {
            println!(
                "gbpp rule {kind} {}: {}",
                r.get("NAME").unwrap_or(""),
                r.0.iter()
                    .map(|(k, v)| format!("{k}={v}"))
                    .collect::<Vec<_>>()
                    .join("|")
            );
        }
    }
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("p");
    std::fs::create_dir_all(&root).unwrap();
    ok(&root, &["init"]);
    let a = ok(&root, &["import", "design", prj.to_str().unwrap()]);
    let board = a["boards"][0].as_str().expect("a board").to_owned();
    // The import's notes are its answer's (`notes.list`), not the record's.
    let notes = a["notes"]["list"].as_array().expect("the import's notes");
    let dropped: Vec<&Value> = notes
        .iter()
        .filter(|n| {
            n["code"] == "import_rule_dropped" && n["details"]["kind"].as_str().is_some_and(shaping)
        })
        .collect();
    for n in notes.iter().filter(|n| n["code"] == "import_rule_dropped") {
        println!("gbpp dropped: {n}");
    }
    assert!(dropped.is_empty(), "{dropped:#?}");
    let rules: Value = serde_json::from_slice(
        &std::fs::read(root.join("boards").join(&board).join("rules.json")).unwrap(),
    )
    .unwrap();
    println!("gbpp rules: {rules}");
    assert!(
        rules["scoped"].as_object().is_some_and(|s| !s.is_empty()),
        "{rules}"
    );
    let show = ok(&root, &["board", "show", &board]);
    let zip = dir.join("gbpp-001_rev0_20210808_gerber.zip.d");
    let mut failed = Vec::new();
    altium_copper(
        "gbpp",
        &root,
        &board,
        &show,
        &zip,
        origin,
        tmp.path(),
        &mut failed,
        true,
    );
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// Every file under `dir`, sorted.
fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

/// One project's copper Gerbers against Altium's (see
/// `pinned_altium_projects_against_their_outputs`).
#[allow(clippy::too_many_arguments)]
fn altium_gerbers(
    set: &str,
    root: &Path,
    board: &str,
    show: &Value,
    theirs_dir: &Path,
    origin: [i64; 2],
    tmp: &Path,
    failed: &mut Vec<String>,
) {
    altium_copper(
        set, root, board, show, theirs_dir, origin, tmp, failed, false,
    );
}

/// The layers whose copper the owner accepted beyond the gate's 1%
/// (ryueda 16.C, option (a), 2026-12-20): gbpp measured bottom 1.21% and
/// in1 1.08% from Altium's, put down to Altium removing islands under
/// about 1.6 mm², which ryueda's pours can't yet (#1787). Each bound is
/// the measured miss and a little; every other layer keeps 1%. When #1787
/// lands, delete these and the gate is 1% again.
const AREA_BOUNDS: [(&str, f64); 2] = [("bottom", 0.0125), ("in1", 0.0110)];

/// [`altium_gerbers`], or with `area` (ryueda 16.C, gbpp's gate) the
/// pours kept, filled under the imported rules, and each layer's copper
/// area held within 1% of Altium's (or its [`AREA_BOUNDS`]).
#[allow(clippy::too_many_arguments)]
fn altium_copper(
    set: &str,
    root: &Path,
    board: &str,
    show: &Value,
    theirs_dir: &Path,
    origin: [i64; 2],
    tmp: &Path,
    failed: &mut Vec<String>,
    area: bool,
) {
    use gerbv_support::gerbv_raster;
    // Our copper without its pours (refilled by design, so compared with
    // nothing): every pour deleted before the export, unless by area.
    let pours = if area {
        serde_json::json!({})
    } else {
        ok(root, &["board", "show", board, "--pours"])
    };
    let ids: Vec<String> = pours["pours"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| p["id"].as_str().map(str::to_owned))
        .collect();
    if !ids.is_empty() {
        // Without its pours a net falls into islands, and DRC judges what
        // the pours joined (#2339): the write is ours, not the board's.
        let mut args = vec!["board", "pour", "delete", board, "--allow-errors"];
        args.extend(ids.iter().map(String::as_str));
        // Nothing but those findings is let through.
        for f in ok(root, &args)["allowed"].as_array().into_iter().flatten() {
            assert_eq!(f["code"], "drc_mask_clearance", "{board}: {f}");
        }
    }
    let fab = tmp.join("fab");
    ok(
        root,
        &[
            "board",
            "export",
            board,
            "--out",
            fab.to_str().unwrap(),
            "--allow-errors",
        ],
    );
    // Ours by layer name (`-copper-top.`, `-copper-in1.`…), Altium's by
    // extension: GTL, G1…Gn in order, GBL.
    let ours_of = |layer: &str| {
        files_under(&fab).into_iter().find(|p| {
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .contains(&format!("-copper-{layer}."))
        })
    };
    let theirs: Vec<PathBuf> = files_under(theirs_dir);
    let ext = |p: &Path| {
        p.extension()
            .map(|e| e.to_string_lossy().to_ascii_uppercase())
            .unwrap_or_default()
    };
    let mut inner: Vec<(u32, PathBuf)> = theirs
        .iter()
        .filter_map(|p| Some((ext(p).strip_prefix('G')?.parse::<u32>().ok()?, p.clone())))
        .collect();
    inner.sort();
    let mut pairs: Vec<(String, PathBuf)> = Vec::new();
    for (layer, want) in [("top", "GTL"), ("bottom", "GBL")] {
        match theirs.iter().find(|p| ext(p) == want) {
            Some(p) => pairs.push((layer.to_owned(), p.clone())),
            None => failed.push(format!("{set}: no {want} Gerber")),
        }
    }
    let ours_inner: Vec<String> = (1..=64)
        .map(|k| format!("in{k}"))
        .filter(|l| ours_of(l).is_some())
        .collect();
    if ours_inner.len() != inner.len() {
        failed.push(format!(
            "{set}: {} inner copper layers, Altium's Gerbers {}",
            ours_inner.len(),
            inner.len()
        ));
    }
    for (l, (_, p)) in ours_inner.iter().zip(&inner) {
        pairs.push((l.clone(), p.clone()));
    }
    // The window: the outline's box and a millimetre, about 0.05 mm a
    // pixel.
    let pts: Vec<[i64; 2]> =
        serde_json::from_value::<Vec<Value>>(show["board"]["outline"]["edges"].clone())
            .unwrap_or_default()
            .iter()
            .filter_map(|e| Some([e["to"][0].as_i64()?, e["to"][1].as_i64()?]))
            .collect();
    let (minx, maxx) = (
        pts.iter().map(|p| p[0]).min().unwrap() - 1_000_000,
        pts.iter().map(|p| p[0]).max().unwrap() + 1_000_000,
    );
    let (miny, maxy) = (
        pts.iter().map(|p| p[1]).min().unwrap() - 1_000_000,
        pts.iter().map(|p| p[1]).max().unwrap() + 1_000_000,
    );
    let dpi = 508u32;
    let npp = 25_400_000.0 / f64::from(dpi);
    let (w, h) = (
        ((maxx - minx) as f64 / npp).ceil() as usize,
        ((maxy - miny) as f64 / npp).ceil() as usize,
    );
    let window = |dx: i64, dy: i64| ryu_board::geom::Rect {
        min: ryu_board::geom::Point::new(minx - dx, miny - dy),
        max: ryu_board::geom::Point::new(maxx - dx, maxy - dy),
    };
    // Altium's Gerbers from its absolute origin or the board's: the one
    // the top layer agrees with.
    let mut offset: Option<[i64; 2]> = None;
    for (layer, theirs_file) in &pairs {
        let Some(ours_file) = ours_of(layer) else {
            failed.push(format!("{set}: no Gerber of ours for {layer}"));
            continue;
        };
        let (ours, _) = gerbv_raster(&ours_file, dpi, Some((window(0, 0), w, h)), tmp);
        // Ours inked where Altium's has no copper within one pixel.
        let missing = |theirs: &gerbv_support::Raster| {
            let mut n = 0usize;
            let mut bbox = [i64::MAX, i64::MAX, i64::MIN, i64::MIN];
            for py in 0..ours.h as i64 {
                for px in 0..ours.w as i64 {
                    if ours.at(px, py) != Some(true) || ours.tie(px, py) {
                        continue;
                    }
                    let near = (-1..=1)
                        .any(|dy| (-1..=1).any(|dx| theirs.at(px + dx, py + dy) == Some(true)));
                    if !near {
                        n += 1;
                        bbox = [
                            bbox[0].min(px),
                            bbox[1].min(py),
                            bbox[2].max(px),
                            bbox[3].max(py),
                        ];
                    }
                }
            }
            (n, bbox)
        };
        let ink = ours.ink.iter().filter(|i| **i).count();
        if ink == 0 {
            failed.push(format!("{set}: {layer}: no copper of ours to compare"));
            continue;
        }
        let (n, bbox, theirs) = match offset {
            Some(o) => {
                let (t, _) = gerbv_raster(theirs_file, dpi, Some((window(o[0], o[1]), w, h)), tmp);
                let (n, b) = missing(&t);
                (n, b, t)
            }
            None => {
                let mut best: Option<(usize, [i64; 4], [i64; 2], gerbv_support::Raster)> = None;
                for o in [[0, 0], origin] {
                    let (t, _) =
                        gerbv_raster(theirs_file, dpi, Some((window(o[0], o[1]), w, h)), tmp);
                    let (n, b) = missing(&t);
                    if best.as_ref().is_none_or(|x| n < x.0) {
                        best = Some((n, b, o, t));
                    }
                }
                let (n, b, o, t) = best.unwrap();
                offset = Some(o);
                println!("{set}: Altium's Gerbers from {o:?} nm");
                (n, b, t)
            }
        };
        if area {
            let theirs_ink = theirs.ink.iter().filter(|i| **i).count();
            let px = (npp / 1e6) * (npp / 1e6);
            let (a, b) = (ink as f64 * px, theirs_ink as f64 * px);
            let off = if b > 0.0 { (a - b).abs() / b } else { 1.0 };
            println!(
                "{set}: {layer}: ours {a:.1} mm², Altium's {b:.1} mm², {:.2}% apart",
                off * 100.0
            );
            let bound = AREA_BOUNDS
                .iter()
                .find(|(l, _)| *l == layer.as_str())
                .map_or(0.01, |(_, b)| *b);
            if off >= bound {
                failed.push(format!(
                    "{set}: {layer}: copper {:.2}% from Altium's",
                    off * 100.0
                ));
            }
            continue;
        }
        let mm = |px: i64, py: i64| {
            (
                (minx as f64 + (px as f64 + 0.5) * npp) / 1e6,
                (maxy as f64 - (py as f64 + 0.5) * npp) / 1e6,
            )
        };
        let place = if n == 0 {
            String::new()
        } else {
            let (a, b) = (mm(bbox[0], bbox[3]), mm(bbox[2], bbox[1]));
            format!(" in ({:.2}, {:.2})..({:.2}, {:.2}) mm", a.0, a.1, b.0, b.1)
        };
        println!(
            "{set}: {layer} ({}): {n} of {ink} pixels of ours not copper in Altium's{place}",
            theirs_file.file_name().unwrap().to_string_lossy()
        );
        if n > FEW_PX {
            match KNOWN_ALTIUM_GERBER
                .iter()
                .find(|k| k.0 == set && k.1 == layer && n <= k.2)
            {
                Some(k) => println!("{set}: {layer} known, at most {} ({})", k.2, k.3),
                None => failed.push(format!(
                    "{set}: {layer}: {n} pixels of ours not copper in Altium's{place}"
                )),
            }
        }
    }
}

/// The gate (design 1145, plan 11.F): each agent round's writes
/// (`tests/support/gate_kicad.rs`, `gate_altium.rs`) replayed into an
/// empty project, `{source}` the fetched copy of its pinned source. The
/// import checks clean against its source, the part the brief swapped is
/// an 0805, no finding was waived, `board drc` finds no error, and the
/// fabrication package exports without `--allow-errors`.
#[test]
#[ignore = "needs the fetched import corpus: scripts/fetch-import-corpus.sh --no-kicad"]
fn the_gate_rounds_replay() {
    let require = std::env::var("RYUEDA_REQUIRE_ALTIUM").is_ok_and(|v| v == "1");
    let kicad = std::fs::read_to_string(corpus().join("gb-cart256k-a/PROJECT"))
        .ok()
        .and_then(|p| Path::new(p.trim()).parent().map(Path::to_path_buf));
    let gbpp = Some(corpus().join("altium-projects/gbpp/001"));
    let cases = [
        ("gate-kicad", kicad, gate_kicad::script(), "C4"),
        ("gate-altium", gbpp, gate_altium::script(), "C8"),
    ];
    for (name, source, script, swapped) in cases {
        let Some(source) = source.filter(|p| p.is_dir()) else {
            assert!(
                !require,
                "{name}: no source: run scripts/fetch-import-corpus.sh"
            );
            println!("{name}: not fetched, skipped");
            continue;
        };
        assert!(
            !script.iter().any(|a| a.len() > 1
                && a[0] == "board"
                && a[1] == "waive"
                && !a.iter().any(|x| x == "--from-import")),
            "{name}: the round waived a finding of its own making"
        );
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("p");
        std::fs::create_dir_all(&root).unwrap();
        ok(&root, &["init"]);
        let src = source.to_str().unwrap();
        for args in &script {
            let args: Vec<String> = args.iter().map(|a| a.replace("{source}", src)).collect();
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            // The KiCad round waived the source's silk over pads. Text as
            // wide as KiCad's own (ryueda 27.C) lies over none, so the
            // command, kept as the round gave it, has nothing to waive.
            if name == "gate-kicad" && args.starts_with(&["board", "waive"]) {
                let (code, e) = ryueda(&root, &args);
                assert_eq!(
                    (code, &e["error"]["code"]),
                    (1, &serde_json::json!("finding_not_found")),
                    "{name}: {e}"
                );
                continue;
            }
            ok(&root, &args);
        }
        let imports = ok(&root, &["import", "list"]);
        let import = imports["imports"][0]["name"]
            .as_str()
            .unwrap_or_else(|| panic!("{name}: no import: {imports}"))
            .to_owned();
        let check = ok(&root, &["import", "check", &import]);
        assert_eq!(check["ok"], true, "{name}: {check}");
        let boards = ok(&root, &["board", "list"]);
        let board = boards["boards"][0]["id"]
            .as_str()
            .expect("a board")
            .to_owned();
        let show = ok(&root, &["board", "show", &board]);
        let fp = show["occurrences"]
            .as_array()
            .unwrap()
            .iter()
            .find(|o| o["refdes"] == swapped)
            .and_then(|o| o["footprint"].as_str())
            .unwrap_or_default()
            .to_owned();
        assert!(fp.contains("0805"), "{name}: {swapped} is {fp}");
        let (code, drc) = ryueda(&root, &["board", "drc", &board, "--brief"]);
        assert_eq!(code, 0, "{name}: {drc}");
        assert_eq!(drc["result"]["errors"], 0, "{name}: {drc}");
        // Every waiver the round wrote is the import's (ryueda 22.C,
        // question 1928): its finding is one the source carried.
        let full = ok(&root, &["board", "drc", &board]);
        for f in full["findings"].as_array().unwrap() {
            if !f["waived"].is_null() {
                assert_eq!(
                    f["from_source"], true,
                    "{name}: a waived finding the source didn't carry: {f}"
                );
            }
        }
        let fab = tmp.path().join("fab");
        let export = ok(
            &root,
            &["board", "export", &board, "--out", fab.to_str().unwrap()],
        );
        assert_eq!(export["allow_errors"], false, "{name}: {export}");
        println!(
            "{name}: {} writes replayed; {import} checks clean, {swapped} {fp}, DRC {} warnings, exported",
            script.len(),
            drc["result"]["warnings"]
        );
    }
}

/// gbpp's board text, imported and exported, sits where its designer's
/// own Gerbers draw it (#1685). For each board-level text on the top and
/// bottom silk, the strokes about its place in ryueda's silk Gerber and
/// in Altium's (after the outlines' offset) are boxed: across the
/// reading direction their edges are within 0.1 mm, and along it the
/// box's nearer end is within 0.35 mm. Only one end is held, because
/// ryueda's stroke font is longer than Altium's. The bottom strings'
/// glyphs run Altium's way (#1814): Altium mirrors, then turns, so the
/// import stores a bottom string's turn negated; before ryueda 26.B the
/// vertical ones ran backwards (CHG5V+'s `+`, 0.32 mm in, sat where
/// Altium's `C` does). Before ryueda 23.B every string was centred on its
/// corner: 0.4 mm off across, and half its length along.
#[test]
#[ignore = "needs the fetched import corpus: scripts/fetch-import-corpus.sh --no-kicad"]
fn pinned_gbpp_text_sits_where_altium_draws_it() {
    let src = corpus().join("altium-projects/gbpp/001/gbpp.PrjPcb");
    let gerbers = corpus().join("altium-projects/gbpp/gbpp-001_rev0_20210808_gerber.zip.d");
    if !src.exists() || !gerbers.exists() {
        assert!(
            std::env::var("RYUEDA_REQUIRE_ALTIUM").as_deref() != Ok("1"),
            "gbpp isn't fetched: run scripts/fetch-import-corpus.sh"
        );
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("p");
    std::fs::create_dir_all(&root).unwrap();
    ok(&root, &["init"]);
    let a = ok(&root, &["import", "design", src.to_str().unwrap()]);
    let board = a["boards"][0].as_str().unwrap().to_owned();
    let fab = tmp.path().join("fab");
    ok(
        &root,
        &[
            "board",
            "export",
            &board,
            "--out",
            fab.to_str().unwrap(),
            "--allow-errors",
        ],
    );
    let read = |p: &Path| strokes::read(&std::fs::read_to_string(p).unwrap());
    // The offset from Altium's frame to ryueda's: the outlines' lower lefts.
    let (alt_o, ryu_o) = (
        strokes::lower_left(&read(&gerbers.join("main.GM1"))),
        strokes::lower_left(&read(&fab.join("main-profile.gm1"))),
    );
    let off = [ryu_o[0] - alt_o[0], ryu_o[1] - alt_o[1]];
    // Altium's own mirror flag on each silk string (ryueda 26.B, #1814):
    // the board document's text primitives on the overlays (33 top, 34
    // bottom), by string; and how many there are of each kind.
    let pcbdoc = std::fs::read_dir(src.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| {
            p.extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("PcbDoc"))
        })
        .expect("gbpp's board document");
    let doc = ryueda::altium::pcb::read(&std::fs::read(&pcbdoc).unwrap()).unwrap();
    let mut flags: BTreeMap<(u8, String), bool> = BTreeMap::new();
    let mut kinds: BTreeMap<(u8, &str, bool), usize> = BTreeMap::new();
    for (_, _, _, p) in &doc.prims {
        if let ryueda::altium::pcblib::Prim::Text {
            layer,
            text,
            wide,
            mirrored,
            comment,
            designator,
            ..
        } = p
            && (*layer == 33 || *layer == 34)
        {
            let t = u32::try_from(*wide)
                .ok()
                .and_then(|w| doc.wide.get(&w))
                .cloned()
                .unwrap_or_else(|| text.clone());
            let kind = if *designator {
                "designator"
            } else if *comment {
                "comment"
            } else {
                "text"
            };
            *kinds.entry((*layer, kind, *mirrored)).or_default() += 1;
            flags.insert((*layer, t), *mirrored);
        }
    }
    println!("Altium's overlay strings (layer, kind, MIRROR): {kinds:?}");
    let mut seen = 0;
    // The placed designators as ryueda draws them (#1815).
    let designators = {
        let p = ryueda::project::Project::load(&root).unwrap();
        let b = p
            .boards
            .iter()
            .find(|(k, _)| k.as_str() == board)
            .unwrap()
            .1;
        ryueda::board::shapes::build(&p, b).unwrap().designators
    };
    let (mut placed, mut unturned) = (0, 0);
    // The strings whose glyph order is held (#1814).
    const ORDERED: [&str; 4] = ["GND", "CHG5V+", "VBAT+", "VBAT-"];
    let mut ordered = 0;
    for (layer, alt, ryu) in [
        ("silk.top", "main.GTO", "main-silk-top.gto"),
        ("silk.bottom", "main.GBO", "main-silk-bottom.gbo"),
    ] {
        let a: Vec<strokes::Seg> = read(&gerbers.join(alt))
            .into_iter()
            .map(|s| [s[0] + off[0], s[1] + off[1], s[2] + off[0], s[3] + off[1]])
            .collect();
        let r = read(&fab.join(ryu));
        let dir = root.join("boards").join(&board).join("drawings");
        let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        files.sort();
        for f in files {
            let d: Value = serde_json::from_slice(&std::fs::read(f).unwrap()).unwrap();
            if d["type"] != "text" || d["layer"] != layer {
                continue;
            }
            let text = d["text"].as_str().unwrap();
            let at = [
                d["at"][0].as_f64().unwrap() / 1e6,
                d["at"][1].as_f64().unwrap() / 1e6,
            ];
            let rot = d["rotation_mdeg"].as_i64().unwrap();
            let size = d["size_nm"][0].as_f64().unwrap() / 1e6;
            // A window about the place, wider than either font's string.
            let n = text.chars().count() as f64;
            let half = [n * size * 0.6 + 0.3, size / 2.0 + 0.15];
            let deg = rot as f64 / 1000.0;
            let (Some(ab), Some(rb)) = (
                strokes::within(&a, at, deg, half),
                strokes::within(&r, at, deg, half),
            ) else {
                panic!("{layer} {text}: no strokes about {at:?} in one of the Gerbers");
            };
            let along_x = rot.rem_euclid(180_000) == 0;
            let (u, v) = if along_x { (0, 1) } else { (1, 0) };
            let along = (ab[u] - rb[u]).abs().min((ab[u + 2] - rb[u + 2]).abs());
            let across = (ab[v] - rb[v]).abs().max((ab[v + 2] - rb[v + 2]).abs());
            println!(
                "{layer} {text:>8} ryueda {rb:.2?} Altium {ab:.2?} along {along:.3} across {across:.3} mm"
            );
            // Glyph order: Altium's ink along the string against ryueda's,
            // and against ryueda's reversed (a string drawn the other way).
            let bins = (n as usize * 4).max(8);
            let pa = strokes::profile(&a, at, deg, half, bins);
            let pr = strokes::profile(&r, at, deg, half, bins);
            let rev: Vec<f64> = pr.iter().rev().copied().collect();
            let (same, other) = (
                strokes::correlation(&pa, &pr),
                strokes::correlation(&pa, &rev),
            );
            let alt_layer = if layer == "silk.top" { 33 } else { 34 };
            println!(
                "  glyph order: {} (same way {same:.2}, reversed {other:.2}); Altium MIRROR {:?}, ryueda drawn mirrored {}",
                if same >= other {
                    "as Altium's"
                } else {
                    "REVERSED"
                },
                flags.get(&(alt_layer, text.to_owned())),
                layer == "silk.bottom"
            );
            // In two dimensions, 0.1 mm cells: Altium's ink against
            // ryueda's as drawn, mirrored along the string, mirrored
            // across it, and turned a half turn. The best says how
            // ryueda's string differs from Altium's, if it does.
            let (cols, rows) = (
                ((2.0 * half[0]) / 0.1).ceil() as usize,
                ((2.0 * half[1]) / 0.1).ceil() as usize,
            );
            let ra = strokes::raster(&a, at, deg, half, cols, rows);
            let rr = strokes::raster(&r, at, deg, half, cols, rows);
            let scores: Vec<(&str, f64)> = [
                ("as drawn", false, false),
                ("mirrored along", true, false),
                ("mirrored across", false, true),
                ("half turn", true, true),
            ]
            .into_iter()
            .map(|(name, u, v)| {
                (
                    name,
                    strokes::correlation(&ra, &strokes::flipped(&rr, cols, rows, u, v)),
                )
            })
            .collect();
            let best = scores.iter().max_by(|x, y| x.1.total_cmp(&y.1)).unwrap();
            println!(
                "  2D: best {} ({})",
                best.0,
                scores
                    .iter()
                    .map(|(n, c)| format!("{n} {c:.2}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            // The same with ryueda's string fitted to Altium's first, since
            // the two fonts' widths differ: the best over one range of
            // scales and shifts along the string, for each way it can read.
            let fitted = |mirrored: bool| -> f64 {
                let turn = deg.to_radians();
                let dir = [ryu_math::cos(turn), ryu_math::sin(turn)];
                let mut best = f64::MIN;
                for scale in 0..=10 {
                    let wide = half[0] * (0.8 + 0.04 * f64::from(scale));
                    for shift in -8..=8 {
                        let by = 0.05 * f64::from(shift);
                        let mid = [at[0] + by * dir[0], at[1] + by * dir[1]];
                        let rr = strokes::raster(&r, mid, deg, [wide, half[1]], cols, rows);
                        let rr = strokes::flipped(&rr, cols, rows, mirrored, false);
                        best = best.max(strokes::correlation(&ra, &rr));
                    }
                }
                best
            };
            let (as_drawn, turned) = (fitted(false), fitted(true));
            println!("  fitted: as drawn {as_drawn:.2}, mirrored along {turned:.2}");
            assert!(
                across < 0.1,
                "{layer} {text}: {across:.3} mm across from Altium's"
            );
            assert!(
                along < 0.35,
                "{layer} {text}: {along:.3} mm along from Altium's"
            );
            // #1814: the glyphs run Altium's way. Every string fits as drawn
            // better than turned (0.09 to 0.33 at ryueda 27.C), the top two
            // included, whose profiles couldn't tell. The bottom four also
            // clear 0.1 by the fit or by the profile: narrower text (27.C)
            // took VBAT+'s profile to 0.05, where its fit has 0.33.
            assert!(
                as_drawn - turned >= 0.05,
                "{layer} {text}: fitted as drawn {as_drawn:.2}, turned {turned:.2}"
            );
            if layer == "silk.bottom" && ORDERED.contains(&text) {
                assert!(
                    (same - other).max(as_drawn - turned) >= 0.1,
                    "{layer} {text}: glyphs same way {same:.2}, reversed {other:.2}; \
                     fitted as drawn {as_drawn:.2}, turned {turned:.2}"
                );
                ordered += 1;
            }
            seen += 1;
        }
        // #1815: every placed designator's box comes back where Altium
        // drew it, measured on its own string: one end within 0.35 mm
        // along and every edge within 0.1 mm across, as the texts above.
        for d in designators.iter().filter(|d| d.layer == layer) {
            let Some(bx) = d.shape.bounds() else { continue };
            let mm = |v: i64| v as f64 / 1e6;
            let at = [mm(bx.min.x + bx.max.x) / 2.0, mm(bx.min.y + bx.max.y) / 2.0];
            let size = [mm(bx.max.x - bx.min.x) / 2.0, mm(bx.max.y - bx.min.y) / 2.0];
            let along_x = match d.reading_mdeg.rem_euclid(180_000) {
                0 => true,
                90_000 => false,
                other => {
                    println!("{layer} {}: reads at {other} mdeg, not checked", d.refdes);
                    unturned += 1;
                    continue;
                }
            };
            let (u, v) = if along_x { (0, 1) } else { (1, 0) };
            let mut half = [0.0; 2];
            half[u] = size[u] + 0.5;
            half[v] = size[v] + 0.15;
            let (Some(ab), Some(rb)) = (
                strokes::within(&a, at, 0.0, half),
                strokes::within(&r, at, 0.0, half),
            ) else {
                panic!(
                    "{layer} {}: no strokes about {at:?} in one of the Gerbers",
                    d.refdes
                );
            };
            let along = (ab[u] - rb[u]).abs().min((ab[u + 2] - rb[u + 2]).abs());
            let across = (ab[v] - rb[v]).abs().max((ab[v + 2] - rb[v + 2]).abs());
            println!(
                "{layer} {:>8} designator ryueda {rb:.2?} Altium {ab:.2?} along {along:.3} across {across:.3} mm",
                d.refdes
            );
            assert!(
                across < 0.1 && along < 0.35,
                "{layer} {}: {along:.3} mm along, {across:.3} mm across from Altium's",
                d.refdes
            );
            placed += 1;
        }
    }
    assert_eq!(seen, 6, "gbpp's six board texts");
    println!("{placed} placed designators checked, {unturned} at other angles");
    assert!(placed > 0, "gbpp's placed designators");
    assert_eq!(ordered, ORDERED.len(), "gbpp's bottom strings");
}

/// LimeSDR-USB's vias as its PcbDoc stores them (ryueda 22.B, #1402's
/// oracle): how many say each stack mode, and how many left some of
/// their pads out as unused. Its inner Gerbers flash far fewer pads than
/// its vias span; the flags say which.
#[test]
#[ignore]
fn pinned_limesdr_vias_say_their_stacks() {
    let pcb =
        corpus().join("altium-projects/limesdr-usb/hardware/plug/1v4/PCB/LimeSDR-USB_1v4.PcbDoc");
    if !pcb.exists() {
        assert!(
            std::env::var_os("RYUEDA_REQUIRE_ALTIUM").is_none(),
            "{} isn't fetched: sh scripts/fetch-import-corpus.sh",
            pcb.display()
        );
        return;
    }
    let d = ryueda::altium::pcb::read(&std::fs::read(&pcb).unwrap()).unwrap();
    let mut modes: BTreeMap<u8, usize> = BTreeMap::new();
    let (mut removed, mut ends) = (0, 0);
    for (_, _, _, p) in &d.prims {
        if let ryueda::altium::pcblib::Prim::Via {
            stack, diameter, ..
        } = p
        {
            *modes.entry(stack.mode).or_default() += 1;
            removed += usize::from(stack.removed.iter().any(|r| *r));
            ends += usize::from(stack.removed[0] || stack.removed[31]);
            if stack.mode == 0 {
                assert!(stack.diameters[..11].iter().all(|x| x == diameter));
            }
        }
    }
    println!("limesdr vias by stack mode {modes:?}, {removed} with removed pads");
    assert_eq!(modes, BTreeMap::from([(0, 2_099)]));
    assert_eq!((removed, ends), (1_401, 0), "inner pads only");
}

/// The pinned Altium boards' pads by stack mode (ryueda 22.B): mode 1
/// (top-middle-bottom) and mode 2 (a full stack, its mid layers' sizes in
/// the size-and-shape block) become a through pad's stack.
#[test]
#[ignore]
fn pinned_altium_pad_stacks() {
    let dir = corpus().join("altium-projects");
    if !dir.exists() {
        assert!(
            std::env::var_os("RYUEDA_REQUIRE_ALTIUM").is_none(),
            "{} isn't fetched: sh scripts/fetch-import-corpus.sh",
            dir.display()
        );
        return;
    }
    let mut files = Vec::new();
    let mut todo = vec![dir];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                todo.push(p);
            } else if p
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("pcbdoc"))
            {
                files.push(p);
            }
        }
    }
    files.sort();
    let mut modes: BTreeMap<u8, usize> = BTreeMap::new();
    for f in &files {
        let d = ryueda::altium::pcb::read(&std::fs::read(f).unwrap()).unwrap();
        for (_, _, _, p) in &d.prims {
            if let ryueda::altium::pcblib::Prim::Pad(pd) = p {
                *modes.entry(pd.stack).or_default() += 1;
            }
        }
    }
    println!("{} boards' pads by stack mode {modes:?}", files.len());
    // titan's two full stacks and one top-middle-bottom (a square top on
    // a round mid), us-plus-cpm's four top-middle-bottom ones of no mid
    // or bottom size, and cf2loco's one full stack of no size
    // (`pcblib::Pad6::pad` reads them all).
    assert_eq!(modes.get(&1), Some(&5), "{modes:?}");
    assert_eq!(modes.get(&2), Some(&3), "{modes:?}");
}
