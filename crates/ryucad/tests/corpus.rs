//! ryucad's corpus (design 192, plan 7.D): projects modelled through the
//! CLI by the scripts beside them in `tests/corpus`, committed, each
//! rebuilt and checked from nothing against `tests/corpus/manifest.json`
//! (per part what builds and what fails with which code, each solid's
//! hash and counts, each assembly's occurrences and solve, and `check
//! --interference`'s findings by code); and, when `scripts/fetch-corpus.sh` has fetched
//! them, openly licensed STEP assemblies pinned in
//! `tests/corpus/pinned.txt`, imported into a new project each, which
//! must build no fewer parts than recorded there (the `slow` ones only
//! when run by name), and whose every part that builds must build to the
//! same counts exported to STEP and imported again, but for the known
//! failures its `roundtrip` lines name with their issues.
//!
//! Release only (its own step in full.yml): minutes in a debug build.
//! After a change that alters what the corpus builds on purpose:
//!
//! ```text
//! UPDATE_MANIFEST=1 cargo test -p ryucad --release --test corpus
//! ```
//!
//! and review the diff, as with the golden hashes.

use ryucad::doc::canonical;
use ryucad::proto::Request;
use ryucad::server::handle;
use ryucad::session::Session;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[path = "common/mfg.rs"]
mod mfg;

fn corpus() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus")
}

/// The committed projects, by folder.
const PROJECTS: [&str; 7] = [
    "radial-engine",
    "gearbox",
    "printer-frame",
    "enclosure",
    "infill-bracket",
    "flat-pack-card",
    "mfg-parts",
];

fn call(s: &mut Session, method: &str, params: Value) -> ryucad::error::Result<Value> {
    handle(s, Request::from_rpc(method, Some(params))?)
}

/// Copies a project folder: the corpus lies inside ryucad's own
/// repository, whose drivers and merge state are none of its business.
fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let target = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy(&e.path(), &target);
        } else {
            std::fs::copy(e.path(), target).unwrap();
        }
    }
}

/// A report that may come back as `rebuild_failed` or `check_failed`:
/// the report either way.
fn report(r: ryucad::error::Result<Value>) -> Value {
    match r {
        Ok(v) => v,
        Err(e) => match e.details.get("report") {
            Some(r) => r.clone(),
            None => e.details,
        },
    }
}

/// What the manifest records of one project: rebuilt and checked from
/// nothing in a fresh session.
fn summary(root: &Path) -> Value {
    let dir = tempfile::tempdir().unwrap();
    copy(root, dir.path());
    let mut s = Session::open(dir.path()).unwrap();
    let built = report(call(&mut s, "rebuild", json!({})));
    let mut parts = Map::new();
    for p in built["parts"].as_array().unwrap() {
        let mut failed = Map::new();
        let mut dependent = 0;
        for f in p["features"].as_array().unwrap() {
            if f["ok"] == true {
                continue;
            }
            let code = f["error"]["code"].as_str().unwrap();
            if code == "dependency_failed" {
                dependent += 1;
            } else {
                failed.insert(f["id"].as_str().unwrap().into(), json!(code));
            }
        }
        let mut row = json!({
            "features": p["features"].as_array().unwrap().len(),
            "failed": failed,
            "dependency_failed": dependent,
        });
        if p["kind"] == "assembly" {
            row["kind"] = json!("assembly");
            row["occurrences"] = p["occurrence_count"].clone();
            row["solve"] = json!({
                "state": p["solve"]["state"],
                "dof": p["solve"]["dof"],
            });
        } else {
            row["kind"] = json!("part");
            let mut solids = Map::new();
            for sd in p["solids"].as_array().unwrap() {
                solids.insert(
                    sd["solid"].as_str().unwrap().into(),
                    json!({"hash": sd["hash"], "counts": sd["counts"], "shown": sd["shown"]}),
                );
            }
            row["solids"] = Value::Object(solids);
            // Field bodies (ryufield 1.C): the part's 3MF at chord 0.02 mm,
            // its hash (at a fixed time stamp) and each field body's triangles
            // and unresolved count.
            if p["solids"]
                .as_array()
                .unwrap()
                .iter()
                .any(|x| x["kind"] == json!("field"))
            {
                let out = dir
                    .path()
                    .join(format!("{}.3mf", p["part"].as_str().unwrap()));
                let a = call(
                    &mut s,
                    "export",
                    json!({"part": p["part"], "out": out.to_str().unwrap(), "chord": "0.02 mm",
                           "time_stamp": "2026-12-18T00:00:00"}),
                )
                .unwrap();
                let bytes = std::fs::read(&out).unwrap();
                std::fs::remove_file(&out).unwrap();
                row["fields"] = json!({
                    "3mf": blake3::hash(&bytes).to_hex()[..32].to_owned(),
                    "bodies": a["fields"],
                });
            }
        }
        parts.insert(p["part"].as_str().unwrap().into(), row);
    }
    // Interference runs only when asked (design 525): the manifest
    // records it, so the corpus asks.
    let checked = report(call(&mut s, "check", json!({"interference": true})));
    let mut codes = Map::new();
    for f in checked["findings"].as_array().unwrap() {
        let code = f["code"].as_str().unwrap().to_owned();
        let n = codes.get(&code).and_then(Value::as_u64).unwrap_or(0);
        codes.insert(code, json!(n + 1));
    }
    json!({
        "parts": parts,
        "check": {"errors": checked["errors"], "warnings": checked["warnings"], "codes": codes},
        "drawings": drawings(&mut s),
    })
}

