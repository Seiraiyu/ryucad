//! Design 734's bars, release only (a step in full.yml): 100,000 items
//! loaded by a cold daemon in 2 s; check over them in 1 s; a 100,000-row
//! first import in 20 s; re-importing it unchanged in 5 s, writing
//! nothing; where-used across 10 checkouts of 10,000 items in 1 s.
//! Design 935's: 100,000 JSON records and 100,000 XML records each read
//! into a table in 2 s, and imported first within the CSV's 20 s; a
//! history of 500,000 rows (100,000 items, five revisions each)
//! imported onto an existing master in 45 s (the master's own import
//! of 100,000 rows in 20 s), and again unchanged in
//! 10 s. Design 936's: a 100,000-row first import on a ledger catalogue,
//! its numbers in one request to the ledger's stand-in, within the same
//! 20 s, and 100,000 numbers asked and read in 2 s. Design 937's: 10,000
//! documents (640 MiB) beside them loaded by a cold daemon in 2.5 s; a
//! cold check hashing them in 3 s and a warm one in 1 s; document
//! where-used across 10 checkouts in 1 s. Design 1027's: 10,000 ECOs
//! beside 100,000 items loaded by a cold daemon in 2.5 s; `eco list` in
//! 100 ms warm; coverage of a change touching 1,000 controlled items in
//! 2 s; `eco impact` of 100 items in 1 s. Design 1063's: a change
//! request's body of 65,536 characters and 1,000 references read and
//! resolved against 100,000 items in 50 ms warm. Design 1567's: a BOM
//! of 200 linked parts followed ten deep within twice one deep (#1656).
//! Every timed section runs under a deadline (#2070): far over its
//! bar, the process ends red, naming it. With
//! `RYUPLM_BARS=1` the bars are asserted as they are, else ten times
//! looser (a shared CI runner is no measuring instrument). Run with
//! `--nocapture` to see the times.

use assert_cmd::Command;
use ryuplm::proto::Request;
use serde_json::{Value, json};
use std::path::Path;
use std::time::{Duration, Instant};

/// Whether the bars are strict (RYUPLM_BARS=1, a quiet machine).
fn strict() -> bool {
    std::env::var("RYUPLM_BARS").is_ok_and(|v| v == "1")
}

fn bar(d: Duration) -> Duration {
    if strict() { d } else { d * 10 }
}

fn within(what: &str, took: Duration, limit: Duration) {
    within_or(what, took, limit, bar(limit));
}

/// [`within`] with a loose limit of its own: `limit` with `RYUPLM_BARS=1`
/// (unchanged), else `loose`, sized from shared runners' recorded times
/// where ten times `limit` isn't enough for their variance.
fn within_or(what: &str, took: Duration, limit: Duration, loose: Duration) {
    let bar = if strict() { limit } else { loose };
    println!("{what}: {took:?} (bar {bar:?})");
    assert!(took <= bar, "{what} took {took:?}, over {bar:?}");
}

