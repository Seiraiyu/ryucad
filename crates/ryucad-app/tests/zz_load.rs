//! Scratch (#2492): a project's meshes loading cold in a window's model or
//! in the real window, with an agent's commands sent meanwhile, or in two
//! windows. Nothing here ships. `ZZ_MODE`: `setup`, `warm` (this build's
//! bodies), `model`, `agent`, `two` or `window`.
mod common;
use common::ryucad;
use ryucad::client;
use ryucad::proto::Request;
use ryucad_app::core::workspace::Workspace;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

fn pid(exe: &Path) -> Option<u32> {
    let exe = exe.canonicalize().ok()?;
    std::fs::read_dir("/proc").ok()?.flatten().find_map(|e| {
        let p: u32 = e.file_name().to_str()?.parse().ok()?;
        (std::fs::read_link(e.path().join("exe")).ok()? == exe).then_some(p)
    })
}
fn status(pid: u32, k: &str) -> f64 {
    let s = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
    let l = s.lines().find(|l| l.starts_with(k)).unwrap();
    l.split_whitespace().nth(1).unwrap().parse().unwrap()
}
/// Processor time used, in hundredths of a second.
fn ticks(pid: u32) -> u64 {
    let s = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
    let f: Vec<&str> = s[s.rfind(')').unwrap()..].split_whitespace().collect();
    f[12].parse::<u64>().unwrap() + f[13].parse::<u64>().unwrap()
}
fn files(pid: u32) -> usize {
    std::fs::read_dir(format!("/proc/{pid}/fd")).map_or(0, |d| d.count())
}

/// Counts of meshes over time: when 90% and the last came.
#[derive(Default)]
struct Came(Vec<(f64, usize)>);
impl Came {
    fn at(&mut self, t: f64, n: usize) {
        if self.0.last().is_none_or(|l| l.1 != n) {
            self.0.push((t, n));
        }
    }
    fn say(&self) -> String {
        let all = self.0.iter().map(|c| c.1).max().unwrap_or(0);
        let at = |q: f64| {
            self.0
                .iter()
                .find(|c| c.1 as f64 >= q * all as f64)
                .map_or(0.0, |c| c.0)
        };
        format!(
            "n {all} first {:.2} t50 {:.2} t90 {:.2} last {:.2}",
            at(1.0 / all.max(1) as f64),
            at(0.5),
            at(0.9),
            at(1.0)
        )
    }
}