/// Each drawing of the project (design 417, plan 9.D), by `<part>/<id>`:
/// its views with their pieces drawn, its annotations' texts, its
/// findings by code, each sheet's score, and the BLAKE3 of its PDF as the
/// daemon writes it: the bytes are the same on every platform.
fn drawings(s: &mut Session) -> Value {
    let out_dir = tempfile::tempdir().unwrap();
    let listed = call(s, "drawing.list", json!({})).unwrap();
    let mut out = Map::new();
    for d in listed["drawings"].as_array().unwrap() {
        let (part, id) = (d["part"].as_str().unwrap(), d["drawing"].as_str().unwrap());
        let got = call(s, "drawing.get", json!({"part": part, "drawing": id})).unwrap();
        let mut views = Map::new();
        let mut notes = Map::new();
        for sheet in got["sheets"].as_array().unwrap() {
            for v in sheet["views"].as_array().unwrap() {
                views.insert(
                    v["view"].as_str().unwrap().into(),
                    json!({"type": v["type"], "scale": v["scale"], "pieces": v["pieces"],
                           "failed": v.get("error").map(|e| e["code"].clone())}),
                );
            }
            for a in sheet["annotations"].as_array().unwrap() {
                notes.insert(a["annotation"].as_str().unwrap().into(), a["text"].clone());
            }
        }
        let mut codes = Map::new();
        for f in got["findings"].as_array().unwrap() {
            let code = f["code"].as_str().unwrap().to_owned();
            let n = codes.get(&code).and_then(Value::as_u64).unwrap_or(0);
            codes.insert(code, json!(n + 1));
        }
        let pdf = out_dir.path().join(format!("{part}-{id}.pdf"));
        call(
            s,
            "drawing.export",
            json!({"part": part, "drawing": id, "out": pdf.to_str().unwrap()}),
        )
        .unwrap();
        let bytes = std::fs::read(&pdf).unwrap();
        std::fs::remove_file(&pdf).unwrap();
        out.insert(
            format!("{part}/{id}"),
            json!({"views": views, "annotations": notes, "findings": codes,
                   "scores": got["scores"], "pdf": blake3::hash(&bytes).to_hex().to_string()}),
        );
    }
    Value::Object(out)
}

/// Views of the committed drawings past design 484's bar, each with its issue.
const KNOWN_UNCERTAIN: &[(&str, &str)] = &[];

/// Every view of every committed drawing draws, with at most a tenth of
/// its pieces uncertain (design 484, plan 17.B), unless it is in
/// [`KNOWN_UNCERTAIN`].
fn views_certify(now: &Value) {
    for (project, p) in now["projects"].as_object().unwrap() {
        for (drawing, d) in p["drawings"].as_object().unwrap() {
            for (id, v) in d["views"].as_object().unwrap() {
                let key = format!("{project}/{drawing}/{id}");
                if KNOWN_UNCERTAIN.iter().any(|(k, _)| *k == key) {
                    continue;
                }
                assert!(v["failed"].is_null(), "{key}: {}", v["failed"]);
                let n = |k: &str| v["pieces"][k].as_u64().unwrap_or(0);
                let all = n("visible") + n("hidden") + n("uncertain");
                assert!(
                    n("uncertain") * 10 <= all,
                    "{key}: {} of {all} uncertain",
                    n("uncertain")
                );
            }
        }
    }
}

#[test]
#[cfg_attr(debug_assertions, ignore = "minutes in a debug build")]
fn the_committed_projects_build_as_the_manifest_says() {
    let path = corpus().join("manifest.json");
    let mut now = Map::new();
    for name in PROJECTS {
        now.insert(name.into(), summary(&corpus().join(name)));
    }
    let now = json!({"projects": now});
    views_certify(&now);
    if std::env::var_os("UPDATE_MANIFEST").is_some() {
        std::fs::write(&path, canonical::to_string(&now)).unwrap();
        return;
    }
    let recorded: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    for name in PROJECTS {
        let (r, n) = (&recorded["projects"][name], &now["projects"][name]);
        for (part, row) in n["parts"].as_object().unwrap() {
            assert_eq!(&r["parts"][part], row, "{name}/{part}");
        }
        assert_eq!(r, n, "{name}");
    }
}

/// A committed drawing's views stand on the sheet where its file says,
/// whatever extents the kernel's pieces give them: a view placed by `at`
/// at that point, one placed by `offset` that far from its parent. So a
/// change to how a view is cut into pieces never moves a placed view
/// (#2284, where the propeller's top view's box shrank by 0.7 mm).
#[test]
#[cfg_attr(debug_assertions, ignore = "a minute in a debug build")]
fn placed_views_stand_where_their_file_says() {
    let dir = tempfile::tempdir().unwrap();
    copy(&corpus().join("radial-engine"), dir.path());
    let file = dir.path().join("parts/propeller/drawings/main.json");
    let mm = |v: &Value| -> f64 {
        let text = v.as_str().unwrap();
        text.strip_suffix(" mm").unwrap().parse().unwrap()
    };
    // As the file has it, and with its views moved.
    for (dx, dy, more) in [(0.0, 0.0, 0.0), (5.25, -3.5, 1.625)] {
        let mut told: Value =
            serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        for v in told["views"].as_object_mut().unwrap().values_mut() {
            if v.get("at").is_some() {
                let (x, y) = (mm(&v["at"][0]) + dx, mm(&v["at"][1]) + dy);
                v["at"] = json!([format!("{x:.3} mm"), format!("{y:.3} mm")]);
            } else {
                v["offset"] = json!(format!("{:.3} mm", mm(&v["offset"]) + more));
            }
        }
        std::fs::write(&file, canonical::to_string(&told)).unwrap();
        let mut s = Session::open(dir.path()).unwrap();
        let got = call(
            &mut s,
            "drawing.get",
            json!({"part": "propeller", "drawing": "main"}),
        )
        .unwrap();
        let views = got["sheets"][0]["views"].as_array().unwrap();
        let told = told["views"].as_object().unwrap();
        assert_eq!(views.len(), told.len());
        for v in views {
            let id = v["view"].as_str().unwrap();
            let t = &told[id];
            let want = if t.get("at").is_some() {
                [mm(&t["at"][0]), mm(&t["at"][1])]
            } else {
                let from = &told[t["from"].as_str().unwrap()]["at"];
                let (x, y, by) = (mm(&from[0]), mm(&from[1]), mm(&t["offset"]));
                match t["side"].as_str().unwrap() {
                    "top" => [x, y + by],
                    "right" => [x + by, y],
                    side => panic!("{id}: {side}"),
                }
            };
            for (k, w) in want.into_iter().enumerate() {
                let at = v["at_mm"][k].as_f64().unwrap();
                assert!((at - w).abs() < 1e-6, "{id}: {} for {want:?}", v["at_mm"]);
            }
        }
    }
}