/// A timed section's watchdog (#2070). A section that never returns can
/// never be asserted, so a quadratic regression ran the nightly into its
/// 330-minute limit with no test named. Started where the clock starts;
/// if the section is still running at twice its active bar (strict or
/// loose, as [`within_or`] picks) plus a second, it says which bar and
/// ends the process red. A bar narrowly missed still fails as a panic in
/// [`Deadline::check`], beside the other tests.
struct Deadline {
    what: String,
    start: Instant,
    limit: Duration,
    loose: Duration,
    done: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl Deadline {
    /// [`within`]'s bars: `limit`, or ten times it when not strict.
    fn start(what: &str, limit: Duration) -> Deadline {
        Deadline::start_or(what, limit, bar(limit))
    }

    /// [`within_or`]'s bars.
    fn start_or(what: &str, limit: Duration, loose: Duration) -> Deadline {
        use std::sync::atomic::{AtomicBool, Ordering};
        let active = if strict() { limit } else { loose };
        let after = active * 2 + Duration::from_secs(1);
        let done = std::sync::Arc::new(AtomicBool::new(false));
        let (flag, label) = (done.clone(), what.to_owned());
        let start = Instant::now();
        let end = start + after;
        std::thread::spawn(move || {
            while !flag.load(Ordering::Relaxed) {
                let now = Instant::now();
                if now >= end {
                    eprintln!("{label} still running after {after:?}, over its bar {active:?}");
                    std::process::exit(101);
                }
                std::thread::sleep((end - now).min(Duration::from_millis(100)));
            }
        });
        Deadline {
            what: what.to_owned(),
            start,
            limit,
            loose,
            done,
        }
    }

    /// The time since the start, the watchdog stood down, unasserted
    /// (for sections whose bar is a loop's worst, or only said).
    fn took(self) -> Duration {
        self.start.elapsed()
    }

    /// Stands the watchdog down and asserts the bar as [`within_or`] does.
    fn check(self) -> Duration {
        let took = self.start.elapsed();
        within_or(&self.what, took, self.limit, self.loose);
        took
    }
}

impl Drop for Deadline {
    fn drop(&mut self) {
        self.done.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// `n` items written to `root` as a catalogue: `ryuplm init`'s manifest,
/// then each seeded item's file as it is. The seed shares thirteen numbers
/// out among three in seven items, so at 100,000 items about 43,000 of
/// them sit in groups of 3,300: each `part_number_duplicate` names ten of
/// its group and counts the rest (#989), which `check` must judge too.
fn write_catalogue(root: &Path, seed: &str, n: usize) {
    ryuplm::server::init(root, None).unwrap();
    for (p, b) in ryuplm::testing::catalogue(seed, n) {
        if p == ryuplm::catalogue::MANIFEST {
            continue; // keep init's own project ID
        }
        let at = root.join(&p);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, b).unwrap();
    }
}

fn ask(slot: &mut Option<ryuplm::session::Session>, root: &Path, r: Request) -> Value {
    ryuplm::server::handle_safely(slot, None, None, root, r)
        .unwrap()
        .result
}

fn rpc(
    slot: &mut Option<ryuplm::session::Session>,
    root: &Path,
    method: &str,
    params: Value,
) -> Value {
    ask(slot, root, Request::from_rpc(method, Some(params)).unwrap())
}

/// A ryucad project at `dir`: `n` plain parts `p<k>` and the assembly
/// `top` placing each once (#1656's bar).
fn write_cad_project(dir: &Path, n: usize) {
    let put = |rel: &str, v: Value| {
        let p = dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, ryuplm::canonical::to_string(&v)).unwrap();
    };
    put(
        "ryucad.json",
        json!({"default_unit": "mm", "format": 2, "kind": "ryucad.project",
            "project": "33333333333333333333333333333333"}),
    );
    let mut features = Vec::new();
    for k in 0..n {
        put(
            &format!("parts/p{k}/part.json"),
            json!({"features": ["b"], "format": 1, "kind": "ryucad.part"}),
        );
        put(
            &format!("parts/p{k}/features/b.json"),
            json!({"format": 1, "kind": "ryucad.feature", "type": "box", "x": "1", "y": "1", "z": "1"}),
        );
        put(
            &format!("parts/top/features/i{k}.json"),
            json!({"format": 4, "kind": "ryucad.feature", "type": "instance",
                "part": format!("p{k}"), "rev": "working",
                "pose": {"origin_m": [0, 0, 0], "z": [0, 0, 1], "x": [1, 0, 0]}}),
        );
        features.push(format!("i{k}"));
    }
    put(
        "parts/top/part.json",
        json!({"features": features, "format": 2, "kind": "ryucad.part", "part_kind": "assembly"}),
    );
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: the bars time a release build"
)]
fn a_hundred_thousand_items() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("big");
    std::fs::create_dir_all(&root).unwrap();
    let root = root.canonicalize().unwrap();
    write_catalogue(&root, "bar", 100_000);
    let run = d.path().join("run");
    // A cold daemon: started, the catalogue read, the answer printed.
    let t = Deadline::start("cold daemon load of 100,000 items", Duration::from_secs(2));
    let out = Command::cargo_bin("ryuplm")
        .unwrap()
        .current_dir(&root)
        .env("RYUPLM_RUNTIME_DIR", &run)
        .env("RYUPLM_CONFIG_DIR", d.path().join("config"))
        .env_remove("RYUPLM_NO_DAEMON")
        .arg("info")
        .output()
        .unwrap();
    t.check();
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["result"]["items"], 100_000, "{v}");
    let _ = Command::cargo_bin("ryuplm")
        .unwrap()
        .current_dir(&root)
        .env("RYUPLM_RUNTIME_DIR", &run)
        .args(["daemon", "stop"])
        .output();
    // check, warm.
    let mut slot = None;
    ask(&mut slot, &root, Request::ProjectInfo {});
    let t = Deadline::start("check of 100,000 items", Duration::from_secs(1));
    let _ = ryuplm::server::handle_safely(
        &mut slot,
        None,
        None,
        &root,
        Request::Check {
            within: vec![],
            against: None,
            as_of: None,
        },
    );
    t.check();
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: the bars time a release build"
)]
fn a_hundred_thousand_row_import() {
    // Unseeded: a seeded ID retries every earlier draw first, so seeding
    // 100,000 new items is quadratic in hashes; the bar times the import,
    // not the test's seed.
    // SAFETY: no test in this file sets the seed.
    unsafe { std::env::remove_var("RYUPLM_ID_SEED") };
    let d = tempfile::tempdir().unwrap();
    let root = d.path().canonicalize().unwrap();
    ryuplm::server::init(&root, None).unwrap();
    let mut slot = None;
    ask(
        &mut slot,
        &root,
        Request::SettingsEdit {
            change: serde_json::from_value(json!({"class": "part"})).unwrap(),
            expected_revision: None,
        },
    );
    let mut csv = String::from("ID,Number,Name,Description,Maker,MPN,Note\n");
    for k in 0..100_000 {
        csv += &format!(
            "{k},P-{k:06},Part {k},\"Part number {k}, made up\",Maker {},M{k},n{}\n",
            k % 50,
            k % 7
        );
    }
    let src = root.join("master.csv");
    std::fs::write(&src, &csv).unwrap();
    std::fs::create_dir_all(root.join("imports")).unwrap();
    std::fs::write(
        root.join("imports/erp.json"),
        ryuplm::canonical::to_string(&json!({"format": 1, "kind": "ryuplm.import", "reader": {"type": "csv"}, "key": "ID",
            "fields": {"number": {"from": "Number"}, "name": {"from": "Name"}, "description": {"from": "Description"},
                "aml.0.manufacturer": {"from": "Maker"}, "aml.0.mpn": {"from": "MPN"}}, "class": "part"})),
    )
    .unwrap();
    let file = src.display().to_string();
    let req = || Request::ImportRun {
        name: "erp".into(),
        file: file.clone(),
        dry_run: false,
        prefer: None,
        limit: Some(10),
        numbers: Default::default(),
        expected_revision: None,
    };
    let t = Deadline::start("first import of 100,000 rows", Duration::from_secs(20));
    let first = ask(&mut slot, &root, req());
    t.check();
    assert_eq!(first["created"]["count"], 100_000);
    // Re-import, cold: a fresh session, as a new process would have.
    let mut cold = None;
    let t = Deadline::start(
        "unchanged re-import of 100,000 rows",
        Duration::from_secs(5),
    );
    let again = ask(&mut cold, &root, req());
    t.check();
    assert_eq!(
        (again["unchanged"].clone(), again["written"].clone()),
        (json!(100_000), json!(0))
    );
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: the bars time a release build"
)]
fn a_bom_of_two_hundred_thousand_children() {
    // One top record holding every line, as a nested BOM exported from one
    // assembly is (design 935): twice the flat records, read within their
    // 2 s. A reader that is quadratic in a parent's children takes about
    // 7 s here.
    use ryuplm::import::mapping::Mapping;
    let mut xml = String::from("<Bom><Item pn=\"TOP\"><Uses>");
    for k in 0..200_000 {
        xml += &format!(
            "<Item pn=\"P-{k:06}\" qty=\"{}\"><Name>Part {k}</Name></Item>",
            1 + k % 3
        );
    }
    xml += "</Uses></Item></Bom>";
    let m = Mapping::from_json(
        "bom",
        &json!({"format": 2, "kind": "ryuplm.import",
            "reader": {"type": "xml", "records": "/Bom/Item", "children": "Uses/Item"},
            "key": "@pn", "fields": {"number": {"from": "@pn"}, "name": {"from": "Name"}},
            "bom": {"level": "#level", "quantity": "@qty"}}),
    )
    .unwrap();
    let t = Deadline::start("a BOM of 200,000 xml children read", Duration::from_secs(2));
    let table = ryuplm::import::read_table(xml.as_bytes(), &m.reader).unwrap();
    t.check();
    assert_eq!(table.rows.len(), 200_001);
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: the bars time a release build"
)]
fn a_deep_bom_of_two_hundred_linked_parts() {
    // #1656: an item linking a ryucad assembly of 200 parts, each part
    // linked by an item of its own. Ten deep, every child's link reads the
    // same project: loaded once a run, the deep BOM costs about what the
    // shallow one does (before, one load per link: 200 of them).
    let d = tempfile::tempdir().unwrap();
    let top = d.path().canonicalize().unwrap();
    let (plm, mech) = (top.join("plm"), top.join("mech"));
    write_cad_project(&mech, 200);
    std::fs::create_dir_all(&plm).unwrap();
    ryuplm::server::init(&plm, None).unwrap();
    let folder = mech.display().to_string();
    let mut slot = None;
    rpc(&mut slot, &plm, "item.create", json!({"number": "ASM-1"}));
    rpc(
        &mut slot,
        &plm,
        "item.link",
        json!({"item": "ASM-1", "product": "ryucad", "project": folder, "part": "top"}),
    );
    for k in 0..200 {
        let number = format!("P-{k:03}");
        rpc(&mut slot, &plm, "item.create", json!({"number": number}));
        rpc(
            &mut slot,
            &plm,
            "item.link",
            json!({"item": number, "product": "ryucad", "project": folder, "part": format!("p{k}")}),
        );
    }
    let show = |slot: &mut Option<ryuplm::session::Session>, depth: usize| {
        let t = Deadline::start("a bom.get of 200 linked parts", Duration::from_secs(1));
        let v = rpc(
            slot,
            &plm,
            "bom.get",
            json!({"item": "ASM-1", "depth": depth, "within": [folder]}),
        );
        (t.took(), v)
    };
    show(&mut slot, 1); // the session open and warm
    let (one, v) = show(&mut slot, 1);
    assert_eq!(v["lines"].as_array().unwrap().len(), 200, "{v}");
    let (ten, v) = show(&mut slot, 10);
    assert_eq!(v["lines"].as_array().unwrap().len(), 200, "{v}");
    println!("one deep: {one:?}");
    let limit = (one * 2).max(Duration::from_millis(50));
    within_or(
        "a BOM of 200 linked parts ten deep (twice one deep)",
        ten,
        limit,
        limit * 10,
    );
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: the bars time a release build"
)]
fn a_history_of_half_a_million_rows() {
    // Unseeded, as the CSV import's bar is.
    // SAFETY: no test in this file sets the seed.
    unsafe { std::env::remove_var("RYUPLM_ID_SEED") };
    let d = tempfile::tempdir().unwrap();
    let root = d.path().canonicalize().unwrap();
    ryuplm::server::init(&root, None).unwrap();
    let mut slot = None;
    ask(
        &mut slot,
        &root,
        Request::SettingsEdit {
            change: serde_json::from_value(json!({"class": "part"})).unwrap(),
            expected_revision: None,
        },
    );
    let mut master = String::from("ID,Number,Name\n");
    let mut history = String::from("Number,Rev,Released,Lifecycle,ECO,By\n");
    for k in 0..100_000 {
        master += &format!("{k},P-{k:06},Part {k}\n");
        for (r, label) in ["A", "B", "C", "D", "E"].into_iter().enumerate() {
            history += &format!(
                "P-{k:06},{label},{:02}/{:02}/{},{},ECO-{k}-{r},Author {}\n",
                1 + (k + r) % 28,
                1 + r,
                2015 + r,
                if r == 4 && k % 3 == 0 {
                    "In Work"
                } else {
                    "Released"
                },
                k % 9
            );
        }
    }
    std::fs::create_dir_all(root.join("imports")).unwrap();
    std::fs::write(
        root.join("imports/erp.json"),
        ryuplm::canonical::to_string(&json!({"format": 1, "kind": "ryuplm.import",
            "reader": {"type": "csv"}, "key": "ID",
            "fields": {"number": {"from": "Number"}, "name": {"from": "Name"}}, "class": "part"})),
    )
    .unwrap();
    std::fs::write(
        root.join("imports/history.json"),
        ryuplm::canonical::to_string(&json!({"format": 2, "kind": "ryuplm.import",
            "reader": {"type": "csv"}, "key": "Number", "fields": {"number": {"from": "Number"}},
            "numbers": "keep",
            "history": {"revision": "Rev", "date": {"from": "Released", "date": ["DD/MM/YYYY"]},
                "state": "Lifecycle", "change": "ECO", "author": "By",
                "released": {"Lifecycle": "Released"}}})),
    )
    .unwrap();
    std::fs::write(root.join("master.csv"), &master).unwrap();
    std::fs::write(root.join("history.csv"), &history).unwrap();
    let run = |slot: &mut Option<ryuplm::session::Session>, name: &str, file: &str| {
        ask(
            slot,
            &root,
            Request::ImportRun {
                name: name.into(),
                file: root.join(file).display().to_string(),
                dry_run: false,
                prefer: None,
                limit: Some(10),
                numbers: Default::default(),
                expected_revision: None,
            },
        )
    };
    // The master the history lands on, timed too (#2070): 10.D's
    // quadratic write made this untimed setup take most of an hour.
    // Bars as the tree records' first import: 20 s, loose 400 s.
    let t = Deadline::start_or(
        "the history's master of 100,000 rows imported",
        Duration::from_secs(20),
        Duration::from_secs(400),
    );
    let master = run(&mut slot, "erp", "master.csv");
    t.check();
    assert_eq!(master["created"]["count"], 100_000);
    let t = Deadline::start(
        "a history of 500,000 rows imported onto 100,000 items",
        Duration::from_secs(45),
    );
    let first = run(&mut slot, "history", "history.csv");
    t.check();
    assert_eq!(first["adopted"]["count"], 100_000);
    // Again, cold: a fresh session, as a new process would have.
    let mut cold = None;
    let t = Deadline::start("the same history imported again", Duration::from_secs(10));
    let again = run(&mut cold, "history", "history.csv");
    t.check();
    assert_eq!(
        (again["unchanged"].clone(), again["written"].clone()),
        (json!(100_000), json!(0))
    );
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: the bars time a release build"
)]
fn a_hundred_thousand_tree_records() {
    use ryuplm::import::mapping::{Mapping, ReaderKind};
    // Unseeded, as the CSV import's bar is.
    // SAFETY: no test in this file sets the seed.
    unsafe { std::env::remove_var("RYUPLM_ID_SEED") };
    let mut csv = String::from("ID,Number,Name,Description,Maker,MPN,Note\n");
    for k in 0..100_000 {
        csv += &format!(
            "{k},P-{k:06},Part {k},\"Part number {k}, made up\",Maker {},M{k},n{}\n",
            k % 50,
            k % 7
        );
    }
    let erp = Mapping::from_json(
        "erp",
        &json!({"format": 1, "kind": "ryuplm.import", "reader": {"type": "csv"}, "key": "ID",
            "fields": {"number": {"from": "Number"}, "name": {"from": "Name"}, "description": {"from": "Description"},
                "aml.0.manufacturer": {"from": "Maker"}, "aml.0.mpn": {"from": "MPN"}}, "class": "part"}),
    )
    .unwrap();
    let (json_text, xml_text) = ryuplm::testing::csv_as_trees(&csv);
    for (kind, ext, bytes) in [
        (ReaderKind::Json, "json", json_text.into_bytes()),
        (ReaderKind::Xml, "xml", xml_text.into_bytes()),
    ] {
        let m = ryuplm::testing::tree_mapping(&erp, kind);
        let t = Deadline::start(
            &format!("100,000 {ext} records read"),
            Duration::from_secs(2),
        );
        let table = ryuplm::import::read_table(&bytes, &m.reader).unwrap();
        t.check();
        assert_eq!(table.rows.len(), 100_000);
        #[cfg(target_os = "linux")]
        if let Ok(s) = std::fs::read_to_string("/proc/self/status")
            && let Some(l) = s.lines().find(|l| l.starts_with("VmHWM"))
        {
            println!(
                "after the {ext} read, the process's peak memory: {}",
                l.trim_start_matches("VmHWM:").trim()
            );
        }
        drop(table);
        let d = tempfile::tempdir().unwrap();
        let root = d.path().canonicalize().unwrap();
        ryuplm::server::init(&root, None).unwrap();
        let mut slot = None;
        ask(
            &mut slot,
            &root,
            Request::SettingsEdit {
                change: serde_json::from_value(json!({"class": "part"})).unwrap(),
                expected_revision: None,
            },
        );
        let src = root.join(format!("master.{ext}"));
        std::fs::write(&src, &bytes).unwrap();
        std::fs::create_dir_all(root.join("imports")).unwrap();
        std::fs::write(root.join("imports/erp.json"), m.to_text()).unwrap();
        // Strict: 20 s. Loose (#1528): windows-latest took 217 s against
        // ten times that (release 12.B's dry run 48746208082), so 400 s.
        let t = Deadline::start_or(
            &format!("first import of 100,000 {ext} records"),
            Duration::from_secs(20),
            Duration::from_secs(400),
        );
        let first = ask(
            &mut slot,
            &root,
            Request::ImportRun {
                name: "erp".into(),
                file: src.display().to_string(),
                dry_run: false,
                prefer: None,
                limit: Some(10),
                numbers: Default::default(),
                expected_revision: None,
            },
        );
        t.check();
        assert_eq!(first["created"]["count"], 100_000);
    }
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: the bars time a release build"
)]
fn where_used_across_ten_checkouts() {
    let d = tempfile::tempdir().unwrap();
    let top = d.path().canonicalize().unwrap();
    let here = top.join("c0");
    for k in 0..10 {
        let c = top.join(format!("c{k}"));
        std::fs::create_dir_all(&c).unwrap();
        write_catalogue(&c, &format!("bar{k}"), 10_000);
    }
    let mut slot = None;
    let item = ask(
        &mut slot,
        &here,
        Request::ItemList {
            number: None,
            class: None,
            text: None,
            state: None,
            make_buy: None,
            faults: None,
            source: None,
            compliance: None,
            counts: false,
            sort: None,
            offset: None,
            limit: Some(1),
        },
    )["items"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    // Strict: 1 s. Loose (#1528): windows-latest took 13.07 s (release
    // 12.B's dry run 48746208082) and macos-latest 12.57 s (#1148)
    // against ten times that, so 25 s.
    let t = Deadline::start_or(
        "where-used across 10 checkouts of 10,000 items",
        Duration::from_secs(1),
        Duration::from_secs(25),
    );
    let v = ask(
        &mut slot,
        &here,
        Request::BomWhereUsed {
            item,
            within: vec![top.display().to_string()],
            no_dependents: true,
            working: false,
        },
    );
    t.check();
    assert_eq!(
        v["searched"].as_array().unwrap().len(),
        9,
        "{}",
        v["problems"]
    );
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: the bars time a release build"
)]
fn the_index_and_list_windows_of_a_hundred_thousand_items() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("big");
    std::fs::create_dir_all(&root).unwrap();
    let root = root.canonicalize().unwrap();
    write_catalogue(&root, "bar", 100_000);
    // A daemon's session: watched, as the daemon's are (ryucad 34.A).
    let marks = tempfile::tempdir().unwrap();
    let mut slot = Some(
        ryuplm::session::Session::open(&root)
            .unwrap()
            .with_watch(&marks.path().join("m")),
    );
    ask(&mut slot, &root, Request::ProjectInfo {});
    // The index, warm: judged, joined and written.
    let out = d.path().join("index.jsonl");
    let t = Deadline::start("index of 100,000 items", Duration::from_secs(10));
    let v = ask(
        &mut slot,
        &root,
        Request::Index {
            out: out.display().to_string(),
            rev: None,
            within: vec![],
        },
    );
    t.check();
    assert_eq!(v["items"], 100_000, "{v}");
    assert_eq!(
        std::fs::read_to_string(&out).unwrap().lines().count(),
        100_002
    );
    // The first list builds the listing (states, faults counted): not
    // the bar, but said.
    let list = |slot: &mut Option<ryuplm::session::Session>, ask_: Value| {
        ask(
            slot,
            &root,
            Request::from_rpc("item.list", Some(ask_)).unwrap(),
        )
    };
    let t = Deadline::start(
        "the listing built and its first window",
        Duration::from_secs(10),
    );
    let first = list(&mut slot, json!({"limit": 200}));
    println!("the listing built and its first window: {:?}", t.took());
    assert_eq!(
        (first["total"].clone(), first["count"].clone()),
        (json!(100_000), json!(200))
    );
    // Each sort's first window sorts once; said, not barred.
    for sort in ["number", "name", "class"] {
        let t = Deadline::start(&format!("first window by {sort}"), Duration::from_secs(10));
        list(&mut slot, json!({"sort": sort, "limit": 200}));
        println!("first window by {sort}: {:?}", t.took());
    }
    // The bar: any window of 200, any sort and filter, from a warm daemon.
    let windows = [
        json!({"limit": 200, "offset": 50_000}),
        json!({"sort": "number", "limit": 200, "offset": 99_800}),
        json!({"sort": "name", "limit": 200, "offset": 10_000, "state": "in_work"}),
        json!({"sort": "class", "limit": 200, "text": "bracket"}),
        json!({"sort": "number", "limit": 200, "faults": "warnings"}),
        json!({"limit": 200, "make_buy": "buy", "text": "m3"}),
    ];
    let full = |slot: &Option<ryuplm::session::Session>| {
        slot.as_ref().unwrap().watch_status().unwrap()["full_checks"]
            .as_u64()
            .unwrap()
    };
    let full_before = full(&slot);
    let mut worst = Duration::ZERO;
    for w in &windows {
        let t = Deadline::start(
            "a 200-row window of 100,000 items, warm",
            Duration::from_millis(20),
        );
        let v = list(&mut slot, w.clone());
        let took = t.took();
        println!("window {w}: {took:?}, {} of {}", v["count"], v["total"]);
        worst = worst.max(took);
    }
    // The freshness check alone, warm (#1018): what every request pays
    // before its own work.
    let t = Deadline::start("a warm freshness check alone", Duration::from_millis(20));
    slot.as_mut().unwrap().refresh_changes().unwrap();
    println!("a warm freshness check alone: {:?}", t.took());
    // The guard (as ryucad's scale_bar): measure a watched session, not
    // a fallback. At most one full check over the windows (the 60 s net).
    let w = slot.as_ref().unwrap().watch_status().unwrap();
    println!("watch: {w}");
    assert_eq!(
        w["watching"], true,
        "the bar measures a watched session: {w}"
    );
    assert!(
        full(&slot) - full_before <= 1,
        "more than one full check over the windows: {w}"
    );
    within(
        "a 200-row window of 100,000 items, warm",
        worst,
        Duration::from_millis(20),
    );
    // #1178: the text filter, one scan of the listing's text, warm.
    let text = json!({"sort": "class", "limit": 200, "text": "bracket"});
    list(&mut slot, text.clone());
    let mut fastest = Duration::MAX;
    for _ in 0..5 {
        let t = Deadline::start(
            "a text-filtered window of 100,000 items, warm",
            Duration::from_millis(5),
        );
        list(&mut slot, text.clone());
        fastest = fastest.min(t.took());
    }
    within(
        "a text-filtered window of 100,000 items, warm",
        fastest,
        Duration::from_millis(5),
    );
}