#[test]
#[ignore]
fn zz_load() {
    let exe = ryucad();
    let dir = PathBuf::from(std::env::var("ZZ_DIR").unwrap());
    std::fs::create_dir_all(&dir).unwrap();
    // SAFETY: this test runs alone, before any daemon starts.
    unsafe { std::env::set_var("RYUCAD_CACHE_DIR", dir.join("cache")) };
    let root = dir.join("p");
    let mode = std::env::var("ZZ_MODE").unwrap();
    if mode == "setup" {
        let file = std::env::var("ZZ_FILE").unwrap();
        std::fs::create_dir_all(&root).unwrap();
        if let Some(n) = file.strip_prefix("scale:") {
            use ryucad::bench::scale::{Spec, write};
            let spec = Spec {
                races: false,
                ..Spec::parts(n.parse().unwrap())
            };
            write(&root, &spec, b"");
        } else {
            ryucad::server::init(&root, None).unwrap();
        }
        let mut s = ryucad::session::Session::open(&root).unwrap();
        let mut call =
            |m: &str, p| ryucad::server::handle(&mut s, Request::from_rpc(m, Some(p)).unwrap());
        if let Some(spec) = file.strip_prefix("springs:") {
            springs(&mut call, spec);
        } else if !file.starts_with("scale:") {
            call("import", json!({"solid": true, "path": file})).unwrap();
        }
        // What the agent reads and writes: a part of its own.
        call("part.create", json!({"part": "zz-agent"})).unwrap();
        call(
            "feature.add",
            json!({"part": "zz-agent", "type": "box", "id": "b",
            "params": {"x": 10, "y": 10, "z": 10}}),
        )
        .unwrap();
    }
    let root = ryucad::doc::project::plain(root.canonicalize().unwrap());
    if mode == "setup" || mode == "warm" {
        let mut c = exe.connect(&root).unwrap();
        let t = Instant::now();
        let r = c
            .call(&Request::from_rpc("rebuild", Some(json!({}))).unwrap())
            .unwrap();
        println!(
            "SETUP rebuild {:.1} s {:?}",
            t.elapsed().as_secs_f64(),
            r.err().map(|e| e.code)
        );
        drop(c);
        gone(pid(&exe.exe).unwrap(), &root);
        return;
    }
    if mode == "looks" {
        let mut s = ryucad::session::Session::open(&root).unwrap();
        let get = || Request::from_rpc("appearance.get", Some(json!({}))).unwrap();
        ryucad::server::handle(&mut s, get()).unwrap();
        let parts: Vec<_> = s.project().parts.keys().cloned().collect();
        let time = |what: &str, f: &mut dyn FnMut()| {
            let t = Instant::now();
            for _ in 0..20 {
                f();
            }
            println!(
                "RESULT looks {what} {:.1} ms",
                t.elapsed().as_secs_f64() * 50.0
            );
        };
        let mut size = 0;
        time("whole", &mut || {
            size = ryucad::server::handle(&mut s, get())
                .unwrap()
                .to_string()
                .len();
        });
        println!("RESULT looks answer {size} bytes, {} parts", parts.len());
        let shown = ryucad::assembly::shown_parts(s.project());
        time("solids' looks", &mut || {
            for p in &shown {
                ryucad::appearance::looks(&mut s, p).unwrap();
            }
        });
        time("drawn alone", &mut || {
            for p in &shown {
                ryucad::appearance::drawn(&mut s, p).unwrap();
            }
        });
        time("unresolved, every part", &mut || {
            for p in &parts {
                ryucad::appearance::unresolved_entries(&mut s, p);
            }
        });
        time("rebuilt, every part", &mut || {
            for p in &parts {
                let _ = s.rebuilt(p);
            }
        });
        // For perf: ten seconds of nothing else.
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(10) {
            ryucad::server::handle(&mut s, get()).unwrap();
        }
        return;
    }
    if mode.starts_with("window") {
        return window(&root, &dir);
    }
    let mut ws: Vec<Workspace> = (0..if mode == "two" { 2 } else { 1 })
        .map(|_| Workspace::open(&root, exe, "Ann", Arc::new(|| {})).unwrap())
        .collect();
    let daemon = pid(&exe.exe).unwrap();
    if mode == "cancel" {
        // Two seconds in: how long until the window is quiet, and until
        // the daemon has no work left.
        let w = &mut ws[0];
        let opened = Instant::now();
        while w.model.mesh_requests == 0 {
            assert!(opened.elapsed() < Duration::from_secs(300));
            w.pump();
            std::thread::sleep(Duration::from_millis(2));
        }
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(2) {
            w.pump();
            std::thread::sleep(Duration::from_millis(2));
        }
        let t = Instant::now();
        w.cancel();
        while !w.idle() && t.elapsed() < Duration::from_secs(200) {
            w.pump();
            std::thread::sleep(Duration::from_millis(2));
        }
        let idle = t.elapsed().as_secs_f64();
        // Quiet: under 5 ticks of processor time in half a second.
        let mut had = ticks(daemon);
        while t.elapsed() < Duration::from_secs(200) {
            std::thread::sleep(Duration::from_millis(500));
            let now = ticks(daemon);
            if now - had < 5 {
                break;
            }
            had = now;
        }
        println!(
            "RESULT cancel window idle {idle:.2} s daemon quiet {:.1} s meshes {} errors {}",
            t.elapsed().as_secs_f64(),
            w.model.meshes.len(),
            w.errors.len()
        );
        drop(ws);
        return gone(daemon, &root);
    }
    let (opened, mut t0) = (Instant::now(), None);
    let mut came: Vec<Came> = ws.iter().map(|_| Came::default()).collect();
    let (mut quiet, mut threads, mut fds) = (0, 0.0f64, 0);
    let (going, stop) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    // `after`: the agent works once all is loaded.
    let after = mode.starts_with("after");
    let agent = (mode == "agent" || after).then(|| {
        let (root, going, stop) = (root.clone(), going.clone(), stop.clone());
        let most = if after { 40 } else { 400 };
        std::thread::spawn(move || agent(&root, &going, &stop, most))
    });
    while quiet < 100 {
        assert!(opened.elapsed() < Duration::from_secs(1500));
        for (ws, came) in ws.iter_mut().zip(&mut came) {
            ws.pump();
            ws.tick(Instant::now());
            if t0.is_none() && ws.model.mesh_requests > 0 {
                t0 = Some(Instant::now());
                std::fs::write(format!("/proc/{daemon}/clear_refs"), "5").unwrap();
                going.store(!after, Ordering::SeqCst);
            }
            if let Some(t0) = t0 {
                came.at(t0.elapsed().as_secs_f64(), ws.model.meshes.len());
            }
        }
        threads = threads.max(status(daemon, "Threads:"));
        fds = fds.max(files(daemon));
        // The agent's part is the last thing to come.
        let done = ws.iter().all(|w| w.model.asked.is_empty())
            && t0.is_some()
            && came.iter().all(|c| c.0.len() > 1);
        if done && !after {
            stop.store(true, Ordering::SeqCst);
        }
        if done && after {
            going.store(true, Ordering::SeqCst);
        }
        let done = done && (!after || agent.as_ref().is_some_and(|a| a.is_finished()));
        quiet = if done && ws.iter().all(Workspace::idle) {
            quiet + 1
        } else {
            0
        };
        std::thread::sleep(Duration::from_millis(5));
    }
    for (i, (w, c)) in ws.iter().zip(&came).enumerate() {
        println!(
            "RESULT {mode}{i} {} requests {} errors {} peak {:.0} threads {threads} files {fds}",
            c.say(),
            w.model.mesh_requests,
            w.errors.len(),
            status(daemon, "VmHWM:") / 1024.0
        );
    }
    sent();
    println!(
        "RESULT {mode} cpu daemon {:.1} s",
        ticks(daemon) as f64 / 100.0
    );
    if let Ok(f) = std::env::var("ZZ_MADE") {
        let n = std::fs::read_to_string(&f)
            .unwrap_or_default()
            .lines()
            .count();
        println!("RESULT {mode} made {n} meshes");
        let _ = std::fs::remove_file(&f);
    }
    // What held the daemon's lock longest, by method.
    if mode == "agent" || after {
        let s = client::status_with(&root, true).unwrap();
        let mut by: Vec<_> = s["timings"]["methods"]
            .as_object()
            .unwrap()
            .iter()
            .collect();
        let ms = |v: &serde_json::Value, k: &str| v[k].as_f64().unwrap_or(0.0);
        by.sort_by(|a, b| ms(b.1, "held_ms").total_cmp(&ms(a.1, "held_ms")));
        for (m, v) in by.iter().take(8) {
            println!("RESULT {mode} lock {m} {v}");
        }
    }
    if let Some(a) = agent {
        a.join().unwrap();
    }
    drop(ws);
    gone(daemon, &root);
}

