//! Design 72's bars for assemblies at scale: 1,000 pins of 19 sizes on a
//! fixed plate (1,001 occurrences of 20 parts), each held by one of
//! 1,000 mates (fastened, revolute, revolute driven to 30°). The
//! assembly's rebuild over parts already built solves in under 0.1 s
//! when its poses hold and under 1 s from poses jostled about a degree
//! and a tenth of a millimetre off; and a daemon started cold over a warm
//! disk cache answers `rebuild` for it in under 2 s, writing nothing new.
//! Each prints the machine it ran on. Release builds only. The project is
//! `tests/bar_project`'s, which `benches/assembly.rs` builds too.
//!
//! The bars are design 72's on the machine they are recorded on: with
//! `RYUCAD_BARS=1` they are asserted as they are. CI's runners differ
//! from run to run, so there they are asserted ten times looser, which
//! still catches a cost that grows out of hand.

mod bar_project;

use assert_cmd::Command;
use bar_project::{id, jostle, machine, must, project, project_over_dependency, write};
use ryucad::session::Session;
use serde_json::{Value, json};
use std::path::Path;
use std::time::Instant;

/// How much slack the bars get: none where they are being recorded
/// (`RYUCAD_BARS` set), else ten times.
fn slack() -> f64 {
    if std::env::var_os("RYUCAD_BARS").is_some() {
        1.0
    } else {
        10.0
    }
}

/// The best of three runs of the assembly's rebuild over its parts as
/// `s` has them built, in milliseconds, and the last result's warnings.
fn assembly_ms(s: &mut Session) -> (f64, Vec<Value>) {
    let part = s.project().part(&id("asm")).unwrap().clone();
    let mut fastest = f64::INFINITY;
    let mut warnings = Vec::new();
    for _ in 0..3 {
        let t = Instant::now();
        let r = s.rebuilt_as(part.clone()).unwrap();
        fastest = fastest.min(t.elapsed().as_secs_f64() * 1e3);
        assert_eq!(
            r.failed(),
            0,
            "{:?}",
            r.features.iter().find(|(_, r)| r.is_err())
        );
        assert!(r.solve.as_ref().unwrap().report.converged);
        warnings = r.warnings(&id("asm"));
    }
    (fastest, warnings)
}

#[test]
#[cfg_attr(debug_assertions, ignore = "minutes in a debug build")]
fn a_thousand_mates_solve_held_and_jostled() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = project(dir.path());
    let built = s.rebuilt(&id("asm")).unwrap();
    assert_eq!(
        built.warnings(&id("asm")),
        Vec::<Value>::new(),
        "the poses hold"
    );
    let (held, warnings) = assembly_ms(&mut s);
    assert!(warnings.is_empty(), "{warnings:?}");
    jostle(dir.path());
    s.refresh().unwrap();
    let (jostled, warnings) = assembly_ms(&mut s);
    assert!(
        warnings.iter().any(|w| w["code"] == "assembly_stale"),
        "{warnings:?}"
    );
    println!(
        "1,000 mates over 1,001 occurrences of 20 parts, on {}: held {held:.1} ms, jostled \
         {jostled:.1} ms",
        machine()
    );
    assert!(held < 100.0 * slack(), "held: {held:.1} ms");
    assert!(jostled < 1000.0 * slack(), "jostled: {jostled:.1} ms");
}

/// Every file under `dir`, for counting what a cache holds.
fn files(dir: &Path) -> usize {
    let mut n = 0;
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            if e.file_type().unwrap().is_dir() {
                todo.push(e.path());
            } else {
                n += 1;
            }
        }
    }
    n
}