/// Design 1567's write bars (#1310): one `item edit` among 100,000 items
/// through a warm daemon's session, logged and published as the daemon
/// does, in 50 ms; the first text-filtered window after it within the
/// warm window's 20 ms.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: the bars time a release build"
)]
fn a_write_among_a_hundred_thousand_items() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("big");
    std::fs::create_dir_all(&root).unwrap();
    let root = root.canonicalize().unwrap();
    write_catalogue(&root, "bar", 100_000);
    let marks = tempfile::tempdir().unwrap();
    let mut slot = Some(
        ryuplm::session::Session::open(&root)
            .unwrap()
            .with_watch(&marks.path().join("m")),
    );
    // Through the daemon's own path: the activity log kept, revisions
    // published.
    let mut live = ryu_session::live::Live::<ryuplm::Plm>::new();
    let mut ask = |slot: &mut Option<ryuplm::session::Session>, method: &str, params: Value| {
        ryuplm::server::handle_safely(
            slot,
            Some(&mut live),
            None,
            &root,
            Request::from_rpc(method, Some(params)).unwrap(),
        )
        .unwrap()
        .result
    };
    ask(&mut slot, "project.info", json!({}));
    let text = json!({"sort": "class", "limit": 200, "text": "bracket"});
    let first = ask(&mut slot, "item.list", json!({"limit": 5}));
    ask(&mut slot, "item.list", text.clone());
    let full = |slot: &Option<ryuplm::session::Session>| {
        slot.as_ref().unwrap().watch_status().unwrap()["full_checks"]
            .as_u64()
            .unwrap()
    };
    let full_before = full(&slot);
    let (mut edit, mut read) = (Duration::ZERO, Duration::ZERO);
    for (k, row) in first["items"].as_array().unwrap().iter().enumerate() {
        let id = row["id"].as_str().unwrap();
        // Off macOS the edit's own bars; on macOS the watchdog alone, at
        // ten seconds, since the edit there is recorded, not judged (#2104).
        let t = if cfg!(target_os = "macos") {
            Deadline::start_or(
                "one item edit among 100,000 items, warm",
                EDIT_BAR,
                Duration::from_secs(10),
            )
        } else {
            Deadline::start("one item edit among 100,000 items, warm", EDIT_BAR)
        };
        let v = ask(
            &mut slot,
            "item.edit",
            json!({"item": id, "name": format!("Bracket {k}")}),
        );
        let took = t.took();
        let s = slot.as_ref().unwrap();
        println!("edit {k}: {took:?}");
        edit = edit.max(took);
        assert_eq!(v["item"]["name"], format!("Bracket {k}"), "{v}");
        assert!(
            s.last_write().is_some(),
            "the edit was taken in, not read again"
        );
        let t = Deadline::start(
            "the first text-filtered window after an edit",
            Duration::from_millis(20),
        );
        let v = ask(&mut slot, "item.list", text.clone());
        let took = t.took();
        println!(
            "the window after edit {k}: {took:?}, {} of {}",
            v["count"], v["total"]
        );
        read = read.max(took);
    }
    let w = slot.as_ref().unwrap().watch_status().unwrap();
    println!("watch: {w}");
    assert_eq!(
        w["watching"], true,
        "the bar measures a watched session: {w}"
    );
    assert!(
        full(&slot) - full_before <= 1,
        "more than one full check over the edits: {w}"
    );
    if let Some(line) = edit_judged(edit, strict(), cfg!(target_os = "macos")) {
        println!("{line}");
    }
    within(
        "the first text-filtered window after an edit",
        read,
        Duration::from_millis(20),
    );
}