/// Small reads and small writes of a part of its own, one after another as
/// `ryucad` sends them: a connection each.
fn agent(root: &Path, going: &AtomicBool, stop: &AtomicBool, most: usize) {
    let exe = ryucad();
    let (mut read, mut wrote) = (Vec::new(), Vec::new());
    let mut n = 0;
    // `afternow` leaves no pause between commands; `aftershown` colours a
    // part the window shows instead of editing one it doesn't.
    let mode = std::env::var("ZZ_MODE").unwrap();
    let pause = if mode == "afternow" { 0 } else { 100 };
    let shown = (mode == "aftershown").then(|| {
        let s = ryucad::session::Session::open(root).unwrap();
        let p = s.project();
        let k = |f: &ryucad::doc::files::PartFile| f.kind == ryucad::doc::files::PartKind::Part;
        let mut of = p
            .parts
            .iter()
            .filter(|(id, p)| id.as_str() != "zz-agent" && p.file.as_ref().is_ok_and(k));
        of.next().unwrap().0.to_string()
    });
    while !going.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(1));
    }
    while !stop.load(Ordering::SeqCst) && n < most {
        for (to, m, p) in [
            (&mut read, "feature.list", json!({"part": "zz-agent"})),
            match &shown {
                Some(p) => (
                    &mut wrote,
                    "appearance.set",
                    json!({"entities": [p], "colour": format!("#0000{:02x}", n % 200)}),
                ),
                None => (
                    &mut wrote,
                    "feature.edit",
                    json!({"part": "zz-agent", "id": "b", "params": {"x": 10 + n % 7}}),
                ),
            },
        ] {
            let t = Instant::now();
            let mut c = exe.connect(root).unwrap();
            c.hello(Some("zz")).unwrap().unwrap();
            c.call(&Request::from_rpc(m, Some(p)).unwrap())
                .unwrap()
                .unwrap();
            to.push(t.elapsed().as_secs_f64() * 1e3);
            std::thread::sleep(Duration::from_millis(pause));
        }
        n += 1;
    }
    for (what, mut v) in [("read", read), ("write", wrote)] {
        v.sort_by(f64::total_cmp);
        let at = |q: f64| v[((v.len() - 1) as f64 * q) as usize];
        println!(
            "RESULT agent-{what} n {} median {:.1} p90 {:.1} p99 {:.1} most {:.1} ms",
            v.len(),
            at(0.5),
            at(0.9),
            at(0.99),
            at(1.0)
        );
    }
}

