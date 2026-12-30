//! Scratch (#2492): when a window's meshes come from a real daemon, cold,
//! and when they would over several connections. Nothing here ships.
//! `ZZ_MODE`: `setup` (import `ZZ_FILE`, a STEP file, a project folder or
//! `scale:<parts>`, into `ZZ_DIR/p`), `app` (this build's window), or
//! `conns:<connections>:<bodies a request>[:warm]`.
mod common;
use common::ryucad;
use ryucad::client;
use ryucad::proto::{Request, Transfer};
use ryucad_app::core::workspace::Workspace;
use serde_json::json;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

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

/// The daemon's process: the one other process running `exe`.
fn pid(exe: &Path) -> Option<u32> {
    let exe = exe.canonicalize().ok()?;
    std::fs::read_dir("/proc").ok()?.flatten().find_map(|e| {
        let p: u32 = e.file_name().to_str()?.parse().ok()?;
        (std::fs::read_link(e.path().join("exe")).ok()? == exe).then_some(p)
    })
}

fn memory(pid: u32) -> (f64, f64) {
    let s = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
    let of = |k: &str| {
        let l = s.lines().find(|l| l.starts_with(k)).unwrap();
        l.split_whitespace().nth(1).unwrap().parse::<f64>().unwrap() / 1024.0
    };
    (of("VmRSS:"), of("VmHWM:"))
}

/// Seconds of processor the daemon has used.
fn cpu(pid: u32) -> f64 {
    let s = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
    let f: Vec<&str> = s.rsplit_once(')').unwrap().1.split_whitespace().collect();
    (f[11].parse::<f64>().unwrap() + f[12].parse::<f64>().unwrap()) / 100.0
}

static CPU: Mutex<f64> = Mutex::new(0.0);

/// The peak, and the processor's time, are counted from here.
fn mark(pid: u32) -> f64 {
    *CPU.lock().unwrap() = cpu(pid);
    std::fs::write(format!("/proc/{pid}/clear_refs"), "5").unwrap();
    memory(pid).0
}

fn say(mode: &str, mut came: Vec<f64>, requests: u64, from: f64, daemon: u32) {
    came.sort_by(f64::total_cmp);
    let at = |q: f64| came[((came.len() - 1) as f64 * q) as usize];
    println!(
        "RESULT {mode} n {} t50 {:.2} t90 {:.2} last {:.2} requests {requests} rss_before {from:.0} peak {:.0} busy {:.1}",
        came.len(), at(0.5), at(0.9), at(1.0), memory(daemon).1, (cpu(daemon) - *CPU.lock().unwrap()) / at(1.0)
    );
}

