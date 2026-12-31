//! Design 192's measurements at scale, over the benchmark project
//! (`ryucad::bench::scale`): 10,000 parts placing 100,000 occurrences,
//! generated afresh in a temporary folder (the race bodies' STEP file is
//! kept in the target folder after the first run). Through a real daemon,
//! as an agent or the app would ask: a cold rebuild of the root over an
//! empty disk cache, a daemon over the warm cache, a request that builds
//! nothing, one feature edited until `model.changed` reaches a
//! subscriber, the window's open (the root's report and every body's
//! display mesh), interference from
//! nothing and after one move, and the daemon's peak memory. Each prints
//! its number and the machine.
//!
//! Design 192's bars, as plan 7.D recorded them: a daemon over the warm
//! cache answers the root's `rebuild` within 10 s; a request that builds
//! nothing (`feature.list` of one part, on a connection already open)
//! within 20 ms; one feature edited reaches a subscriber within 300 ms
//! (the median of three edits); the first of them, right after a warm
//! daemon's rebuild of the root and with a new subscriber, within 300 ms
//! too (design 312); interference from nothing within 120 s,
//! after one move within 1 s; and the daemon's peak memory
//! stays within `session.max_memory` and 15% (4,710 MiB at 4 GiB; measured
//! on Linux only), and with the window open within that, a quarter of the
//! budget and 256 MiB (5,990 MiB). After those, the root's `mass` within
//! 180 s, then again within 1 s (#2422), and its `inspect` again within
//! 3 s (#2420), each the slowest of its repeats. The cold rebuild is
//! recorded, not barred. With `RYUCAD_BARS=1` they are asserted as they
//! are; otherwise ten times looser, which still catches
//! a cost that grows out of hand. Every bar is judged after the run, so
//! one that fails doesn't hide the others.
//!
//! Ignored, since it takes many minutes:
//!
//! ```text
//! RYUCAD_BARS=1 cargo test -p ryucad --features bench --release --test scale_bar -- --ignored --nocapture
//! ```
//!
//! `RYUCAD_SCALE_PARTS` makes a smaller project of the same shape (CI's is
//! 1,000 parts).

mod bar_project;

use bar_project::machine;
use ryucad::bench::scale::{Spec, race_file, write};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn spec() -> Spec {
    match std::env::var("RYUCAD_SCALE_PARTS") {
        Ok(n) => Spec::parts(n.parse().expect("a number of parts")),
        Err(_) => Spec::full(),
    }
}

/// The race file, kept in the target folder after the first run.
fn race(n: usize) -> Vec<u8> {
    let kept = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("scale-race-{n}.step"));
    if let Ok(b) = std::fs::read(&kept) {
        return b;
    }
    let b = race_file(n);
    std::fs::write(&kept, &b).unwrap();
    b
}

struct Run {
    dir: PathBuf,
    root: PathBuf,
}

impl Run {
    fn cmd(&self, args: &[&str]) -> std::process::Command {
        let mut c = std::process::Command::new(ryucad_exe());
        c.current_dir(&self.root)
            .args(args)
            .env("RYUCAD_RUNTIME_DIR", self.dir.join("run"))
            .env("RYUCAD_CONFIG_DIR", self.dir.join("config"))
            .env("RYUCAD_CACHE_DIR", self.dir.join("cache"))
            .env("RYUCAD_IDLE_TIMEOUT", "3600");
        c
    }

    /// Runs the CLI: how long it took, and its answer.
    fn ryucad(&self, args: &[&str]) -> (f64, Value) {
        let t = Instant::now();
        let out = self.cmd(args).output().unwrap();
        let v: Value = serde_json::from_slice(&out.stdout)
            .unwrap_or_else(|_| panic!("{args:?}: {}", String::from_utf8_lossy(&out.stderr)));
        (t.elapsed().as_secs_f64(), v)
    }

    fn ok(&self, args: &[&str]) -> (f64, Value) {
        let (t, v) = self.ryucad(args);
        assert_eq!(v["ok"], true, "{args:?}: {v}");
        (t, v)
    }