/// One item edit among 100,000 items, warm (design 1567, #1310).
const EDIT_BAR: Duration = Duration::from_millis(50);

/// The edit bar: asserted off macOS (strict with `RYUPLM_BARS=1`, else
/// ten times over), printed on macOS as indicative, as ryueda's per-write
/// session bars are (#2088). Hosted macOS took 605 to 945 ms an edit on
/// its first run (nightly 51767167622) where Linux takes about 1 ms and
/// Windows 2.3 ms; the cost is open on #2104. Returns the line to print.
fn edit_judged(got: Duration, strict: bool, macos: bool) -> Option<String> {
    let limit = if strict { EDIT_BAR } else { EDIT_BAR * 10 };
    if macos {
        Some(format!(
            "one item edit among 100,000 items, warm: {got:?} \
             (indicative, not asserted on macOS, bar {limit:?} elsewhere; #2104)"
        ))
    } else {
        within_or("one item edit among 100,000 items, warm", got, limit, limit);
        None
    }
}

#[test]
fn the_edit_bar_is_asserted_off_macos_and_printed_there() {
    let slow = Duration::from_millis(945);
    assert!(
        edit_judged(slow, true, true)
            .unwrap()
            .contains("indicative")
    );
    assert_eq!(edit_judged(Duration::from_millis(1), true, false), None);
    assert!(std::panic::catch_unwind(|| edit_judged(slow, false, false)).is_err());
}