#[test]
#[cfg_attr(debug_assertions, ignore = "minutes in a debug build")]
fn a_cold_daemon_over_a_warm_cache_answers_within_two_seconds() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("p");
    std::fs::create_dir(&root).unwrap();
    drop(project(&root));
    let (run, cache) = (dir.path().join("run"), dir.path().join("cache"));
    let ryucad = |args: &[&str]| -> Value {
        let out = Command::cargo_bin("ryucad")
            .unwrap()
            .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
            .current_dir(&root)
            .args(args)
            .env("RYUCAD_RUNTIME_DIR", &run)
            .env("RYUCAD_CONFIG_DIR", dir.path().join("config"))
            .env("RYUCAD_CACHE_DIR", &cache)
            .env("RYUCAD_IDLE_TIMEOUT", "60")
            .output()
            .unwrap();
        serde_json::from_slice(&out.stdout)
            .unwrap_or_else(|_| panic!("{args:?}: {}", String::from_utf8_lossy(&out.stderr)))
    };
    // A daemon fills the cache, and stops.
    let t = Instant::now();
    let first = ryucad(&["rebuild", "asm"]);
    let cold = t.elapsed().as_secs_f64() * 1e3;
    assert_eq!(first["ok"], true, "{first}");
    ryucad(&["daemon", "stop"]);
    let entries = files(&cache);
    assert!(entries >= 20, "every part's body: {entries}");
    // A new one, over the warm cache.
    let t = Instant::now();
    let again = ryucad(&["rebuild", "asm"]);
    let warm = t.elapsed().as_secs_f64() * 1e3;
    assert_eq!(again["ok"], true, "{again}");
    assert_eq!(
        again["result"]["parts"][0]["hash"],
        first["result"]["parts"][0]["hash"]
    );
    assert_eq!(files(&cache), entries, "nothing built, so nothing written");
    // What a request that builds nothing costs with 2,000 feature files to
    // check for freshness (issue #25): the best of five.
    let mut request = f64::INFINITY;
    for _ in 0..5 {
        let t = Instant::now();
        assert_eq!(ryucad(&["part", "list"])["ok"], true);
        request = request.min(t.elapsed().as_secs_f64() * 1e3);
    }
    ryucad(&["daemon", "stop"]);
    println!(
        "a cold daemon's rebuild of 1,001 occurrences, on {}: {cold:.0} ms filling the cache, \
         {warm:.0} ms over it; then {request:.0} ms a `part list`",
        machine()
    );
    assert!(warm < 2000.0 * slack(), "warm: {warm:.0} ms");
}

/// The best of five runs of `f` on `s`, in milliseconds, and its last
/// answer.
fn best_ms(s: &mut Session, f: impl Fn(&mut Session) -> Value) -> (f64, Value) {
    let mut fastest = f64::INFINITY;
    let mut out = Value::Null;
    for _ in 0..5 {
        let t = Instant::now();
        out = f(s);
        fastest = fastest.min(t.elapsed().as_secs_f64() * 1e3);
    }
    (fastest, out)
}

/// Design 180's bars: the assembly's flat BOM, and where a pin is used,
/// each in under 50 ms, read from its 2,021 files with nothing rebuilt
/// (the methods themselves: a request's freshness check over the files
/// is design 72's).
#[test]
#[cfg_attr(debug_assertions, ignore = "minutes in a debug build")]
fn a_thousand_pins_give_their_bom_and_where_used_within_fifty_ms() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = project(dir.path());
    let (bom, v) = best_ms(&mut s, |s| {
        let ask = ryucad::bom::Ask {
            part: Some("asm"),
            rev: None,
            flat: true,
            depth: None,
            format: None,
            prices: false,
        };
        ryucad::bom::get(s, &ask).unwrap()
    });
    let total: u64 = v["flat"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["quantity"]["count"].as_u64().unwrap())
        .sum();
    assert_eq!(total, 1001);
    let (used, v) = best_ms(&mut s, |s| {
        ryucad::bom::where_used(
            s,
            &ryucad::bom::WhereUsed {
                part: "pin0",
                label: None,
                working: false,
                direct: false,
                within: &[],
                no_dependents: true,
            },
        )
        .unwrap()
    });
    assert_eq!(v["working"][0]["assembly"], "asm");
    println!(
        "BOM of 1,001 occurrences of 20 parts, on {}: flat {bom:.1} ms, where-used {used:.1} ms",
        machine()
    );
    assert!(bom < 50.0 * slack(), "{bom} ms");
    assert!(used < 50.0 * slack(), "{used} ms");
}