    /// The daemon's peak resident memory, in MiB (Linux; 0 elsewhere).
    fn peak_mib(&self) -> f64 {
        let (_, v) = self.ok(&["daemon", "status"]);
        let pid = v["result"]["pid"].as_u64().unwrap();
        std::fs::read_to_string(format!("/proc/{pid}/status"))
            .ok()
            .and_then(|s| {
                let l = s.lines().find(|l| l.starts_with("VmHWM:"))?;
                l.split_whitespace().nth(1)?.parse::<f64>().ok()
            })
            .map_or(0.0, |kb| kb / 1024.0)
    }

    /// The best of five of `args`, in milliseconds.
    fn best_ms(&self, args: &[&str]) -> f64 {
        (0..5)
            .map(|_| self.ok(args).0 * 1e3)
            .fold(f64::INFINITY, f64::min)
    }
}

/// How far past `session.max_memory` the daemon's peak may go (#236): a
/// request's working memory and the allocator's overhead over what it
/// holds, which the budget can't count.
const PEAK_OVER: f64 = 1.15;

/// What the window's open costs as it asks since plan 7.A: `part.list`,
/// the report of the root it shows (every occurrence), then each body's
/// coarse display mesh (the view draws more than the app's
/// `COARSE_FIRST`), compact, 256 bodies to a request, one request after
/// another on one connection. Returns the seconds until the report, until
/// every mesh, how many bodies and how many bytes.
fn window_open(root: &Path) -> (f64, f64, usize, usize) {
    use ryucad::proto::{Request, Transfer};
    let mut conn = ryucad::client::Daemon::at(&ryucad_exe())
        .unwrap()
        .connect(root)
        .unwrap();
    let t = Instant::now();
    conn.call(&Request::PartList {}).unwrap().unwrap();
    let req = Request::Rebuild {
        part: Some("root".into()),
        rev: None,
    };
    let report = conn.call(&req).unwrap().unwrap();
    let shown = t.elapsed().as_secs_f64();
    // One occurrence of each body, as the window asks.
    let mut bodies = std::collections::BTreeMap::new();
    for o in report["parts"][0]["occurrences"].as_array().unwrap() {
        for s in o["solids"].as_array().unwrap() {
            let path = o["path"].as_str().unwrap().to_owned();
            bodies
                .entry(s["hash"].as_str().unwrap().to_owned())
                .or_insert(path);
        }
    }
    let paths: Vec<String> = bodies.values().cloned().collect();
    let mut bytes = 0;
    for batch in paths.chunks(256) {
        let req = Request::MeshGet {
            part: "root".into(),
            feature: None,
            features: batch.to_vec(),
            quality: Some("coarse".into()),
            transfer: Some(Transfer::Compact),
            rev: None,
            flat: None,
            before: None,
        };
        bytes += conn
            .call_answer(&req)
            .unwrap()
            .unwrap()
            .binary
            .unwrap()
            .len();
    }
    (shown, t.elapsed().as_secs_f64(), bodies.len(), bytes)
}

/// How much slack the bars get: none where they are being recorded
/// (`RYUCAD_BARS` set), else ten times.
fn slack() -> f64 {
    if std::env::var_os("RYUCAD_BARS").is_some() {
        1.0
    } else {
        10.0
    }
}

/// Design 192's bars as they were measured: each a name, the value, the
/// bar and its unit, judged together at the end.
#[derive(Default)]
struct Bars(Vec<(&'static str, f64, f64, &'static str)>);

impl Bars {
    fn judge(&mut self, what: &'static str, value: f64, bar: f64, unit: &'static str) {
        self.0.push((what, value, bar * slack(), unit));
    }

    fn assert(&self) {
        let failed: Vec<String> = self
            .0
            .iter()
            .filter(|(_, v, bar, _)| v > bar)
            .map(|(what, v, bar, unit)| format!("{what}: {v:.1} {unit}, bar {bar:.1} {unit}"))
            .collect();
        for (what, v, bar, unit) in &self.0 {
            let mark = if v > bar { "MISSED" } else { "met" };
            println!("  bar {mark}: {what} {v:.1} {unit} (bar {bar:.1} {unit})");
        }
        assert!(failed.is_empty(), "bars missed: {failed:?}");
    }
}