/// Design 936's client bar: a 100,000-row first import on a ledger
/// catalogue takes its numbers in one `next` request (to the stand-in),
/// within the first import's 20 s; the request alone, 100,000 numbers
/// asked and read, in 2 s.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: the bars time a release build"
)]
fn a_hundred_thousand_numbers_from_the_ledger() {
    // SAFETY: no test in this file sets the seed.
    unsafe { std::env::remove_var("RYUPLM_ID_SEED") };
    let d = tempfile::tempdir().unwrap();
    let root = d.path().canonicalize().unwrap();
    ryuplm::server::init(&root, None).unwrap();
    let mut slot = None;
    for change in [
        json!({"scheme": "mech", "pattern": "MECH-\\d{6}", "next_template": "MECH-{seq:6}"}),
        json!({"ledger": true}),
    ] {
        ask(
            &mut slot,
            &root,
            Request::SettingsEdit {
                change: serde_json::from_value(change).unwrap(),
                expected_revision: None,
            },
        );
    }
    let mut csv = String::from("ID,Name\n");
    for k in 0..100_000 {
        csv += &format!("{k},Part {k}\n");
    }
    let src = root.join("master.csv");
    std::fs::write(&src, &csv).unwrap();
    std::fs::create_dir_all(root.join("imports")).unwrap();
    std::fs::write(
        root.join("imports/erp.json"),
        ryuplm::canonical::to_string(&json!({"format": 1, "kind": "ryuplm.import",
            "reader": {"type": "csv"}, "key": "ID", "fields": {"name": {"from": "Name"}},
            "numbers": "assign", "scheme": "mech"})),
    )
    .unwrap();
    let (fake, state) = ryu_review::testing::Ledger::start("acme/widgets");
    let url = fake.url.clone();
    let open = move || -> ryuplm::error::Result<ryuplm::ledger::Ledger> {
        Ok(ryuplm::ledger::Ledger::at(&url, "t", "acme/widgets"))
    };
    let mut send = |r: Request| {
        ryuplm::server::handle_safely(&mut slot, None, None, &root, r).map(|a| a.result)
    };
    let req = Request::ImportRun {
        name: "erp".into(),
        file: src.display().to_string(),
        dry_run: false,
        prefer: None,
        limit: Some(10),
        expected_revision: None,
        numbers: Default::default(),
    };
    let t = Deadline::start(
        "first import of 100,000 rows, numbers from the ledger",
        Duration::from_secs(20),
    );
    let v = ryuplm::ledger::import_run(&mut send, &open, req, &mut Vec::new()).unwrap();
    t.check();
    assert_eq!(
        (&v["created"]["count"], &v["ledger"]["requests"]),
        (&json!(100_000), &json!(1))
    );
    assert_eq!(state.lock().unwrap().next_calls, 1);
    // The request alone: 100,000 more numbers asked and read.
    let l = ryuplm::ledger::Ledger::at(&fake.url, "t", "acme/widgets");
    let t = Deadline::start(
        "100,000 numbers asked of the ledger",
        Duration::from_secs(2),
    );
    let more = l
        .next(
            "0123456789abcdef0123456789abcdef",
            "MECH-{seq:6}",
            100_000,
            100_000,
            None,
        )
        .unwrap();
    t.check();
    assert_eq!(more["numbers"][0], "MECH-100001");
}