#[test]
#[ignore]
fn zz_real() {
    let exe = ryucad();
    let dir = PathBuf::from(std::env::var("ZZ_DIR").unwrap());
    std::fs::create_dir_all(&dir).unwrap();
    // SAFETY: this test runs alone, before any daemon starts.
    unsafe { std::env::set_var("RYUCAD_CACHE_DIR", dir.join("cache")) };
    let root = dir.join("p");
    let mode = std::env::var("ZZ_MODE").unwrap();
    if mode == "setup" {
        let file = std::env::var("ZZ_FILE").unwrap();
        let t = Instant::now();
        if let Some(n) = file.strip_prefix("scale:") {
            use ryucad::bench::scale::{Spec, write};
            let spec = Spec { races: false, ..Spec::parts(n.parse().unwrap()) };
            println!("SETUP {:?}", write(&root, &spec, b""));
        } else if let Some(spec) = file.strip_prefix("springs:") {
            springs(&root, spec);
        } else if Path::new(&file).is_dir() {
            copy(Path::new(&file), &root);
        } else {
            std::fs::create_dir_all(&root).unwrap();
            ryucad::server::init(&root, None).unwrap();
            let mut s = ryucad::session::Session::open(&root).unwrap();
            let mut call = |m: &str, p| ryucad::server::handle(&mut s, Request::from_rpc(m, Some(p)).unwrap());
            let a = call("import", json!({"solid": true, "path": file})).unwrap();
            println!("SETUP parts {}", a["parts"].as_array().map_or(0, Vec::len));
            if let Err(e) = call("rebuild", json!({})) { println!("SETUP rebuild says {:?}", e.code); }
        }
        println!("SETUP {:.0} s", t.elapsed().as_secs_f64());
        return;
    }
    let root = ryucad::doc::project::plain(root.canonicalize().unwrap());
    let labels = dir.join("labels.txt");
    if mode == "app" {
        let mut ws = Workspace::open(&root, exe, "Ann", Arc::new(|| {})).unwrap();
        let opened = Instant::now();
        let mut t0 = None;
        let mut daemon = 0;
        let mut from = 0.0;
        let mut came: BTreeMap<(String, String), f64> = BTreeMap::new();
        let mut order: BTreeMap<(String, String), String> = BTreeMap::new();
        let mut quiet = 0;
        while quiet < 100 {
            assert!(opened.elapsed() < Duration::from_secs(1500), "{}", ws.waiting_on());
            ws.pump();
            ws.tick(Instant::now());
            if t0.is_none() && ws.model.mesh_requests > 0 {
                t0 = Some(Instant::now());
                daemon = pid(&exe.exe).unwrap();
                from = mark(daemon);
            }
            for (k, h) in &ws.model.asked {
                order.entry(k.clone()).or_insert_with(|| h.clone());
            }
            if came.len() != ws.model.meshes.len() {
                let t = t0.unwrap().elapsed().as_secs_f64();
                for k in ws.model.meshes.keys() {
                    came.entry(k.clone()).or_insert(t);
                }
            }
            quiet = if ws.idle() && t0.is_some() { quiet + 1 } else { 0 };
            std::thread::sleep(Duration::from_millis(10));
        }
        // One row a body: the first key it was asked for by.
        came.retain(|k, _| order.contains_key(k));
        for ((p, k), t) in &came {
            println!("CAME {t:.2} {} {p} {k}", order.get(&(p.clone(), k.clone())).map_or("-", |h| h));
        }
        let mut by: Vec<_> = came.iter().collect();
        by.sort_by(|a, b| a.0.0.cmp(&b.0.0).then(a.1.total_cmp(b.1)));
        // In the order the window's batches came, so batches agree.
        let text: String = by.into_iter().map(|((p, k), _)| {
            let part = &ws.model.parts[p];
            let l = if part.assembly { part.path_of(k).unwrap() } else { k.as_str() };
            format!("{p}\t{l}\n")
        }).collect();
        std::fs::write(&labels, text).unwrap();
        println!("LEVELS {:?} parts {} errors {:?}", ws.model.fetch_level(), ws.model.parts.len(), ws.errors);
        say("app", came.into_values().collect(), ws.model.mesh_requests, from, daemon);
        drop(ws);
        daemon_gone(daemon, &root);
        return;
    } else {
        let f: Vec<&str> = mode.split(':').collect();
        let (conns, size): (usize, usize) = (f[1].parse().unwrap(), f[2].parse().unwrap());
        let quality = std::env::var("ZZ_QUALITY").unwrap_or("normal".into());
        let text = std::fs::read_to_string(&labels).unwrap();
        let all: Vec<(String, String)> = text.lines().map(|l| {
            let (p, l) = l.split_once('\t').unwrap();
            (p.to_owned(), l.to_owned())
        }).collect();
        let mut jobs: Vec<Vec<(String, String)>> = Vec::new();
        for of in all.chunk_by(|a, b| a.0 == b.0) {
            jobs.extend(of.chunks(size).map(<[_]>::to_vec));
        }
        jobs.reverse();
        let requests = jobs.len() as u64;
        // The model is built before the clock starts, as a window's is.
        let mut first = exe.connect(&root).unwrap();
        for p in all.iter().map(|x| &x.0).collect::<std::collections::BTreeSet<_>>() {
            let r = Request::from_rpc("rebuild", Some(json!({"part": p}))).unwrap();
            if let Err(e) = first.call(&r).unwrap() { println!("LEVELS rebuild says {:?}", e.code); }
        }
        let mut open: Vec<_> = (0..conns).map(|_| exe.connect(&root).unwrap()).collect();
        let daemon = pid(&exe.exe).unwrap();
        let from = mark(daemon);
        let (jobs, came) = (Mutex::new(jobs), Mutex::new(Vec::new()));
        println!("CAME T0 {:.3}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs_f64());
        let t0 = Instant::now();
        std::thread::scope(|s| {
            for c in &mut open {
                let (jobs, came, quality) = (&jobs, &came, &quality);
                s.spawn(move || loop {
                    let Some(j) = jobs.lock().unwrap().pop() else { return };
                    let req = Request::MeshGet {
                        part: j[0].0.clone(),
                        feature: None,
                        features: j.iter().map(|x| x.1.clone()).collect(),
                        quality: Some(quality.clone()),
                        transfer: Some(Transfer::Compact),
                        rev: None, flat: None, before: None,
                    };
                    let a = c.call_answer(&req).unwrap().unwrap();
                    assert!(a.binary.is_some());
                    let t = t0.elapsed().as_secs_f64();
                    came.lock().unwrap().extend(j.iter().map(|_| t));
                });
            }
        });
        say(&mode, came.into_inner().unwrap(), requests, from, daemon);
        drop(open);
        drop(first);
        daemon_gone(daemon, &root);
    }
}

/// The next run's daemon must be the only one.
fn daemon_gone(pid: u32, root: &Path) {
    client::stop(root).unwrap();
    let t = Instant::now();
    // A zombie has no exe to read.
    while std::fs::read_link(format!("/proc/{pid}/exe")).is_ok() {
        assert!(t.elapsed() < Duration::from_secs(60));
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// `<slow>:<small>:<turns>`: one part of long springs, each a body slow to
/// mesh, spread evenly among short ones and cylinders. No two bodies are
/// alike.
fn springs(root: &Path, spec: &str) {
    let f: Vec<f64> = spec.split(':').map(|x| x.parse().unwrap()).collect();
    let (slow, small, turns) = (f[0] as usize, f[1] as usize, f[2]);
    std::fs::create_dir_all(root).unwrap();
    ryucad::server::init(root, None).unwrap();
    let mut s = ryucad::session::Session::open(root).unwrap();
    let mut call = |m: &str, p| {
        ryucad::server::handle(&mut s, Request::from_rpc(m, Some(p)).unwrap())
            .unwrap_or_else(|e| panic!("{m}: {e} {}", e.details))
    };
    call("part.create", json!({"part": "p"}));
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
            ops.push(json!({"method": "feature.add", "params": {"part": "p", "type": "sketch",
                "id": k, "plane": "zx"}}));
            ops.push(json!({"method": "sketch.edit", "params": {"part": "p", "sketch": k, "ops": [
                {"op": "add", "id": "c", "type": "point", "at": [0.0, r]},
                {"op": "add", "id": "ci", "type": "circle", "center": "c", "r": 1.0}]}}));
            ops.push(json!({"method": "feature.add", "params": {"part": "p", "type": "sweep",
                "id": w, "sketch": k, "path": h}}));
        } else {
            ops.push(json!({"method": "feature.add", "params": {"part": "p", "type": "cylinder",
                "id": format!("w{i}"), "params": {"radius": r, "height": 20}}}));
        }
    }
    call("batch", json!({"ops": ops}));
    call("rebuild", json!({}));
}