/// The root weighed and inspected, then again (#2422): an answer the
/// daemon keeps every body's share of rebuilds no part. With a part whose
/// dome is a small piece of a large ball, which the first `mass` meshes
/// finely (#2436). After the peak memory's bars: weighing the race bodies
/// is the kernel's own work.
fn weighed(run: &Run, bars: &mut Bars) {
    let ops = [
        serde_json::json!({"method": "part.create", "params": {"part": "dome"}}),
        serde_json::json!({"method": "feature.add", "params": {"part": "dome", "type": "box",
            "id": "block", "params": {"x": 100, "y": 80, "z": 20}}}),
        serde_json::json!({"method": "feature.add", "params": {"part": "dome", "type": "sphere",
            "id": "ball", "params": {"radius": 5000}, "placement": {"origin": [50, 40, -4998]}}}),
        serde_json::json!({"method": "feature.add", "params": {"part": "dome", "type": "boolean",
            "id": "cap", "op": "intersect", "target": "block", "tools": ["ball"]}}),
        serde_json::json!({"method": "feature.add", "params": {"part": "root", "type": "instance",
            "id": "dome", "of": "dome", "placement": {"origin": [0, 0, -1000]}}}),
    ];
    let file = run.dir.join("weighed.json");
    std::fs::write(&file, serde_json::to_vec(&ops).unwrap()).unwrap();
    run.ok(&["batch", file.to_str().unwrap()]);
    run.ok(&["rebuild", "root"]);
    let (dome, _) = run.ok(&["mass", "dome"]);
    // A refusal is a missed bar, so the others are still judged.
    let weigh = || {
        let (t, v) = run.ryucad(&["mass", "root"]);
        if v["ok"] == true {
            return (t, v);
        }
        say(&format!("the root refused after {t:.1} s: {}", v["error"]));
        (f64::INFINITY, v)
    };
    let (first, v) = weigh();
    let again: Vec<f64> = (0..3).map(|_| weigh().0).collect();
    say(&format!(
        "a domed part weighed: {dome:.2} s; the root weighed ({} solids): {first:.1} s, then \
         again in {again:.2?} s (peak {:.0} MiB)",
        v["result"]["solids"],
        run.peak_mib()
    ));
    bars.judge("the root weighed", first, 180.0, "s");
    let worst = again.iter().copied().fold(0.0, f64::max);
    bars.judge("the root weighed again", worst, 1.0, "s");
    // What the root places, summed up, then again (#2420).
    let asked: Vec<f64> = (0..3).map(|_| run.ok(&["inspect", "root"]).0).collect();
    say(&format!(
        "the root inspected: {asked:.2?} s (peak {:.0} MiB)",
        run.peak_mib()
    ));
    let worst = asked[1..].iter().copied().fold(0.0, f64::max);
    bars.judge("the root inspected again", worst, 3.0, "s");
}

/// The best of five `req`s on one connection already open, in
/// milliseconds: what an agent's or the window's request costs, without a
/// CLI process starting and connecting.
fn held_ms(root: &Path, req: &ryucad::proto::Request) -> f64 {
    let mut conn = ryucad::client::Daemon::at(&ryucad_exe())
        .unwrap()
        .connect(root)
        .unwrap();
    (0..5)
        .map(|_| {
            let t = Instant::now();
            conn.call(req).unwrap().unwrap();
            t.elapsed().as_secs_f64() * 1e3
        })
        .fold(f64::INFINITY, f64::min)
}

/// Design 192's request that builds nothing: one part's feature list. Its
/// bar is the daemon's cost per request, "a request that builds nothing",
/// whatever the project's size (issue #25); `part.list` answers every one
/// of 10,222 parts (about 1.5 MB of JSON), so it measures the answer's
/// size, and is recorded beside it, not barred.
fn nothing(spec: &ryucad::bench::scale::Spec) -> ryucad::proto::Request {
    ryucad::proto::Request::FeatureList {
        part: ryucad::bench::scale::part_id(spec, 0, 1),
    }
}

fn ryucad_exe() -> PathBuf {
    assert_cmd::cargo::cargo_bin("ryucad")
}

/// Prints a measurement as soon as it is taken: a run may be cut short.
fn say(what: &str) {
    use std::io::Write;
    println!("  {what}");
    let _ = std::io::stdout().flush();
}

