//! Scratch (#2507): what a small `mesh.get` costs on a large assembly,
//! from a real daemon. Nothing here ships. `ZZ_MODE`: `setup:<parts>` or
//! `<connections>:<bodies a request>`.
mod common;
use common::ryucad;
use ryucad::client;
use ryucad::proto::{Request, Transfer};
use serde_json::json;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

fn pid(exe: &Path) -> Option<u32> {
    let exe = exe.canonicalize().ok()?;
    std::fs::read_dir("/proc").ok()?.flatten().find_map(|e| {
        let p: u32 = e.file_name().to_str()?.parse().ok()?;
        (std::fs::read_link(e.path().join("exe")).ok()? == exe).then_some(p)
    })
}

fn rss(pid: u32) -> f64 {
    let s = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
    let l = s.lines().find(|l| l.starts_with("VmRSS:")).unwrap();
    l.split_whitespace().nth(1).unwrap().parse::<f64>().unwrap() / 1024.0
}

fn get(features: Vec<String>) -> Request {
    Request::MeshGet {
        part: "root".into(),
        feature: None,
        features,
        quality: Some("coarse".into()),
        transfer: Some(Transfer::Compact),
        rev: None,
        flat: None,
        before: None,
    }
}

#[test]
#[ignore]
fn zz_mesh() {
    let exe = ryucad();
    let dir = PathBuf::from(std::env::var("ZZ_DIR").unwrap());
    std::fs::create_dir_all(&dir).unwrap();
    // SAFETY: this test runs alone, before any daemon starts.
    unsafe { std::env::set_var("RYUCAD_CACHE_DIR", dir.join("cache")) };
    let root = dir.join("p");
    let mode = std::env::var("ZZ_MODE").unwrap();
    if let Some(n) = mode.strip_prefix("setup:") {
        use ryucad::bench::scale::{Spec, write};
        let spec = Spec {
            races: false,
            ..Spec::parts(n.parse().unwrap())
        };
        println!("RESULT {:?}", write(&root, &spec, b""));
    }
    let root = ryucad::doc::project::plain(root.canonicalize().unwrap());
    let mut c = exe.connect(&root).unwrap();
    let r = Request::from_rpc("rebuild", Some(json!({}))).unwrap();
    c.call(&r).unwrap().unwrap();
    let list = dir.join("list.txt");
    if mode.starts_with("setup:") {
        // Every mesh into the disk cache, and each body's first occurrence.
        let mut whole = get(Vec::new());
        let part = "root".to_owned();
        if let Request::MeshGet { part: p, .. } = &mut whole {
            *p = part;
        }
        let a = c.call_answer(&whole).unwrap().unwrap();
        let mut seen = std::collections::BTreeSet::new();
        let mut text = String::new();
        let all = a.result["occurrences"].as_array().unwrap();
        for o in all {
            let new = (o["solids"].as_array().unwrap().iter())
                .filter(|s| seen.insert(s["hash"].as_str().unwrap().to_owned()))
                .count();
            if new > 0 {
                text += &format!("{}\n", o["path"].as_str().unwrap());
            }
        }
        println!("RESULT occurrences {} bodies {}", all.len(), seen.len());
        std::fs::write(&list, text).unwrap();
        let daemon = pid(&exe.exe).unwrap();
        drop(c);
        gone(daemon, &root);
        return;
    }
    let part = "root".to_owned();
    let (conns, size) = mode.split_once(':').unwrap();
    let (conns, size): (usize, usize) = (conns.parse().unwrap(), size.parse().unwrap());
    let text = std::fs::read_to_string(&list).unwrap();
    let all: Vec<String> = text.lines().map(str::to_owned).collect();
    let mut jobs: Vec<(usize, Vec<String>)> =
        all.chunks(size).map(<[_]>::to_vec).enumerate().collect();
    jobs.reverse();
    let requests = jobs.len();
    let r = Request::from_rpc("rebuild", Some(json!({"part": part}))).unwrap();
    c.call(&r).unwrap().unwrap();
    let mut open: Vec<_> = (0..conns).map(|_| exe.connect(&root).unwrap()).collect();
    let daemon = pid(&exe.exe).unwrap();
    let before = rss(daemon);
    let (jobs, took) = (Mutex::new(jobs), Mutex::new(Vec::new()));
    let t0 = Instant::now();
    std::thread::scope(|s| {
        for c in &mut open {
            let (jobs, took, part) = (&jobs, &took, &part);
            s.spawn(move || {
                loop {
                    let Some((n, j)) = jobs.lock().unwrap().pop() else {
                        return;
                    };
                    let mut req = get(j);
                    if let Request::MeshGet { part: p, .. } = &mut req {
                        p.clone_from(part);
                    }
                    let t = Instant::now();
                    let a = c.call_answer(&req).unwrap().unwrap();
                    let ms = t.elapsed().as_secs_f64() * 1e3;
                    let mut h = std::hash::DefaultHasher::new();
                    a.result.to_string().hash(&mut h);
                    a.binary.unwrap().hash(&mut h);
                    took.lock().unwrap().push((n, ms, h.finish()));
                }
            });
        }
    });
    let last = t0.elapsed().as_secs_f64();
    let after = rss(daemon);
    let mut took = took.into_inner().unwrap();
    took.sort_by_key(|t| t.0);
    let mut h = std::hash::DefaultHasher::new();
    took.iter().for_each(|t| t.2.hash(&mut h));
    let first = took[0].1;
    let mut ms: Vec<f64> = took.iter().map(|t| t.1).collect();
    ms.sort_by(f64::total_cmp);
    println!(
        "RESULT {mode} requests {requests} last {last:.2} s | first request {first:.1} median {:.2} most {:.1} ms | rss {before:.0} -> {after:.0} MB | answers {:016x}",
        ms[ms.len() / 2],
        ms[ms.len() - 1],
        h.finish()
    );
    let end = Instant::now();
    let mut d = client::status_with(&root, true).unwrap();
    while !d["timings"].is_object() && end.elapsed() < Duration::from_secs(30) {
        std::thread::sleep(Duration::from_millis(50));
        d = client::status_with(&root, true).unwrap();
    }
    println!("RESULT {mode} lock {}", d["timings"]["methods"]["mesh.get"]);
    drop(open);
    drop(c);
    gone(daemon, &root);
}

/// The next run's daemon must be the only one.
fn gone(daemon: u32, root: &Path) {
    client::stop(root).unwrap();
    while std::fs::read_link(format!("/proc/{daemon}/exe")).is_ok() {
        std::thread::sleep(Duration::from_millis(50));
    }
}