/// Where `scripts/fetch-corpus.sh` puts the pinned files.
fn fetched() -> PathBuf {
    std::env::var_os("RYUCAD_CORPUS").map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/corpus"),
        PathBuf::from,
    )
}

/// `pinned.txt`'s lines of `kind` (`builds`, or `slow` for files run by
/// name only): (parts at least, the file in the cache). `RYUCAD_PINNED`
/// keeps only the files whose path holds it (one Voron file at a time).
fn pinned(kind: &str) -> Vec<(usize, String)> {
    let prefix = format!("{kind} ");
    let only = std::env::var("RYUCAD_PINNED").unwrap_or_default();
    std::fs::read_to_string(corpus().join("pinned.txt"))
        .unwrap()
        .lines()
        .filter_map(|l| l.strip_prefix(prefix.as_str()))
        .map(|l| {
            let (n, path) = l.split_once(' ').unwrap();
            (n.parse().unwrap(), path.to_owned())
        })
        .filter(|(_, path)| path.contains(only.as_str()))
        .collect()
}

/// The parts (not assemblies) of `s`'s project whose every feature
/// builds, by ID.
fn built_parts(s: &mut Session) -> Vec<String> {
    let built = report(call(s, "rebuild", json!({})));
    built["parts"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p["kind"] != "assembly" && p["failed"] == 0)
        .map(|p| p["part"].as_str().unwrap().to_owned())
        .collect()
}

/// `pinned.txt`'s `roundtrip <part> #<issue> <file>` lines: parts of
/// `file` known not to build to the same counts through STEP and back,
/// each with the open issue that says why.
fn known_round_trips(file: &str) -> std::collections::BTreeSet<String> {
    std::fs::read_to_string(corpus().join("pinned.txt"))
        .unwrap()
        .lines()
        .filter_map(|l| l.strip_prefix("roundtrip "))
        .filter_map(|l| {
            let mut words = l.splitn(3, ' ');
            let (part, issue, path) = (words.next()?, words.next()?, words.next()?);
            assert!(issue.starts_with('#'), "pinned.txt: {l}: no issue");
            (path == file).then(|| part.to_owned())
        })
        .collect()
}

/// Each pinned assembly of `pinned.txt`'s `builds` lines, imported into a
/// project of its own, builds no fewer parts than it records; every part
/// that builds, exported and imported again into a second project, builds
/// to the same counts, but for the parts its `roundtrip` lines name, which
/// must still fail (a line whose part now passes is removed). Every part
/// is tried before the test fails, and every mismatch is listed. Skipped (with a note) when the file hasn't been
/// fetched, unless `RYUCAD_REQUIRE_CORPUS` is set.
#[test]
#[cfg_attr(debug_assertions, ignore = "minutes in a debug build")]
fn pinned_assemblies_build_no_fewer_parts() {
    check_pinned(pinned("builds"));
}

/// The same for the `slow` lines (files whose import takes over half an
/// hour: the Voron 2.4 takes hours, most of it healing one threaded
/// insert's 48 copies), run by name:
/// `cargo test -p ryucad --release --test corpus -- --ignored slow_pinned`.
#[test]
#[ignore = "hours: run by name"]
fn slow_pinned_assemblies_build_no_fewer_parts() {
    check_pinned(pinned("slow"));
}

/// Every file's faults are gathered and the test fails once at the end,
/// listing them all: one file's mismatches mustn't keep the files after
/// it from being read (each takes from 40 minutes to hours).
fn check_pinned(files: Vec<(usize, String)>) {
    let require = std::env::var_os("RYUCAD_REQUIRE_CORPUS").is_some();
    let mut faults = Vec::new();
    for (at_least, file) in files {
        let path = fetched().join(&file);
        if !path.exists() {
            assert!(
                !require,
                "{} is missing: run scripts/fetch-corpus.sh",
                path.display()
            );
            eprintln!("skipped {file}: not fetched (scripts/fetch-corpus.sh)");
            continue;
        }
        let t = std::time::Instant::now();
        let dir = tempfile::tempdir().unwrap();
        ryucad::server::init(dir.path(), None).unwrap();
        let mut s = Session::open(dir.path()).unwrap();
        let answer = call(&mut s, "import", json!({"solid": true, "path": path})).unwrap();
        let built = built_parts(&mut s);
        let parts = answer["parts"].as_array().map_or(0, Vec::len);
        println!(
            "{file}: {} of {parts} parts and assemblies made build, in {:.0} s",
            built.len(),
            t.elapsed().as_secs_f64()
        );
        if built.len() < at_least {
            faults.push(format!(
                "{file}: {} parts build, pinned.txt records {at_least}",
                built.len()
            ));
        }
        if built.len() > at_least {
            println!("  more than pinned.txt's {at_least}: raise its count");
        }
        if file == SWITCHWIRE {
            faults.extend(mfg_cancels(&mut s));
            faults.extend(mfg_lines(&mut s, &built));
        }
        // Every part that builds, through STEP and back.
        let out = tempfile::tempdir().unwrap();
        let again = tempfile::tempdir().unwrap();
        ryucad::server::init(again.path(), None).unwrap();
        let mut b = Session::open(again.path()).unwrap();
        let counts = |s: &mut Session, part: &str| {
            let r = report(call(s, "rebuild", json!({"part": part})));
            r["parts"][0]["solids"]
                .as_array()
                .unwrap()
                .iter()
                .map(|sd| sd["counts"].clone())
                .collect::<Vec<_>>()
        };
        let known = known_round_trips(&file);
        let (mut new, mut passing, mut failing) = (Vec::new(), Vec::new(), 0);
        for part in &built {
            let step = out.path().join(format!("{part}.step"));
            let moved = call(&mut s, "export", json!({"part": part, "out": step})).and_then(|_| {
                call(
                    &mut b,
                    "import",
                    json!({"solid": true, "path": step, "part": part}),
                )
            });
            let (back, here) = match moved {
                Ok(_) => (counts(&mut b, part), counts(&mut s, part)),
                // A part that can't be written or read again doesn't come
                // back either.
                Err(e) => (vec![json!(e.code)], counts(&mut s, part)),
            };
            match (back == here, known.contains(part)) {
                (true, true) => passing.push(part.clone()),
                (false, false) => new.push(format!("{part}: {here:?} came back as {back:?}")),
                (false, true) => failing += 1,
                (true, false) => {}
            }
        }
        println!(
            "  {} parts exported and imported again, in {:.0} s in all; {failing} known not to \
             come back",
            built.len(),
            t.elapsed().as_secs_f64()
        );
        for n in &new {
            println!("  doesn't come back through STEP: {n}");
        }
        for p in &passing {
            println!("  comes back now; remove its roundtrip line: {p}");
        }
        faults.extend(
            new.into_iter()
                .map(|n| format!("{file}: doesn't come back: {n}")),
        );
        faults.extend(
            passing
                .into_iter()
                .map(|p| format!("{file}: {p} comes back now; remove its roundtrip line")),
        );
    }
    assert!(faults.is_empty(), "{faults:#?}");
}