/// SCRATCH (ryucad 60.A, Task 1): `part.list` with and without `uses`.
#[test]
#[ignore = "a measurement: run by name"]
fn part_list_with_uses() {
    let spec = spec();
    let race = race(spec.imports());
    let dir = tempfile::tempdir().unwrap();
    let run = Run {
        dir: dir.path().to_path_buf(),
        root: dir.path().join("p"),
    };
    // SAFETY: the one test this run names, so no other thread reads the
    // environment.
    unsafe {
        std::env::set_var("RYUCAD_RUNTIME_DIR", run.dir.join("run"));
        std::env::set_var("RYUCAD_CONFIG_DIR", run.dir.join("config"));
        std::env::set_var("RYUCAD_CACHE_DIR", run.dir.join("cache"));
        std::env::set_var("RYUCAD_IDLE_TIMEOUT", "3600");
    }
    let summary = write(&run.root, &spec, &race);
    println!(
        "{} parts, {} assemblies, on {}",
        summary.parts,
        summary.assemblies,
        machine()
    );
    let mut conn = ryucad::client::Daemon::at(&ryucad_exe())
        .unwrap()
        .connect(&run.root)
        .unwrap();
    let modes = ["off", "fresh", "kept"];
    let mut ask = |mode: &str| -> (f64, Value) {
        std::fs::write(run.dir.join("run/uses"), mode).unwrap();
        let t = Instant::now();
        let v = conn
            .call(&ryucad::proto::Request::PartList {})
            .unwrap()
            .unwrap();
        (t.elapsed().as_secs_f64() * 1e3, v)
    };
    for m in modes {
        ask(m);
    }
    let mut times: [Vec<f64>; 3] = Default::default();
    let mut counting: [Vec<f64>; 3] = Default::default();
    let mut answers: [Value; 3] = Default::default();
    for k in 0..60 {
        // In turn, starting with another each round, so drift is shared.
        let i = (k + k / 3) % 3;
        let (ms, v) = ask(modes[i]);
        times[i].push(ms);
        counting[i].push(v["uses_ms"].as_f64().unwrap_or(0.0));
        answers[i] = v;
    }
    let median = |v: &[f64]| {
        let mut v = v.to_vec();
        v.sort_by(f64::total_cmp);
        (v[v.len() / 2], v[v.len() - 1])
    };
    for i in 0..3 {
        let bytes = {
            let mut a = answers[i].clone();
            a.as_object_mut().unwrap().remove("uses_ms");
            a.to_string().len()
        };
        let ((t, worst), (c, cw)) = (median(&times[i]), median(&counting[i]));
        say(&format!(
            "{:>5}: {bytes} bytes, {t:.2} ms median, {worst:.2} worst ({} asked); counting {c:.2} median, {cw:.2} worst",
            modes[i],
            times[i].len()
        ));
    }
    let with = |v: &Value| {
        v["parts"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p.get("uses").is_some())
            .count()
    };
    assert_eq!(with(&answers[0]), 0);
    assert_eq!(answers[1]["parts"], answers[2]["parts"]);
    assert!(with(&answers[1]) > 100, "{}", with(&answers[1]));
    say(&format!("{} parts use others", with(&answers[1])));
    let mut plain = answers[1].clone();
    plain.as_object_mut().unwrap().remove("uses_ms");
    for p in plain["parts"].as_array_mut().unwrap() {
        p.as_object_mut().unwrap().remove("uses");
    }
    assert_eq!(plain, answers[0]);
    assert!(answers[0]["parts"].as_array().unwrap().len() >= summary.parts);
}