/// `m` documents of `size` bytes written into the catalogue at `root`,
/// numbered `DOC-<k>`; the first `named` items each naming the first
/// document.
fn write_documents(root: &Path, m: usize, size: usize, named: usize) -> Vec<String> {
    let mut ids = Vec::with_capacity(m);
    let mut seeded = ryuplm::ids::Seeded::new("bar.documents");
    for k in 0..m {
        let id = seeded.next().unwrap();
        let mut bytes = vec![0u8; size];
        let mut h = blake3::Hasher::new();
        h.update(&(k as u64).to_le_bytes());
        h.finalize_xof().fill(&mut bytes);
        let d = ryuplm::document::Document::new(
            &format!("DOC-{k:05}"),
            "Spec",
            ryuplm::document::File::of("spec.pdf", &bytes, None).unwrap(),
        );
        for (p, b) in [
            (ryuplm::ids::document_path(&id), d.to_text().into_bytes()),
            (ryuplm::ids::bytes_path(&id, "spec.pdf"), bytes),
        ] {
            let at = root.join(p);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, b).unwrap();
        }
        ids.push(id.to_string());
    }
    let items: Vec<std::path::PathBuf> = walk_items(root).into_iter().take(named).collect();
    for p in items {
        let id = ryuplm::ids::item_of(&rel(root, &p)).unwrap();
        let mut item = ryuplm::item::Item::read(&id, &std::fs::read(&p).unwrap()).unwrap();
        item.documents
            .push(ryuplm::document::DocRef::parse(&ids[0]).unwrap());
        std::fs::write(&p, item.to_text()).unwrap();
    }
    ids
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: the bars time a release build"
)]
fn ten_thousand_documents() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("big");
    std::fs::create_dir_all(&root).unwrap();
    let root = root.canonicalize().unwrap();
    write_catalogue(&root, "bar", 100_000);
    write_documents(&root, 10_000, 64 << 10, 0);
    let run = d.path().join("run");
    let t = Deadline::start(
        "cold daemon load of 100,000 items and 10,000 documents (640 MiB)",
        Duration::from_millis(2500),
    );
    let out = Command::cargo_bin("ryuplm")
        .unwrap()
        .current_dir(&root)
        .env("RYUPLM_RUNTIME_DIR", &run)
        .env("RYUPLM_CONFIG_DIR", d.path().join("config"))
        .env_remove("RYUPLM_NO_DAEMON")
        .arg("info")
        .output()
        .unwrap();
    t.check();
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["result"]["documents"], 10_000, "{v}");
    let _ = Command::cargo_bin("ryuplm")
        .unwrap()
        .current_dir(&root)
        .env("RYUPLM_RUNTIME_DIR", &run)
        .args(["daemon", "stop"])
        .output();
    // A cold check: a fresh process's session, every file hashed.
    let mut slot = None;
    let t = Deadline::start(
        "cold check hashing 10,000 documents",
        Duration::from_secs(3),
    );
    ask(&mut slot, &root, Request::ProjectInfo {});
    let _ = ryuplm::server::handle_safely(
        &mut slot,
        None,
        None,
        &root,
        Request::Check {
            within: vec![],
            against: None,
            as_of: None,
        },
    );
    t.check();
    // Warm: nothing hashed again.
    let t = Deadline::start(
        "warm check of 100,000 items and 10,000 documents",
        Duration::from_secs(1),
    );
    let _ = ryuplm::server::handle_safely(
        &mut slot,
        None,
        None,
        &root,
        Request::Check {
            within: vec![],
            against: None,
            as_of: None,
        },
    );
    t.check();
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: the bars time a release build"
)]
fn document_where_used_across_ten_checkouts() {
    let d = tempfile::tempdir().unwrap();
    let top = d.path().canonicalize().unwrap();
    let here = top.join("c0");
    std::fs::create_dir_all(&here).unwrap();
    write_catalogue(&here, "bar0", 10_000);
    let doc = write_documents(&here, 1, 1024, 100).remove(0);
    let project =
        ryuplm::catalogue::Manifest::read(&std::fs::read(here.join("ryuplm.json")).unwrap())
            .unwrap()
            .project;
    for k in 1..10 {
        let c = top.join(format!("c{k}"));
        std::fs::create_dir_all(&c).unwrap();
        write_catalogue(&c, &format!("bar{k}"), 10_000);
        // Each names c0's document from 100 of its items.
        for p in walk_items(&c).into_iter().take(100) {
            let id = ryuplm::ids::item_of(&rel(&c, &p)).unwrap();
            let mut item = ryuplm::item::Item::read(&id, &std::fs::read(&p).unwrap()).unwrap();
            item.documents
                .push(ryuplm::document::DocRef::parse(&format!("{project}:{doc}")).unwrap());
            std::fs::write(&p, item.to_text()).unwrap();
        }
    }
    let mut slot = None;
    ask(&mut slot, &here, Request::ProjectInfo {});
    let t = Deadline::start(
        "document where-used across 10 checkouts of 10,000 items",
        Duration::from_secs(1),
    );
    let v = ask(
        &mut slot,
        &here,
        Request::DocumentWhereUsed {
            document: doc,
            within: vec![top.display().to_string()],
            no_dependents: true,
            working: false,
        },
    );
    t.check();
    assert_eq!(
        v["working"].as_array().unwrap().len(),
        1000,
        "{}",
        v["problems"]
    );
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: the bars time a release build"
)]
fn ten_thousand_ecos() {
    use ryuplm::coverage::{Input, cover};
    use ryuplm::reps::At;
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("big");
    std::fs::create_dir_all(&root).unwrap();
    let root = root.canonicalize().unwrap();
    write_catalogue(&root, "bar", 100_000);
    // 10,000 ECOs written beside them, each listing up to four items.
    let (seeded, _) = ryuplm::testing::ecos("bar", 2_000, 10_000);
    let cat = ryuplm::load::Catalogue::load(&ryuplm::testing::catalogue("bar", 100_000)).unwrap();
    let items: Vec<_> = cat.items.keys().cloned().collect();
    for (n, (p, b)) in seeded
        .iter()
        .filter(|(p, _)| p.starts_with("changes/"))
        .enumerate()
    {
        // The seed lists the structure catalogue's items: point each entry at
        // one of the bar catalogue's instead, keeping the file canonical.
        let id = ryuplm::ids::eco_of(p).unwrap();
        let mut e = ryuplm::eco::Eco::read(&id, b).unwrap();
        for (k, a) in e.affected.iter_mut().enumerate() {
            if let ryuplm::eco::Affected::Item { item, rows, .. } = a {
                *item = items[(n * 7919 + k * 104_729) % items.len()].clone();
                rows.clear();
            }
        }
        e.affected.sort_by(|x, y| x.part().cmp(y.part()));
        e.affected.dedup_by(|x, y| x.part() == y.part());
        let at = root.join(p);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, e.to_text()).unwrap();
    }
    let run = d.path().join("run");
    let t = Deadline::start(
        "cold daemon load of 100,000 items and 10,000 ECOs",
        Duration::from_millis(2_500),
    );
    let out = Command::cargo_bin("ryuplm")
        .unwrap()
        .current_dir(&root)
        .env("RYUPLM_RUNTIME_DIR", &run)
        .env("RYUPLM_CONFIG_DIR", d.path().join("config"))
        .env_remove("RYUPLM_NO_DAEMON")
        .arg("info")
        .output()
        .unwrap();
    t.check();
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["result"]["items"], 100_000, "{v}");
    let _ = Command::cargo_bin("ryuplm")
        .unwrap()
        .current_dir(&root)
        .env("RYUPLM_RUNTIME_DIR", &run)
        .args(["daemon", "stop"])
        .output();
    // eco list, warm, in a daemon's session: watched, as the daemon's are
    // (ryucad 34.A).
    let marks = tempfile::tempdir().unwrap();
    let mut slot = Some(
        ryuplm::session::Session::open(&root)
            .unwrap()
            .with_watch(&marks.path().join("m")),
    );
    ask(&mut slot, &root, Request::ProjectInfo {});
    let t = Deadline::start(
        "eco list over 10,000 ECOs, warm",
        Duration::from_millis(100),
    );
    let l = ask(
        &mut slot,
        &root,
        Request::EcoList {
            state: None,
            priority: Some("high".into()),
            item: None,
        },
    );
    t.check();
    let w = slot.as_ref().unwrap().watch_status().unwrap();
    assert_eq!(
        w["watching"], true,
        "the bar measures a watched session: {w}"
    );
    assert!(l["count"].as_u64().unwrap() > 0);
    // Coverage of a change touching 1,000 controlled items.
    let files = ryuplm::session::read_once(&root).unwrap().0;
    let base_cat = ryuplm::load::Catalogue::load(&files).unwrap();
    let mut now: std::collections::BTreeMap<String, Vec<u8>> =
        files.iter().map(|(p, b)| (p.clone(), b.to_vec())).collect();
    let base: std::collections::BTreeMap<String, Vec<u8>> = now.clone();
    let ctl: std::collections::BTreeSet<_> = items.iter().take(1_000).cloned().collect();
    for id in &ctl {
        let mut i = ryuplm::item::Item::clone(&base_cat.items[id]);
        i.description = Some("changed".into());
        now.insert(ryuplm::ids::item_path(id), i.to_text().into_bytes());
    }
    let now_cat = ryuplm::load::Catalogue::load(&now).unwrap();
    let mut reps = ryuplm::reps::Fixed::default();
    let t = Deadline::start(
        "coverage of 1,000 controlled items among 100,000",
        Duration::from_secs(2),
    );
    let c = cover(
        &Input {
            base_files: &base,
            base: &base_cat,
            at_base: &At::Commit("0".repeat(40)),
            now_files: &now,
            now: &now_cat,
            at_now: &At::Working,
            controlled: &ctl,
            required: true,
            base_commit: &"0".repeat(40),
            earlier: &|_| None,
        },
        &mut reps,
    );
    t.check();
    assert_eq!(c.judged.len(), 1_000);
    // eco impact of an ECO affecting 100 items, warm.
    let eco = ask(
        &mut slot,
        &root,
        Request::EcoCreate {
            fields: ryuplm::ecos::New {
                title: Some("A hundred items".into()),
                ..Default::default()
            },
            number: Some("ECO-99999".into()),
            next: None,
            request: None,
            expected_revision: None,
        },
    )["eco"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    ask(
        &mut slot,
        &root,
        Request::EcoAffect {
            eco: eco.clone(),
            parts: items.iter().take(100).map(|i| i.to_string()).collect(),
            uncovered: false,
            against: None,
            dispositions: ryuplm::ecos::Dispositions {
                stock: Some("use_as_is".into()),
                wip: Some("use_as_is".into()),
                field: Some("use_as_is".into()),
                effectivity: Some("immediate".into()),
                notes: None,
            },
            expected_revision: None,
        },
    );
    let impact = || Request::EcoImpact {
        eco: eco.clone(),
        within: vec![],
        no_dependents: true,
    };
    ask(&mut slot, &root, impact());
    let t = Deadline::start("eco impact of 100 items", Duration::from_secs(1));
    let v = ask(&mut slot, &root, impact());
    t.check();
    assert_eq!(v["affected"].as_array().unwrap().len(), 100);
}