/// The smallest pinned assembly, whose parts `mfg check` is held on.
const SWITCHWIRE: &str = "voron/Switchwire_Assembly_v1_STEP.step";

/// How many seconds its check may take: the job it runs in has little to
/// spare. `RYUCAD_MFG_CAP` is another, to write the whole table.
const MFG_CAP: u64 = 600;

/// The Switchwire's part whose check takes longest, and how soon after a
/// cancel it has to answer, seconds. It takes less than a second in the
/// check's own loops, whose unit test counts steps and not time; the
/// kernel's mesher finishes estimating its triangles first, a few seconds
/// on a busy machine (#2673).
const SLOWEST: &str = "toolhead-revo-voron-front";
const SOON: f64 = 10.0;

/// A cancel in the middle of the slowest part's check, early in it and late,
/// stops it at once and keeps nothing: the next one starts over.
fn mfg_cancels(s: &mut Session) -> Vec<String> {
    use ryu_session::job::Job;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let mut faults = Vec::new();
    for after in [1, 5, 15, 45] {
        let cancel = Arc::new(AtomicBool::new(false));
        s.set_job(Job::new("mfg", "corpus", "mfg.check", cancel.clone()));
        let clock = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(after));
            cancel.store(true, Ordering::SeqCst);
            std::time::Instant::now()
        });
        let ask = json!({"part": SLOWEST, "process": "cnc", "method": "milled"});
        let answer = call(s, "mfg.check", ask);
        let ended = std::time::Instant::now();
        let asked = clock.join().unwrap();
        s.set_job(Job::default());
        let cancelled = matches!(&answer, Err(e) if json!(e.code) == "cancelled");
        if !cancelled && ended < asked {
            println!("  mfg check {SLOWEST}: done before a cancel after {after} s");
            break;
        }
        let took = ended.saturating_duration_since(asked).as_secs_f64();
        println!("  mfg check {SLOWEST}: a cancel after {after} s answered in {took:.2} s");
        if (answer.is_err() && !cancelled) || took > SOON {
            faults.push(format!(
                "mfg check {SLOWEST}: a cancel after {after} s took {took:.2} s: {answer:?}"
            ));
        }
    }
    faults
}

/// `mfg check` on each of `parts` in order, until [`MFG_CAP`] is spent,
/// which stops the part being checked: each reached is held to its line of
/// `mfg-switchwire.txt`, and the rest are named. The faults come back.
static SCRATCH_CAP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(600);
fn peak() -> String {
    let s = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    s.lines().find(|l| l.starts_with("VmHWM")).unwrap_or("?").split_whitespace().skip(1).collect::<Vec<_>>().join(" ")
}
fn mfg_lines(s: &mut Session, parts: &[String]) -> Vec<String> {
    use ryu_session::job::Job;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, mpsc};
    let late = Arc::new(AtomicBool::new(false));
    let (done, ended) = mpsc::channel::<()>();
    let cap = SCRATCH_CAP.load(Ordering::SeqCst);
    let flag = late.clone();
    let clock = std::thread::spawn(move || {
        if ended
            .recv_timeout(std::time::Duration::from_secs(cap))
            .is_err()
        {
            flag.store(true, Ordering::SeqCst);
        }
    });
    let t = std::time::Instant::now();
    s.set_job(Job::new("mfg", "corpus", "mfg.check", late.clone()));
    let mut parts: Vec<String> = parts.to_vec();
    parts.sort();
    let mut lines = BTreeMap::new();
    let mut faults = Vec::new();
    let mut reached = parts.len();
    for (k, part) in parts.iter().enumerate() {
        let ask = json!({"part": part, "process": "cnc", "method": "milled"});
        let t1 = std::time::Instant::now();
        let answer = call(s, "mfg.check", ask);
        println!("PART {k} {part} took {:.2} s, {:.1} s so far, peak {}", t1.elapsed().as_secs_f64(), t.elapsed().as_secs_f64(), peak());
        if late.load(Ordering::SeqCst) {
            reached = k;
            break;
        }
        match answer {
            Ok(v) => _ = lines.insert(part.clone(), mfg::line(&v)),
            Err(e) if json!(e.code) == "check_failed" => {
                lines.insert(part.clone(), mfg::line(&e.details));
            }
            Err(e) => faults.push(format!("mfg check {part}: {e:?}")),
        }
    }
    s.set_job(Job::default());
    _ = done.send(());
    clock.join().unwrap();
    for p in &parts[reached..] {
        println!("  mfg check: {p}: not reached");
    }
    let table = corpus().join("mfg-switchwire.txt");
    let update = std::env::var_os("UPDATE_MANIFEST").is_some();
    faults.extend(mfg::hold(&table, &lines, &parts[reached..], update));
    if reached == 0 {
        faults.push("mfg check reached no part".into());
    }
    println!(
        "  mfg check reached {reached} of {} parts in {:.0} s",
        parts.len(),
        t.elapsed().as_secs_f64()
    );
    faults
}

/// [`mfg_lines`] alone, without the assembly's trip through STEP: what
/// writes its table.
#[test]
#[ignore = "scratch"]
fn the_switchwires_parts_are_judged_all_of_them() {
    SCRATCH_CAP.store(6000, std::sync::atomic::Ordering::SeqCst);
    the_switchwires_parts_are_judged_as_recorded();
    SCRATCH_CAP.store(600, std::sync::atomic::Ordering::SeqCst);
}