#[test]
#[ignore = "many minutes: run by name"]
fn the_benchmark_project_measured() {
    let spec = spec();
    let mut bars = Bars::default();
    let race = race(spec.imports());
    let dir = tempfile::tempdir().unwrap();
    let run = Run {
        dir: dir.path().to_path_buf(),
        root: dir.path().join("p"),
    };
    // The window's connection below is this process's: it finds the same
    // daemon.
    // SAFETY: this is the binary's one test, so no other thread reads the
    // environment.
    unsafe {
        std::env::set_var("RYUCAD_RUNTIME_DIR", run.dir.join("run"));
        std::env::set_var("RYUCAD_CONFIG_DIR", run.dir.join("config"));
        std::env::set_var("RYUCAD_CACHE_DIR", run.dir.join("cache"));
    }
    let t = Instant::now();
    let summary = write(&run.root, &spec, &race);
    println!(
        "the benchmark project ({} parts, {} assemblies, {} occurrences, {} features, {} \
         files), on {}, {} rayon threads:",
        summary.parts,
        summary.assemblies,
        summary.occurrences,
        summary.features,
        summary.files,
        machine(),
        rayon::current_num_threads(),
    );
    say(&format!("generated in {:.1} s", t.elapsed().as_secs_f64()));
    // Design 192's bar: the daemon within a budget of 4 GiB.
    let max = (4u64 << 30).to_string();
    run.ok(&["config", "set", "session.max_memory", &max, "--no-daemon"]);
    // A daemon over an empty cache builds everything.
    let (cold, first) = run.ok(&["rebuild", "root"]);
    say(&format!(
        "a cold daemon's rebuild of the root: {cold:.1} s (peak {:.0} MiB)",
        run.peak_mib()
    ));
    run.ok(&["daemon", "stop"]);
    // One over the warm cache, twice: the first may wait on the disk
    // still writing what the cold one wrote. The second is barred.
    let mut warm = 0.0;
    for _ in 0..2 {
        let again;
        (warm, again) = run.ok(&["rebuild", "root"]);
        assert_eq!(
            again["result"]["parts"][0]["hash"],
            first["result"]["parts"][0]["hash"]
        );
        say(&format!(
            "a daemon over the warm cache: {warm:.1} s (peak {:.0} MiB)",
            run.peak_mib()
        ));
        run.ok(&["daemon", "stop"]);
    }
    bars.judge("a daemon over the warm cache", warm, 10.0, "s");
    run.ok(&["rebuild", "root"]);
    let watch = |run: &Run| -> Value {
        let (_, st) = run.ok(&["daemon", "status"]);
        st["result"]["session"]["watch"].clone()
    };
    let before = watch(&run);
    let held = held_ms(&run.root, &nothing(&spec));
    let after = watch(&run);
    // #755: a daemon without file events, or one whose requests each
    // check every file, measures the folder, not the request.
    let full =
        after["full_checks"].as_u64().unwrap_or(0) - before["full_checks"].as_u64().unwrap_or(0);
    say(&format!(
        "the daemon's watch: {after} ({full} full check(s) over five requests)"
    ));
    assert!(
        after["watching"] == true && full <= 1,
        "#755: requests checked every file (an inotify limit? `sysctl fs.inotify`): {after}"
    );
    say(&format!(
        "a request that builds nothing (one part's features): {held:.1} ms on an open \
         connection; every part listed: {:.1} ms on an open connection, {:.0} ms through the CLI",
        held_ms(&run.root, &ryucad::proto::Request::PartList {}),
        run.best_ms(&["part", "list"])
    ));
    bars.judge("a request that builds nothing", held, 20.0, "ms");
    // A subscriber, then one feature edited: until it hears. Three edits,
    // each heard by a subscriber of its own; the bar is the median (an
    // agent edits again and again, and the first edit after subscribing
    // warms what the daemon keeps for subscribers).
    let part = ryucad::bench::scale::part_id(&spec, 0, 1);
    let mut heard_ms = Vec::new();
    for (k, z) in ["z=7.5", "z=8", "z=7.5"].into_iter().enumerate() {
        let watch = run
            .cmd(&["watch", "--topic", "model", "--timeout", "3600"])
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let t = Instant::now();
        // Subscribing settles the session: once the daemon answers again,
        // that is done.
        std::thread::sleep(Duration::from_millis(500));
        run.ok(&["daemon", "status"]);
        run.ok(&["part", "list"]);
        if k == 0 {
            say(&format!(
                "subscribing: {:.1} s; then a request that builds nothing: {:.1} ms on an open \
                 connection",
                t.elapsed().as_secs_f64(),
                held_ms(&run.root, &nothing(&spec))
            ));
        }
        let t = Instant::now();
        run.ok(&["feature", "edit", &part, "slab", "--param", z]);
        let edit = t.elapsed().as_secs_f64();
        let out = watch.wait_with_output().unwrap();
        let heard = t.elapsed().as_secs_f64();
        let note: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(note["ok"], true, "{note}");
        // Issue #91: what a request after an edit waits for.
        let (next, _) = run.ok(&["part", "list"]);
        say(&format!(
            "one feature edited: {:.0} ms, heard by a subscriber after {:.0} ms; the next \
             request {:.0} ms",
            edit * 1e3,
            heard * 1e3,
            next * 1e3
        ));
        heard_ms.push(heard * 1e3);
    }
    // Design 312: the first edit comes right after a warm daemon's
    // rebuild of the root, to a subscriber that has just subscribed, and
    // is held to the same bar as the median.
    let first = heard_ms[0];
    say(&format!(
        "the first edit after a warm daemon's rebuild: heard after {first:.0} ms"
    ));
    bars.judge(
        "the first edit after a warm daemon's rebuild until a subscriber hears",
        first,
        300.0,
        "ms",
    );
    heard_ms.sort_by(f64::total_cmp);
    bars.judge(
        "one feature edited until a subscriber hears (the median of three)",
        heard_ms[1],
        300.0,
        "ms",
    );
    // What the window asks for when it opens: with no meshes made yet,
    // then from a new daemon over the cache they were written to.
    let mut opened_peak: f64 = 0.0;
    for when in ["meshed now", "from the cache"] {
        let (shown, meshed, bodies, bytes) = window_open(&run.root);
        let peak = run.peak_mib();
        opened_peak = opened_peak.max(peak);
        say(&format!(
            "the window's open ({when}): the root's report in {shown:.1} s, every one of its \
             {bodies} bodies' coarse meshes in {meshed:.1} s, {:.0} MB (peak {peak:.0} MiB)",
            bytes as f64 / 1e6,
        ));
        run.ok(&["daemon", "stop"]);
    }
    run.ok(&["rebuild", "root"]);
    // Interference, from nothing and after one move.
    // A pair that couldn't be checked is in `unchecked` of an answer that is
    // otherwise ok: with one, the time isn't the whole job's.
    let whole = |v: &Value| {
        let unchecked = v["result"]["unchecked"].as_array().unwrap();
        let first: Vec<&Value> = unchecked.iter().take(5).collect();
        assert!(first.is_empty(), "{} unchecked: {first:?}", unchecked.len());
    };
    let (interfere, v) = run.ok(&["interference", "root"]);
    whole(&v);
    say(&format!(
        "interference from nothing: {interfere:.1} s ({} pairs)",
        v["result"]["pairs"]
    ));
    bars.judge("interference from nothing", interfere, 120.0, "s");
    let sub = ryucad::bench::scale::sub_id(0);
    run.ok(&["assembly", "move", &sub, "n34", "--translate", "0,0,1mm"]);
    let (again, v) = run.ok(&["interference", "root"]);
    whole(&v);
    say(&format!("interference after one move: {again:.1} s"));
    bars.judge("interference after one move", again, 1.0, "s");
    let peak = run.peak_mib();
    say(&format!("peak memory: {peak:.0} MiB"));
    if peak > 0.0 {
        // Memory isn't a machine's speed: no slack. The budget bounds what
        // the daemon holds between requests; a request's working memory
        // (the root's report is a few hundred MiB of JSON while it is
        // built) and the allocator's overhead over live data (RSS 1.2 to
        // 1.35 times it) aren't held data, and no count of it bounds them
        // (#236, #501), so the bar is the budget and 15% (the owner's,
        // 2026-11-04). The window's open adds a render's quarter of the
        // budget and 256 MiB, as #400's bound always has.
        let budget = 4096.0;
        bars.0
            .push(("the daemon's peak memory", peak, budget * PEAK_OVER, "MiB"));
        bars.0.push((
            "the daemon's peak memory with the window open",
            opened_peak,
            budget * PEAK_OVER + budget / 4.0 + 256.0,
            "MiB",
        ));
    }
    weighed(&run, &mut bars);
    let (_, status) = run.ok(&["daemon", "status"]);
    say(&format!(
        "the daemon's session: {}",
        status["result"]["session"]
    ));
    run.ok(&["daemon", "stop"]);
    bars.assert();
}