fn walk_items(root: &Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    for shard in std::fs::read_dir(root.join("items")).unwrap().flatten() {
        for f in std::fs::read_dir(shard.path()).unwrap().flatten() {
            out.push(f.path());
        }
    }
    out.sort();
    out
}

fn rel(root: &Path, p: &Path) -> String {
    p.strip_prefix(root)
        .unwrap()
        .to_string_lossy()
        .replace('\\', "/")
}

/// `git ARGS` in `dir`, as a committer named `bar`; panics on failure.
fn git(dir: &Path, args: &[&str]) {
    // No automatic gc or maintenance (#2080): committing 100,000 files
    // starts a detached `git gc --auto` that outlives the test and writes
    // packs into `.git` while the TempDir is removed, so the removal
    // fails part way (silently, in TempDir's drop) and leaves the 100,000
    // files behind, filling the bars runner's /tmp inodes.
    let out = std::process::Command::new("git")
        .current_dir(dir)
        .args(["-c", "gc.auto=0", "-c", "maintenance.auto=false"])
        .args(args)
        .env_remove("GIT_DIR")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: the bars time a release build"
)]
fn compliance_of_a_hundred_thousand_items() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("big");
    std::fs::create_dir_all(&root).unwrap();
    let root = root.canonicalize().unwrap();
    ryuplm::server::init(&root, None).unwrap();
    let init = ryuplm::catalogue::Manifest::read(&std::fs::read(root.join("ryuplm.json")).unwrap())
        .unwrap();
    let (files, _) = ryuplm::testing::compliance("bar", 100_000);
    for (p, b) in files {
        let b = if p == ryuplm::catalogue::MANIFEST {
            // init's project ID, the seeded catalogue's regulations.
            let mut m = ryuplm::catalogue::Manifest::read(&b).unwrap();
            m.project = init.project.clone();
            m.to_text().into_bytes()
        } else {
            b
        };
        let at = root.join(&p);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, b).unwrap();
    }
    git(&root, &["init", "-q"]);
    git(&root, &["add", "-A"]);
    git(
        &root,
        &[
            "-c",
            "user.name=bar",
            "-c",
            "user.email=bar@example.com",
            "commit",
            "-qm",
            "seeded",
        ],
    );
    // A daemon's session: watched, as the daemon's are (ryucad 34.A).
    let marks = tempfile::tempdir().unwrap();
    let mut slot = Some(
        ryuplm::session::Session::open(&root)
            .unwrap()
            .with_watch(&marks.path().join("m")),
    );
    ask(&mut slot, &root, Request::ProjectInfo {});
    let t = Deadline::start(
        "check of 100,000 items with two regulations",
        Duration::from_millis(1500),
    );
    let _ = ryuplm::server::handle_safely(
        &mut slot,
        None,
        None,
        &root,
        Request::Check {
            within: vec![],
            against: None,
            as_of: Some("2026-06-15".into()),
        },
    );
    t.check();
    let list = Request::ComplianceList {
        regulation: Some("rohs".into()),
        status: Some("unknown".into()),
        declared: None,
        expiring: false,
        fresh: false,
        as_of: Some("2026-06-15".into()),
        limit: Some(200),
        within: vec![],
    };
    ask(&mut slot, &root, list.clone());
    let t = Deadline::start("compliance list, warm", Duration::from_millis(100));
    ask(&mut slot, &root, list);
    t.check();
    // 1,000 leaves turned not_compliant against HEAD.
    let (edited, _) = ryuplm::testing::compliance_edited("bar", 100_000);
    let mut changed = 0;
    for (p, b) in edited {
        if changed < 1_000
            && p.starts_with("items/")
            && std::fs::read(root.join(&p)).ok().as_deref() != Some(&b[..])
        {
            std::fs::write(root.join(&p), b).unwrap();
            changed += 1;
        }
    }
    let t = Deadline::start(
        "compliance diff of 1,000 changed leaves",
        Duration::from_secs(2),
    );
    ask(
        &mut slot,
        &root,
        Request::ComplianceDiff {
            from: Some("HEAD".into()),
            to: None,
            regulation: None,
            within: vec![],
        },
    );
    t.check();
    // The guard: a watched session was measured, not a fallback.
    let w = slot.as_ref().unwrap().watch_status().unwrap();
    assert_eq!(
        w["watching"], true,
        "the bar measures a watched session: {w}"
    );
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: the bars time a release build"
)]
fn a_rolled_bom_of_ten_thousand_lines() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("tree");
    std::fs::create_dir_all(&root).unwrap();
    let root = root.canonicalize().unwrap();
    ryuplm::server::init(&root, None).unwrap();
    let init = ryuplm::catalogue::Manifest::read(&std::fs::read(root.join("ryuplm.json")).unwrap())
        .unwrap();
    for (p, b) in ryuplm::testing::cost_tree("bar") {
        let b = if p == ryuplm::catalogue::MANIFEST {
            let mut m = ryuplm::catalogue::Manifest::read(&b).unwrap();
            m.project = init.project.clone();
            m.to_text().into_bytes()
        } else {
            b
        };
        let at = root.join(&p);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, b).unwrap();
    }
    // A daemon's session: watched, as the daemon's are (ryucad 34.A).
    let marks = tempfile::tempdir().unwrap();
    let mut slot = Some(
        ryuplm::session::Session::open(&root)
            .unwrap()
            .with_watch(&marks.path().join("m")),
    );
    let ask_tree = || Request::BomGet {
        item: "T-0".into(),
        rev: None,
        depth: None,
        within: vec![],
        cost: true,
        rolled: true,
    };
    let cold = ask(&mut slot, &root, ask_tree());
    assert_eq!(cold["rolled"], true);
    assert_eq!(
        cold["sum"]["currencies"].as_object().unwrap().len(),
        2,
        "{}",
        cold["sum"]
    );
    let t = Deadline::start(
        "bom show --cost --rolled of 10,010 lines over ten levels, warm",
        Duration::from_millis(200),
    );
    let warm = ask(&mut slot, &root, ask_tree());
    t.check();
    assert_eq!(warm["sum"], cold["sum"]);
    let w = slot.as_ref().unwrap().watch_status().unwrap();
    assert_eq!(
        w["watching"], true,
        "the bar measures a watched session: {w}"
    );
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: the bars time a release build"
)]
fn a_long_request_is_read() {
    // Design 1063: a 65,536-character body with 1,000 references read and
    // resolved against 100,000 items in 50 ms warm.
    let cat = ryuplm::load::Catalogue::load(&ryuplm::testing::catalogue("bar", 100_000)).unwrap();
    let max = ryuplm::request::MAX_REFS;
    let mut body = String::from("### Items\n\n");
    // The seeded catalogue repeats some numbers, and holds some as previous
    // ones: a number is written only when it names one item.
    let mut held: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for i in cat.items.values() {
        *held.entry(i.number.as_str()).or_default() += 1;
        for p in &i.previous_numbers {
            *held.entry(p.as_str()).or_default() += 1;
        }
    }
    for (k, (id, item)) in cat.items.iter().step_by(100).take(max).enumerate() {
        // A third by reference, the rest by number.
        if k % 3 == 0 || held[item.number.as_str()] > 1 {
            body.push_str(&format!("item/{id}\n"));
        } else {
            body.push_str(&item.number);
            body.push('\n');
        }
    }
    body.push_str("\n### Priority\n\nHigh\n\n### Description\n\n");
    while body.chars().count() < ryuplm::request::MAX_BODY {
        body.push_str("The bracket cracks at the bend under load. ");
    }
    let body: String = body.chars().take(ryuplm::request::MAX_BODY).collect();
    let read = || ryuplm::request::read(&body, true, &[&cat], &[]).unwrap();
    let first = read();
    let parts = first["parts"].as_array().unwrap();
    assert_eq!(parts.len(), max);
    assert!(
        parts.iter().all(|p| p.get("id").is_some()),
        "every one resolves"
    );
    assert_eq!(first["truncated"], false);
    let t = Deadline::start("a long request read", Duration::from_millis(50));
    let again = read();
    t.check();
    assert_eq!(first, again);
}