/// Design 233's bar: the same assembly with its 20 parts released in a
/// dependency rebuilds over parts already built within 1.25 times the
/// assembly whose parts are its own.
#[test]
#[cfg_attr(debug_assertions, ignore = "minutes in a debug build")]
fn a_thousand_pins_from_a_dependency_rebuild_as_fast_as_their_own() {
    let dir = tempfile::tempdir().unwrap();
    let mut own = project(&dir.path().join("own"));
    own.rebuilt(&id("asm")).unwrap();
    let (local, _) = assembly_ms(&mut own);
    let mut s = project_over_dependency(&dir.path().join("dep"));
    let built = s.rebuilt(&id("asm")).unwrap();
    assert_eq!(built.failed(), 0);
    assert_eq!(
        built.warnings(&id("asm")),
        Vec::<Value>::new(),
        "the poses hold"
    );
    let (foreign, _) = assembly_ms(&mut s);
    println!(
        "1,000 mates over 1,001 occurrences of 20 parts, on {}: their own {local:.1} ms, \
         from a dependency {foreign:.1} ms",
        machine()
    );
    assert!(
        foreign < 1.25 * local * slack(),
        "from a dependency {foreign:.1} ms against {local:.1} ms"
    );
}

/// Design 233's bar for BOMs: the same assembly's flat BOM, its 20 parts
/// released in a dependency and read at their locked commits, within 1.25
/// times the flat BOM of the assembly whose parts are its own.
#[test]
#[cfg_attr(debug_assertions, ignore = "minutes in a debug build")]
fn a_thousand_pins_from_a_dependency_give_their_bom_as_fast_as_their_own() {
    let dir = tempfile::tempdir().unwrap();
    let flat = |s: &mut Session| {
        let ask = ryucad::bom::Ask {
            part: Some("asm"),
            rev: None,
            flat: true,
            depth: None,
            format: None,
            prices: false,
        };
        ryucad::bom::get(s, &ask).unwrap()
    };
    let mut own = project(&dir.path().join("own"));
    let (local, _) = best_ms(&mut own, flat);
    let mut s = project_over_dependency(&dir.path().join("dep"));
    let (foreign, v) = best_ms(&mut s, flat);
    assert_eq!(v["problems"], serde_json::json!([]), "{v}");
    let total: u64 = v["flat"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["quantity"]["count"].as_u64().unwrap())
        .sum();
    assert_eq!(total, 1001);
    assert!(
        v["flat"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["dependency"] == "lib")
    );
    println!(
        "flat BOM of 1,001 occurrences of 20 parts, on {}: their own {local:.1} ms, \
         from a dependency {foreign:.1} ms",
        machine()
    );
    assert!(
        foreign < 1.25 * local * slack(),
        "from a dependency {foreign:.1} ms against {local:.1} ms"
    );
}