#[test]
#[ignore = "run by name, after the fetch"]
fn the_switchwires_parts_are_judged_as_recorded() {
    let path = fetched().join(SWITCHWIRE);
    assert!(path.exists(), "run scripts/fetch-corpus.sh");
    let dir = tempfile::tempdir().unwrap();
    ryucad::server::init(dir.path(), None).unwrap();
    let mut s = Session::open(dir.path()).unwrap();
    call(&mut s, "import", json!({"solid": true, "path": path})).unwrap();
    let built = built_parts(&mut s);
    let mut faults = mfg_cancels(&mut s);
    faults.extend(mfg_lines(&mut s, &built));
    println!("{} lines not as recorded", faults.len());
}

/// Every file under `root`, by its path relative to it, with its bytes.
fn files(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut todo = vec![root.to_path_buf()];
    while let Some(dir) = todo.pop() {
        for e in std::fs::read_dir(&dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                todo.push(p);
            } else {
                let rel = p.strip_prefix(root).unwrap().to_path_buf();
                out.insert(rel, std::fs::read(&p).unwrap());
            }
        }
    }
    out
}

/// Each committed project is what its script makes with this build's CLI,
/// file for file: the corpus can be made again as the CLI changes, and a
/// change that alters what the CLI writes shows here. Needs Python 3
/// (skipped with a note without it, unless `RYUCAD_REQUIRE_PYTHON` is set).
#[test]
#[cfg_attr(debug_assertions, ignore = "minutes in a debug build")]
fn the_scripts_make_the_committed_projects() {
    let python = std::process::Command::new("python3")
        .arg("--version")
        .output();
    if python.is_err() {
        assert!(
            std::env::var_os("RYUCAD_REQUIRE_PYTHON").is_none(),
            "no python3"
        );
        eprintln!("skipped: no python3");
        return;
    }
    let exe = assert_cmd::cargo::cargo_bin("ryucad");
    for name in PROJECTS {
        let out = tempfile::tempdir().unwrap();
        let made = out.path().join(name);
        let script = corpus().join(format!("{}.py", name.replace('-', "_")));
        let run = std::process::Command::new("python3")
            .args(["-I", "-B"])
            .arg(&script)
            .arg(&exe)
            .arg(&made)
            // No repository above the test's folder is found (#1004).
            .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
            .output()
            .unwrap();
        assert!(
            run.status.success(),
            "{name}: {}",
            String::from_utf8_lossy(&run.stderr)
        );
        let (want, got) = (files(&corpus().join(name)), files(&made));
        assert_eq!(
            want.keys().collect::<Vec<_>>(),
            got.keys().collect::<Vec<_>>(),
            "{name}'s files"
        );
        for (path, bytes) in &want {
            assert!(got[path] == *bytes, "{name}/{}", path.display());
        }
    }
}

/// ryumfg's seeded faults (0.A): every part and feature the truth file
/// names is in the project and every part is named, twins carry the same
/// checks of the same features in the same order, and only a `-bad` part
/// has faults, in every row but its decoys (those without a value).
#[test]
fn the_seeded_faults_name_what_the_project_has() {
    let text = std::fs::read_to_string(corpus().join("mfg-parts.truth.json")).unwrap();
    let truth: Value = serde_json::from_str(&text).unwrap();
    let parts = truth["parts"].as_object().unwrap();
    let root = corpus().join("mfg-parts/parts");
    let folders: std::collections::BTreeSet<String> = std::fs::read_dir(&root)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(folders, parts.keys().cloned().collect());
    let checks = |part: &str| -> Vec<Value> {
        let rows = parts[part].as_array().unwrap().iter();
        rows.map(|r| json!([r["check"], r["feature"], r["unit"]]))
            .collect()
    };
    for (part, rows) in parts {
        let stem = part
            .strip_suffix("-bad")
            .or_else(|| part.strip_suffix("-good"))
            .unwrap();
        let bad = part.ends_with("-bad");
        let twin = format!("{stem}-{}", if bad { "good" } else { "bad" });
        assert_eq!(checks(part), checks(&twin), "{part}");
        for r in rows.as_array().unwrap() {
            let feature = r["feature"].as_str().unwrap();
            let file = root.join(format!("{part}/features/{feature}.json"));
            assert!(file.is_file(), "{part} has no feature {feature}");
            assert_eq!(
                r["fault"],
                json!(bad && !r["value"].is_null()),
                "{part}: {r}"
            );
        }
    }
}

/// The truth's rows a rule judges so far, and the finding each one is:
/// its code, and the measurement (over another, for a ratio).
fn judged(row: &Value) -> Option<(&str, String, Option<&str>)> {
    let what = |r: &Value| format!("{}_m", r["what"].as_str().unwrap());
    Some(match row["check"].as_str()? {
        "drill_diameter" => ("mfg_drill_diameter", "diameter_m".into(), None),
        "hole_depth_ratio" => ("mfg_hole_depth", "depth_m".into(), Some("diameter_m")),
        "thread_depth" => ("mfg_thread_depth", what(row), None),
        "inner_corner_radius" => ("mfg_inner_corner_radius", "radius_m".into(), None),
        "slot_width" => ("mfg_slot_width", "width_m".into(), None),
        _ => return None,
    })
}