/// Processor seconds by thread name (digits left out), of the threads
/// still there.
fn by_thread(pid: u32) -> String {
    let mut by: std::collections::BTreeMap<String, (usize, f64)> = Default::default();
    for t in std::fs::read_dir(format!("/proc/{pid}/task"))
        .into_iter()
        .flatten()
        .flatten()
    {
        let Ok(s) = std::fs::read_to_string(t.path().join("stat")) else {
            continue;
        };
        let name: String = s[s.find('(').unwrap() + 1..s.rfind(')').unwrap()]
            .chars()
            .filter(|c| !c.is_ascii_digit())
            .collect();
        let f: Vec<&str> = s[s.rfind(')').unwrap()..].split_whitespace().collect();
        let e = by.entry(name).or_default();
        e.0 += 1;
        e.1 += (f[12].parse::<f64>().unwrap() + f[13].parse::<f64>().unwrap()) / 100.0;
    }
    let mut v: Vec<_> = by.into_iter().filter(|(_, e)| e.1 >= 0.2).collect();
    v.sort_by(|a, b| b.1.1.total_cmp(&a.1.1));
    v.iter()
        .map(|(k, (n, s))| format!("{k} x{n} {s:.1} s"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The app itself, by its heartbeat.
fn window(root: &Path, _dir: &Path) {
    common::ryucad_beside_app();
    let run = tempfile::tempdir().unwrap();
    // SAFETY: as above.
    unsafe { std::env::set_var("RYUCAD_RUNTIME_DIR", run.path()) };
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_ryucad-app"))
        .arg(root)
        .env("RYUCAD_APP_HEARTBEAT", "0.1")
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let num = |l: &str, k: &str| -> Option<usize> {
        let r = &l[l.find(k)? + k.len()..];
        r[..r.find(|c: char| !c.is_ascii_digit()).unwrap_or(r.len())]
            .parse()
            .ok()
    };
    let (opened, mut t0, mut came, mut quiet) = (Instant::now(), None, Came::default(), 0);
    let mut last = String::new();
    let (mut asked_at, mut last_at) = (None, None);
    while quiet < 40 && opened.elapsed() < Duration::from_secs(600) {
        std::thread::sleep(Duration::from_millis(50));
        assert!(child.try_wait().unwrap().is_none(), "the window went");
        let log = std::fs::read_to_string(run.path().join("ryucad-app.log")).unwrap_or_default();
        let Some(l) = log.lines().rev().find(|l| l.contains(" alive: ")) else {
            continue;
        };
        let (n, asked) = (
            num(l, "meshes ").unwrap_or(0),
            num(l, "asked ").unwrap_or(0),
        );
        if asked > 0 && t0.is_none() {
            t0 = Some(Instant::now());
        }
        if let Some(t0) = t0 {
            came.at(t0.elapsed().as_secs_f64(), n);
        }
        let now = (ticks(child.id()), daemon_pid(root).map_or(0, ticks));
        if asked > 0 && asked_at.is_none() {
            asked_at = Some(now);
        }
        if asked > 0 || last_at.is_none() {
            last_at = Some(now);
        }
        quiet = if t0.is_some() && asked == 0 && n > 0 {
            quiet + 1
        } else {
            0
        };
        last = l.to_owned();
    }
    let d = client::status_with(root, true).unwrap();
    let daemon = d["pid"].as_u64().unwrap() as u32;
    println!(
        "RESULT window {} | cpu window {:.1} s daemon {:.1} s | {last}",
        came.say(),
        ticks(child.id()) as f64 / 100.0,
        ticks(daemon) as f64 / 100.0
    );
    let s = |t: Option<(u64, u64)>| t.map(|t| (t.0 as f64 / 100.0, t.1 as f64 / 100.0));
    println!(
        "RESULT cpu so far (window, daemon): meshes first asked {:?}, last came {:?}",
        s(asked_at),
        s(last_at)
    );
    println!("RESULT window threads {}", by_thread(child.id()));
    println!("RESULT daemon threads {}", by_thread(daemon));
    for (m, v) in d["timings"]["methods"].as_object().unwrap() {
        println!(
            "RESULT window asked {m} {} held {:.0} ms publishes {}",
            v["count"],
            v["held_ms"].as_f64().unwrap_or(0.0),
            v["publishes"]
        );
    }
    if let Ok(f) = std::env::var("ZZ_MADE") {
        let text = std::fs::read_to_string(&f).unwrap_or_default();
        let mut by: std::collections::BTreeMap<String, (usize, f64)> = Default::default();
        for l in text.lines() {
            let Some((k, ms)) = l.rsplit_once(' ') else {
                println!("RESULT odd line {l:?}");
                continue;
            };
            let e = by.entry(k.to_owned()).or_default();
            e.0 += 1;
            e.1 += ms.parse::<f64>().unwrap();
        }
        let made: usize = by.values().map(|e| e.0).sum();
        let ms: f64 = by.values().map(|e| e.1).sum();
        println!(
            "RESULT made {made} meshes of {} bodies, {} more than once, {:.1} s each added up",
            by.len(),
            by.values().filter(|e| e.0 > 1).count(),
            ms / 1e3
        );
        let _ = std::fs::remove_file(&f);
    }
    sent();
    let _ = child.kill();
    let _ = child.wait();
    let _ = client::stop(root);
}

/// What the daemon sent, by how each line begins.
fn sent() {
    let Ok(f) = std::env::var("ZZ_MADE") else {
        return;
    };
    let text = std::fs::read_to_string(f.clone() + ".sent").unwrap_or_default();
    let mut by: std::collections::BTreeMap<&str, (usize, usize)> = Default::default();
    for l in text.lines() {
        let Some((n, k)) = l.split_once(' ') else {
            continue;
        };
        let end = k.char_indices().nth(44).map_or(k.len(), |c| c.0);
        let e = by.entry(&k[..end]).or_default();
        e.0 += 1;
        e.1 += n.parse::<usize>().unwrap_or(0);
    }
    let mut v: Vec<_> = by.into_iter().collect();
    v.sort_by_key(|(_, e)| std::cmp::Reverse(e.1));
    let all: usize = v.iter().map(|(_, e)| e.1).sum();
    println!(
        "RESULT sent {:.2} MB in {} lines",
        all as f64 / 1e6,
        text.lines().count()
    );
    for (k, (n, b)) in v.iter().take(12) {
        println!("RESULT sent {n} x {k} {:.3} MB", *b as f64 / 1e6);
    }
    let _ = std::fs::remove_file(f + ".sent");
}

fn daemon_pid(root: &Path) -> Option<u32> {
    static PID: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    if let Some(p) = PID.get() {
        return Some(*p);
    }
    let _ = root;
    let p = std::fs::read_dir("/proc").ok()?.flatten().find_map(|e| {
        let p: u32 = e.file_name().to_str()?.parse().ok()?;
        let exe = std::fs::read_link(e.path().join("exe")).ok()?;
        (exe.file_name()? == "ryucad").then_some(p)
    })?;
    Some(*PID.get_or_init(|| p))
}

fn gone(pid: u32, root: &Path) {
    client::stop(root).unwrap();
    let t = Instant::now();
    while std::fs::read_link(format!("/proc/{pid}/exe")).is_ok() {
        assert!(t.elapsed() < Duration::from_secs(60));
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn springs(
    call: &mut impl FnMut(&str, serde_json::Value) -> ryucad::error::Result<serde_json::Value>,
    spec: &str,
) {
    let f: Vec<f64> = spec.split(':').map(|x| x.parse().unwrap()).collect();
    let (slow, small, turns) = (f[0] as usize, f[1] as usize, f[2]);
    call("part.create", json!({"part": "p"})).unwrap();
    let every = (slow + small) / slow;
    let mut ops = Vec::new();
    for i in 0..slow + small {
        let long = i % every == every / 2 && i / every < slow;
        let r = 10.0 + 0.01 * i as f64;
        if long || i % 4 == 0 {
            let turns = if long { turns } else { 0.5 };
            let (h, k, w) = (format!("h{i}"), format!("k{i}"), format!("w{i}"));
            ops.push(json!({"method": "feature.add", "params": {"part": "p", "type": "helix",
                "id": h, "axis": "z", "radius": format!("{r} mm"), "pitch": "4 mm", "turns": turns}}));
            ops.push(
                json!({"method": "feature.add", "params": {"part": "p", "type": "sketch",
                "id": k, "plane": "zx"}}),
            );
            ops.push(
                json!({"method": "sketch.edit", "params": {"part": "p", "sketch": k, "ops": [
                {"op": "add", "id": "c", "type": "point", "at": [0.0, r]},
                {"op": "add", "id": "ci", "type": "circle", "center": "c", "r": 1.0}]}}),
            );
            ops.push(
                json!({"method": "feature.add", "params": {"part": "p", "type": "sweep",
                "id": w, "sketch": k, "path": h}}),
            );
        } else {
            ops.push(
                json!({"method": "feature.add", "params": {"part": "p", "type": "cylinder",
                "id": format!("w{i}"), "params": {"radius": r, "height": 20}}}),
            );
        }
    }
    call("batch", json!({"ops": ops})).unwrap();
}