/// Design 233's bar for where-used over checkouts: a library searching 10
/// checkouts on disk, each a repository of 100 assemblies placing its
/// bolt, every one released and official, answers within 1 s from a
/// session opened cold (nothing read before; its own labels read from its
/// own history, with an empty dependency cache).
#[test]
#[cfg_attr(debug_assertions, ignore = "minutes in a debug build")]
fn where_used_over_ten_checkouts_of_a_hundred_releases_within_a_second() {
    use ryucad::doc::canonical;
    use ryucad::doc::id::ProjectId;
    use serde_json::json;
    use std::collections::BTreeMap;
    let dir = tempfile::tempdir().unwrap();
    let git = |at: &Path, args: &[&str]| {
        let out = ryupdm::git_env::isolated()
            .args(["-c", "user.name=Test", "-c", "user.email=t@example.com"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(at)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    };
    // The library: its bolt released as A, official on main.
    let lib = dir.path().join("lib");
    std::fs::create_dir_all(&lib).unwrap();
    git(&lib, &["init", "-q", "-b", "main"]);
    ryucad::server::init(&lib, None).unwrap();
    let mut l = Session::open(&lib).unwrap();
    bar_project::must(&mut l, "part.create", json!({"part": "bolt"}));
    bar_project::must(
        &mut l,
        "feature.add",
        json!({"part": "bolt", "type": "cylinder", "id": "shank",
               "params": {"radius": 3, "height": 20}}),
    );
    bar_project::must(
        &mut l,
        "props.set",
        json!({"part": "bolt", "properties": {"number": "B-6"}}),
    );
    bar_project::must(&mut l, "release.propose", json!({"part": "bolt"}));
    git(&lib, &["add", "."]);
    git(&lib, &["commit", "-q", "-m", "bolt A"]);
    let commit = git(&lib, &["rev-parse", "HEAD"]).trim().to_owned();
    let me = l.project().manifest.project.clone().unwrap();
    let content = {
        let f = ryucad::doc::source::Folder(&lib);
        ryupdm::content::hash(&f, &id("bolt")).unwrap()
    };
    let url = format!("file://{}", lib.display());
    // Ten checkouts of a hundred released assemblies each, written as
    // files: each placing two of the library's bolts.
    let mut folders = Vec::new();
    for k in 0..10u8 {
        let c = dir.path().join(format!("c{k}"));
        std::fs::create_dir_all(&c).unwrap();
        git(&c, &["init", "-q", "-b", "main"]);
        let theirs = ProjectId::from_bytes([k + 10; 16]);
        let mut files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        let mut put = |path: String, v: serde_json::Value| {
            files.insert(path, canonical::to_string(&v).into_bytes());
        };
        put(
            "ryucad.json".into(),
            json!({"default_unit": "mm", "format": 3, "kind": "ryucad.project",
                   "project": theirs,
                   "dependencies": {me.as_str(): {"name": "lib", "path": "", "url": url}}}),
        );
        put(
            "ryucad.lock".into(),
            json!({"format": 1, "kind": "ryucad.lock", "projects": {me.as_str(): {
                "labels": {"bolt/A": {"commit": commit, "content": content}},
                "path": "", "release_branch": "main", "url": url, "via": []}}}),
        );
        let pose = json!({"origin_m": [0, 0, 0], "z": [0, 0, 1], "x": [1, 0, 0]});
        for i in 0..100 {
            let a = format!("a{i}");
            put(
                format!("parts/{a}/part.json"),
                json!({"features": ["b1", "b2"], "format": 4, "kind": "ryucad.part",
                       "part_kind": "assembly", "items": {format!("{me}:bolt"): 1}}),
            );
            for b in ["b1", "b2"] {
                put(
                    format!("parts/{a}/features/{b}.json"),
                    json!({"format": 6, "kind": "ryucad.feature", "type": "instance",
                           "project": me, "part": "bolt", "rev": {"label": "A"}, "pose": pose}),
                );
            }
        }
        for i in 0..100 {
            let a = id(&format!("a{i}"));
            let r = ryupdm::record::Record::Release(ryupdm::record::Release {
                project: theirs.clone(),
                part: a.clone(),
                label: "A".into(),
                content: ryupdm::content::hash(&files, &a).unwrap(),
                properties: BTreeMap::new(),
                results: BTreeMap::new(),
                built_with: ryupdm::record::BuiltWith {
                    ryucad: "0".into(),
                    ryukei: "0".into(),
                    commit: "c".into(),
                    product: None,
                },
                released_by: ryupdm::record::ReleasedBy {
                    name: None,
                    email: None,
                    participant: "agent".into(),
                },
                supersedes: None,
                note: None,
            });
            files.insert(r.path(), canonical::to_string(&r.to_json()).into_bytes());
        }
        for (path, bytes) in &files {
            let at = c.join(path);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, bytes).unwrap();
        }
        git(&c, &["add", "."]);
        git(&c, &["commit", "-q", "-m", "a hundred, released"]);
        folders.push(c.display().to_string());
    }
    let mut fastest = f64::INFINITY;
    let mut v = serde_json::Value::Null;
    for _ in 0..3 {
        // Cold: a session opened afresh, an empty dependency cache.
        let mut s = Session::open(&lib).unwrap();
        s.set_deps_cache(ryupdm::deps::Cache::new(dir.path().join("cache")));
        let t = Instant::now();
        v = ryucad::bom::where_used(
            &mut s,
            &ryucad::bom::WhereUsed {
                part: "bolt",
                label: None,
                working: false,
                direct: false,
                within: &folders,
                no_dependents: false,
            },
        )
        .unwrap();
        fastest = fastest.min(t.elapsed().as_secs_f64() * 1e3);
    }
    assert_eq!(v["problems"], json!([]), "{v}");
    assert_eq!(v["working"].as_array().unwrap().len(), 1000);
    assert_eq!(v["released"].as_array().unwrap().len(), 1000);
    assert_eq!(v["released"][0]["count"], 2);
    println!(
        "where-used over 10 checkouts of 100 released assemblies, on {}: {fastest:.0} ms cold",
        machine()
    );
    assert!(fastest < 1000.0 * slack(), "{fastest:.0} ms");
}
/// Plan 31.B's measurement for design 603: a batch's ops each solve the
/// assemblies they reach, as single writes do. This times batches of 1,
/// 10 and 50 parameter writes to the 1,000-mate assembly and prints the
/// cost per op; plan 31.C decides from it whether solving once at the
/// batch's end is needed for #810's bar. Printed, never asserted.
#[test]
#[ignore = "a measurement for plan 31.C: --ignored --nocapture"]
fn a_batch_solves_the_assembly_once_per_op() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = project(dir.path());
    s.rebuilt(&id("asm")).unwrap();
    let mut line = Vec::new();
    for (round, n) in [1usize, 10, 50].into_iter().enumerate() {
        let ops: Vec<Value> = (0..n)
            .map(|i| {
                let mut p = serde_json::Map::new();
                p.insert(
                    format!("t{i}"),
                    serde_json::json!(format!("{} mm", round + 1)),
                );
                serde_json::json!({"method": "param.set",
                                   "params": {"part": "asm", "parameters": p}})
            })
            .collect();
        let t = Instant::now();
        let v = bar_project::must(
            &mut s,
            "batch",
            serde_json::json!({"ops": ops, "rebuild": false}),
        );
        let ms = t.elapsed().as_secs_f64() * 1e3;
        assert_eq!(v["parts"]["asm"]["status"], "updated", "{v}");
        line.push(format!(
            "{n} ops {ms:.0} ms ({:.1} ms an op)",
            ms / n as f64
        ));
    }
    println!(
        "batches of param.set on the 1,000-mate assembly, on {}: {}",
        machine(),
        line.join(", ")
    );
}