/// ryumfg's rules (1.A) against the seeded parts: each fault the truth
/// has a rule for is found at its value, nothing else is, and a `-good`
/// part has none. A new rule adds its checks to [`judged`].
#[test]
fn the_seeded_faults_are_found_at_their_values_and_no_others() {
    let text = std::fs::read_to_string(corpus().join("mfg-parts.truth.json")).unwrap();
    let truth: Value = serde_json::from_str(&text).unwrap();
    let mut s = Session::open(&corpus().join("mfg-parts")).unwrap();
    let mut found = 0;
    for (part, rows) in truth["parts"].as_object().unwrap() {
        let process = match part.split('-').next().unwrap() {
            "sheet" => "sheet_metal",
            "print" => "print",
            _ => "cnc",
        };
        let v = call(
            &mut s,
            "mfg.check",
            match process {
                "cnc" => json!({"part": part, "process": process, "method": "milled"}),
                _ => json!({"part": part, "process": process}),
            },
        );
        // A corner no tool can make is an error: the report is its details.
        let v = v.unwrap_or_else(|e| e.details);
        let mut faults: Vec<&Value> = v["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["verdict"] == "fault")
            .collect();
        for r in rows.as_array().unwrap() {
            let Some((code, key, over)) = judged(r).filter(|_| process == "cnc") else {
                continue;
            };
            // A place's features take in what it lies against, so a rounded
            // corner names its pocket and its fillet.
            let is = |f: &&Value| {
                let of = f["features"].as_array().unwrap();
                f["code"] == code && of.contains(&r["feature"]) && f["measured"].get(&key).is_some()
            };
            let (own, rest): (Vec<&Value>, Vec<&Value>) = faults.into_iter().partition(is);
            faults = rest;
            assert_eq!(!own.is_empty(), r["fault"] == true, "{part}: {r}: {v}");
            for f in &own {
                let m = &f["measured"];
                let mm = |k: &str| m[k].as_f64().unwrap() * 1e3;
                // A ratio's value is its depth over its diameter.
                let want = r["value"].as_f64().unwrap() * over.map_or(1.0, mm);
                assert!((mm(&key) - want).abs() < 1e-4, "{part}: {r}: {m}");
                assert!(m.get(key.replace("_m", "_bounds_m")).is_none(), "{m}");
            }
            found += usize::from(!own.is_empty());
        }
        assert!(faults.is_empty(), "{part}: {faults:?}");
        let sure = process != "cnc" || v["cannot_say"] == 0;
        assert!(sure, "{part}: {v}");
    }
    assert_eq!(found, 6 + 1 + 3 + 4 + 5);
}

/// The rules' answers for each place of `part`, clear ones too, against
/// `profile`: where it is, how wide or round, and its verdict.
fn places(
    s: &mut Session,
    part: &str,
    rule: &str,
    profile: &str,
) -> Vec<(f64, [f64; 3], ryumfg::Verdict)> {
    let profile = ryucad::mfg::profile::resolve(profile).unwrap();
    let limits = ryucad::mfg::request::limits(&profile, "cnc", rule);
    let slot = (rule == "slot_width").then(|| ryumfg::widest_slot(&limits).unwrap());
    let part = ryucad::doc::id::Id::parse(part, "part").unwrap();
    let facts = ryucad::mfg::facts::measure(s, &part, slot).unwrap();
    let r = ryumfg::rules("cnc")
        .iter()
        .find(|r| r.name == rule)
        .unwrap();
    (r.run)(&facts, &limits)
        .raws
        .iter()
        .map(|r| {
            let size = r.measured.first().map_or(f64::NAN, |m| m.1.lo());
            (size, r.at.unwrap_or([f64::NAN; 3]), r.verdict)
        })
        .collect()
}

/// Every seeded part through STEP: each corner and each slot is still
/// there, and what was clear is no fault, nor a fault clear.
#[test]
fn the_seeded_parts_through_step_get_no_contrary_verdict() {
    use ryumfg::Verdict::CannotSay;
    let mut s = Session::open(&corpus().join("mfg-parts")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    ryucad::server::init(dir.path(), None).unwrap();
    let mut back = Session::open(dir.path()).unwrap();
    let parts: Vec<String> = s.project().parts.keys().map(|p| p.to_string()).collect();
    let (mut seen, mut lost) = (0, 0);
    for part in &parts {
        let file = dir.path().join(format!("{part}.step"));
        call(&mut s, "export", json!({"part": part, "out": file})).unwrap();
        let ask = json!({"path": file, "part": part, "solid": true});
        call(&mut back, "import", ask).unwrap();
        for rule in ["inner_corner_radius", "slot_width"] {
            for profile in ["generic", "jlccnc"] {
                let was = places(&mut s, part, rule, profile);
                let mut now = places(&mut back, part, rule, profile);
                assert_eq!(was.len(), now.len(), "{part} {rule}: {was:?} {now:?}");
                for (size, at, verdict) in was {
                    let off = |n: &(f64, [f64; 3], _)| {
                        (0..3).map(|k| (n.1[k] - at[k]).abs()).fold(0.0, f64::max)
                    };
                    // Sides that run alongside are as near anywhere along
                    // them, so a slot is told by its width.
                    let same = |n: &(f64, [f64; 3], _)| {
                        (n.0 - size).abs() < 1e-7 && (rule == "slot_width" || off(n) < 1e-6)
                    };
                    let k = now.iter().position(same);
                    let k = k.unwrap_or_else(|| panic!("{part} {rule}: {size} at {at:?}: {now:?}"));
                    let is = now.remove(k).2;
                    assert!(is == verdict || is == CannotSay, "{part} {rule} at {at:?}");
                    seen += 1;
                    lost += usize::from(is != verdict);
                }
            }
        }
    }
    println!("{seen} answers, {lost} can't be said after STEP");
    assert!(seen > 40, "{seen}");
}

/// The gearbox housing is sharp in every corner of its cavity, and a
/// turned part is held to no slot.
#[test]
fn a_real_housings_sharp_corners_are_found() {
    let ask = |part: &str, method: &str| json!({"part": part, "process": "cnc", "method": method});
    let mut s = Session::open(&corpus().join("gearbox")).unwrap();
    let v = call(&mut s, "mfg.check", ask("housing", "milled")).unwrap_or_else(|e| e.details);
    let found = v["findings"].as_array().unwrap();
    let sharp = found
        .iter()
        .filter(|f| f["code"] == "mfg_inner_corner_radius");
    let sharp: Vec<_> = sharp.filter(|f| f["measured"]["radius_m"] == 0.0).collect();
    assert!(!sharp.is_empty(), "{v}");
    let mut s = Session::open(&corpus().join("radial-engine")).unwrap();
    let v = call(&mut s, "mfg.check", ask("cyl-1", "turned")).unwrap();
    let rows = v["rules"].as_array().unwrap();
    let slot = rows.iter().find(|r| r["rule"] == "slot_width").unwrap();
    assert_eq!(slot["verdict"], "not_applicable");
}

/// The same parts through STEP, where no hole says what made it: what was
/// clear isn't a fault, and what was a fault isn't clear.
#[test]
fn a_verdict_never_turns_over_through_step() {
    let mut s = Session::open(&corpus().join("mfg-parts")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    ryucad::server::init(dir.path(), None).unwrap();
    let mut back = Session::open(dir.path()).unwrap();
    for part in ["block-bad", "block-good", "holes-bad", "holes-good"] {
        let file = dir.path().join(format!("{part}.step"));
        call(&mut s, "export", json!({"part": part, "out": file})).unwrap();
        call(
            &mut back,
            "import",
            json!({"path": file, "part": part, "solid": true}),
        )
        .unwrap();
        let ask = json!({"part": part, "process": "cnc"});
        let (a, b) = (
            call(&mut s, "mfg.check", ask.clone()).unwrap(),
            call(&mut back, "mfg.check", ask).unwrap(),
        );
        for rule in ["hole_depth", "drill_diameter"] {
            let row = |v: &Value| {
                let rows = v["rules"].as_array().unwrap();
                rows.iter().find(|r| r["rule"] == rule).unwrap().clone()
            };
            let (a, b) = (row(&a), row(&b));
            let turned = [&a["verdict"], &b["verdict"]];
            assert!(
                turned != ["clear", "fault"] && turned != ["fault", "clear"],
                "{part} {rule}: {turned:?}"
            );
            assert_eq!(a["judged"], b["judged"], "{part} {rule}");
        }
    }
}

/// Every committed project's feature files, written by older builds, write
/// back byte for byte: a file without inserts or deletes keeps its format
/// and its bytes (ryucad 25).
#[test]
fn every_committed_feature_file_writes_back_byte_for_byte() {
    let mut seen = 0;
    for e in std::fs::read_dir(corpus()).unwrap().flatten() {
        let root = e.path();
        if !root.join("ryucad.json").is_file() {
            continue;
        }
        let project = ryucad::doc::project::Project::load(&root).unwrap();
        for (p, part) in &project.parts {
            for (f, feature) in &part.features {
                let Ok(feature) = feature else { continue };
                let path = root.join(format!("parts/{p}/features/{f}.json"));
                let bytes = std::fs::read(&path).unwrap();
                let out = canonical::to_string(&feature.to_json());
                let bytes = bytes.strip_suffix(b"\n").unwrap_or(&bytes);
                let out = out.strip_suffix('\n').unwrap_or(&out);
                assert_eq!(out.as_bytes(), bytes, "{}", path.display());
                seen += 1;
            }
        }
    }
    assert!(seen > 0);
}

/// What `delete_blend --below 2mm` makes of each solid of the STEP file at
/// `path`, imported into a project of its own under edit budget `budget`
/// (the default when `None`): per solid with blends below 2 mm, its
/// solid, faces before, and the outcome (`Ok((faces after, spent))`, or
/// the refusal's code and reason), with the seconds the delete took; or
/// the import's refusal. `named` gives the import's part and the delete's feature their IDs
/// (else the import's own, and `defeature<k>`): the kernel's operation
/// keys follow them, so a delete may build under one name and not another.
#[allow(clippy::type_complexity)]
fn defeature(
    path: &Path,
    budget: Option<u64>,
    named: Option<(&str, &str)>,
) -> Result<Vec<(String, usize, Result<(usize, u64), String>, f64)>, String> {
    use ryucad::doc::id::Id;
    let dir = tempfile::tempdir().unwrap();
    ryucad::server::init(dir.path(), None).unwrap();
    let mut s = Session::open(dir.path()).unwrap();
    if let Some(b) = budget {
        s.set_edit_budget(b);
    }
    let mut import = json!({"path": path, "solid": true});
    if let Some((part, _)) = named {
        import["part"] = json!(part);
    }
    let v = call(&mut s, "import", import).map_err(|e| format!("{:?}", e.code))?;
    let mut out = Vec::new();
    for part in v["parts"].as_array().unwrap() {
        if part["kind"] != "part" {
            continue;
        }
        let pid = part["part"].as_str().unwrap().to_owned();
        let p = Id::parse(&pid, "part").unwrap();
        let bodies = call(&mut s, "inspect", json!({"part": pid})).unwrap()["bodies"].clone();
        for (k, b) in bodies.as_array().into_iter().flatten().enumerate() {
            let solid = b["solid"].as_str().unwrap().to_owned();
            let listed = call(
                &mut s,
                "blends.get",
                json!({"part": pid, "solid": solid, "below": "2 mm"}),
            );
            if listed.map_or(true, |l| l["blends"].as_array().is_none_or(Vec::is_empty)) {
                continue;
            }
            let faces = |s: &mut Session, upto: &str| {
                let r = s.rebuilt(&p).unwrap();
                let (_, o) = r.features.iter().find(|(i, _)| i.as_str() == upto).unwrap();
                o.as_ref().ok().map(|o| {
                    o.solids()
                        .iter()
                        .find(|(i, _)| i.as_str() == solid)
                        .map_or(0, |(_, b)| b.body.faces().count())
                })
            };
            let before = b["counts"]["faces"].as_u64().unwrap_or(0) as usize;
            let id = named.map_or_else(|| format!("defeature{k}"), |(_, f)| f.to_owned());
            call(
                &mut s,
                "feature.add",
                json!({"part": pid, "type": "delete_blend",
                    "id": id, "target": solid, "below": "2 mm"}),
            )
            .unwrap();
            let t = std::time::Instant::now();
            let r = s.rebuilt(&p).unwrap();
            let secs = t.elapsed().as_secs_f64();
            let (_, o) = r.features.iter().find(|(i, _)| i.as_str() == id).unwrap();
            let outcome = match o {
                Ok(o) => {
                    for (_, b) in o.solids() {
                        assert!(ryukei::check::check(&b.body).is_empty(), "{path:?} {solid}");
                    }
                    let spent = match o {
                        ryucad::rebuild::Output::Solids(m) => m
                            .report
                            .as_ref()
                            .and_then(|r| r["spent"].as_u64())
                            .unwrap_or(0),
                        _ => 0,
                    };
                    Ok(spent)
                }
                Err(e) => Err(match e.details["reason"].as_str() {
                    Some(r) => format!("{:?} {r}", e.code),
                    None => format!("{:?} spent {}", e.code, e.details["spent"]),
                }),
            };
            let outcome = outcome.map(|spent| (faces(&mut s, &id).unwrap_or(0), spent));
            out.push((format!("{pid}/{solid}"), before, outcome, secs));
        }
    }
    Ok(out)
}

/// #1251: CTC 02 with PMI's (#295) three blends below 2 mm, which ryukei
/// 24.D deletes as one operation, delete under the default `edit.budget`
/// (as the issue's repro names them: part `ctc02`, feature `flat`),
/// 487 faces to 484, spending no more than `tweak::LARGEST_EDIT` (it set
/// it at 30,297,917 units until ryukei 25.D; under the `1 << 24` default of
/// before it halted at 20,534,653; since 25.B it spends 564,241). Under
/// either part ID it builds since 25.C (#1255). Skipped
/// (with a note) when the pinned corpus hasn't been fetched, unless
/// `RYUCAD_REQUIRE_CORPUS` is set.
#[test]
#[cfg_attr(debug_assertions, ignore = "release only: a minute in a release build")]
fn ctc_02_with_pmis_blends_delete_under_the_default_budget() {
    let file = "NIST-PMI-STEP-Files/AP203 with PMI/nist_ctc_02_asme1_ap203.stp";
    let path = fetched().join(file);
    if !path.exists() {
        assert!(
            std::env::var_os("RYUCAD_REQUIRE_CORPUS").is_none(),
            "{} is missing: run scripts/fetch-corpus.sh",
            path.display()
        );
        eprintln!("skipped {file}: not fetched (scripts/fetch-corpus.sh)");
        return;
    }
    let made = defeature(&path, None, Some(("ctc02", "flat"))).unwrap();
    println!("{made:?}");
    let [(solid, before, outcome, _)] = made.as_slice() else {
        panic!("one solid with blends below 2 mm: {made:?}");
    };
    let (after, spent) = outcome.as_ref().unwrap_or_else(|e| panic!("{solid}: {e}"));
    assert_eq!((*before, *after), (487, 484), "{solid}");
    assert!(
        *spent > 0 && *spent <= ryucad::tweak::LARGEST_EDIT,
        "{solid}: spent {spent}, LARGEST_EDIT {}",
        ryucad::tweak::LARGEST_EDIT
    );
}

/// Each NIST file, committed (ryustep's `tests/corpus`) and pinned (after
/// `scripts/fetch-corpus.sh`), each solid's `delete_blend --below 2mm`,
/// under `RYUCAD_EDIT_BUDGET` units or the default: prints each outcome,
/// its spent units and seconds, for measuring the default budget (#1251).
/// Run by name:
/// `cargo test -p ryucad --release --test corpus -- --ignored nist_blend_deletes --nocapture`.
#[test]
#[ignore = "an hour or more: run by name"]
fn nist_blend_deletes_under_a_budget() {
    let budget = std::env::var("RYUCAD_EDIT_BUDGET")
        .ok()
        .map(|b| b.parse::<u64>().unwrap());
    let only = std::env::var("RYUCAD_PINNED").unwrap_or_default();
    let committed = Path::new(env!("CARGO_MANIFEST_DIR")).join("../ryustep/tests/corpus");
    let mut files: Vec<PathBuf> = std::fs::read_dir(&committed)
        .unwrap()
        .filter_map(|e| Some(e.ok()?.path()))
        .collect();
    let pinned = fetched().join("NIST-PMI-STEP-Files");
    for dir in [
        pinned.clone(),
        pinned.join("AP203 geometry only"),
        pinned.join("AP203 with PMI"),
    ] {
        files.extend(
            std::fs::read_dir(dir)
                .into_iter()
                .flatten()
                .filter_map(|e| Some(e.ok()?.path())),
        );
    }
    files.retain(|p| {
        p.extension().is_some_and(|e| e == "stp") && p.to_string_lossy().contains(only.as_str())
    });
    files.sort();
    println!("budget {budget:?}");
    for f in files {
        let made = match defeature(&f, budget, None) {
            Ok(made) => made,
            Err(e) => {
                println!("{} not imported: {e}", f.display());
                continue;
            }
        };
        for (solid, before, outcome, secs) in made {
            let what = match outcome {
                Ok((after, spent)) => format!("built {before} -> {after} faces, spent {spent}"),
                Err(e) => format!("refused {e}"),
            };
            println!("{} {solid}: {what}, {secs:.1} s", f.display());
        }
    }
}

/// The enclosure round's envelope (ryueda 9.D,
/// `crates/ryueda/tests/data/envelope/enclosure.envelope.json`, the file
/// the round wrote from a copy of the committed `enclosure`) is what the
/// committed project writes now, by its own recipe. And the blank is the
/// envelope golden's plate, so the two describe one shape: alike but for
/// their sources and IDs (which hash the part's name, `blank` or `plate`).
#[test]
fn the_enclosures_envelope_is_current() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("enclosure");
    copy(&corpus().join("enclosure"), &root);
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../ryueda/tests/data/envelope");
    let envelope = data.join("enclosure.envelope.json");
    let mut s = Session::open(&root).unwrap();
    let v = call(&mut s, "envelope", json!({"check": envelope})).unwrap();
    assert_eq!(v["current"], true, "{v}");
    fn shape(p: &Path) -> Value {
        fn strip(v: &mut Value) {
            match v {
                Value::Object(m) => {
                    m.remove("id");
                    m.values_mut().for_each(strip);
                }
                Value::Array(a) => a.iter_mut().for_each(strip),
                _ => {}
            }
        }
        let d = ryu_mcad::envelope::read(&std::fs::read(p).unwrap()).unwrap();
        let mut v = serde_json::to_value(&d).unwrap();
        v.as_object_mut().unwrap().remove("source");
        strip(&mut v);
        if let Some(c) = v.get_mut("circles").and_then(Value::as_array_mut) {
            c.sort_by_key(|x| x.to_string());
        }
        v
    }
    assert_eq!(
        shape(&envelope),
        shape(&data.join("plate.envelope.json")),
        "the blank isn't the plate"
    );
}