/// Design 698's #840 bar: one pin of the 1,001 occurrences moved by its
/// mate since a commit; `interference --changed-since` examines at most a
/// twentieth of the full check's pairs (one of 1,000 here), skips the
/// rest, and finds for that pin what the full check finds. A count, so
/// asserted as it is everywhere.
#[test]
#[cfg_attr(debug_assertions, ignore = "minutes in a debug build")]
fn one_pin_moved_checks_a_twentieth_of_the_pairs() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = project(dir.path());
    let git = |args: &[&str]| {
        let out = ryupdm::git_env::isolated()
            .args(["-c", "user.name=Test", "-c", "user.email=t@example.com"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(dir.path())
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    git(&["init", "-q", "-b", "main"]);
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "pins"]);
    // Pin 0's mate puts it 5 mm further along x: the solve moves it.
    let rel = "parts/asm/features/m0.json";
    let mut m: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.path().join(rel)).unwrap()).unwrap();
    m["a"]["offset"]["origin"][0] = json!("15 mm");
    write(dir.path(), rel, &m);
    s.refresh().unwrap();
    let full = must(&mut s, "interference", json!({"part": "asm"}));
    let scoped = must(
        &mut s,
        "interference",
        json!({"part": "asm", "changed_since": "HEAD"}),
    );
    assert_eq!(
        scoped["scope"]["occurrences"],
        json!(["p0"]),
        "{}",
        scoped["scope"]
    );
    let (pairs, all) = (
        scoped["pairs"].as_u64().unwrap(),
        full["pairs"].as_u64().unwrap(),
    );
    assert!(pairs * 20 <= all, "{pairs} of {all} pairs examined");
    assert_eq!(pairs + scoped["scope"]["skipped"].as_u64().unwrap(), all);
    let p0 = |v: &Value, k: &str| -> Vec<Value> {
        v[k].as_array()
            .unwrap()
            .iter()
            .filter(|i| i["b"].as_str().unwrap().starts_with("asm/p0/"))
            .cloned()
            .collect()
    };
    for k in ["interferences", "touching", "unchecked"] {
        assert_eq!(p0(&scoped, k), p0(&full, k), "{k}");
    }
    println!(
        "interference since a commit, one pin of 1,001 occurrences moved, on {}: \
         {pairs} of {all} pairs examined",
        machine()
    );
}
