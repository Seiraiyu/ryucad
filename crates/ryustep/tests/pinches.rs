#![allow(warnings)]
// Scratch (#2416): how often real models have edges that cross over each other within resolution, and how often the point test misreads them.
use rayon::prelude::*;
use ryukei::geom::{Point3, Vector3}; use ryukei::intersect::{FLIPS, PINCH, crossed, face_box, point_in_body}; use ryukei::name::OpKey; use std::sync::atomic::Ordering::SeqCst;
fn files(d: &std::path::Path, out: &mut Vec<std::path::PathBuf>) { if let Ok(r) = std::fs::read_dir(d) { for e in r.flatten() { let p = e.path(); if p.is_dir() { files(&p, out) } else if p.extension().is_some_and(|x| ["stp", "step"].contains(&&*x.to_string_lossy().to_lowercase())) { out.push(p) } } } }
#[test] fn pinches() {
    let mut list = vec![]; for d in std::env::var("DIRS").unwrap().split(':') { files(d.as_ref(), &mut list); } list.sort(); let part: usize = std::env::var("PART").map_or(0, |x| x.parse().unwrap()); let parts: usize = std::env::var("PARTS").map_or(1, |x| x.parse().unwrap()); let most = std::env::var("MOST").map_or(u64::MAX, |x| x.parse().unwrap());
    let mut all = [0usize; 8];
    for p in list.iter().enumerate().filter(|(i, _)| i % parts == part).map(|x| x.1) {
        let name = p.file_name().unwrap().to_string_lossy().to_string(); if std::fs::metadata(p).unwrap().len() > most { println!("SKIP {name}: too large"); continue }
        let bytes = std::fs::read(p).unwrap(); let Ok(o) = ryustep::open(&bytes) else { println!("SKIP {name}: not opened"); continue }; let opts = ryustep::ReadOptions { key: OpKey(7), heal: Default::default() };
        let bodies: Vec<_> = (0..o.held.len()).into_par_iter().filter_map(|k| o.body(k, &opts).result.ok().map(|r| (k, r.0))).filter(|(_, b)| b.kind() != ryukei::topo::BodyKind::Sheet).collect();
        let cr: Vec<_> = bodies.par_iter().map(|(k, b)| { let c: Vec<_> = b.faces().flat_map(|f| crossed(b, f)).collect(); (c.len(), c.iter().map(|c| c.2).fold(0.0, f64::max)) }).collect();
        // 300 points a body, both ways
        let pts: Vec<Vec<Point3>> = bodies.iter().map(|(k, b)| { let mut g = ryukei_testkit::Lcg::new(*k as u64 + 1); let mut n = || (g.next_u64() >> 11) as f64 / (1u64 << 53) as f64; let x = b.faces().map(|f| face_box(b, f)).reduce(|a, b| a.union(&b)).unwrap(); let (l, h) = (x.min(), x.max()); (0..300).map(|_| Point3::new(l.x + (h.x - l.x) * n(), l.y + (h.y - l.y) * n(), l.z + (h.z - l.z) * n())).collect() }).collect();
        let run = |on: bool| -> Vec<Vec<_>> { PINCH.store(on, SeqCst); let r = bodies.par_iter().zip(&pts).map(|((_, b), p)| p.iter().map(|&p| point_in_body(b, p)).collect()).collect(); PINCH.store(false, SeqCst); r };
        let old = run(false); FLIPS.store(0, SeqCst); let new = run(true); let fl = FLIPS.load(SeqCst);
        let bad: Vec<usize> = old.iter().zip(&new).map(|(a, b)| a.iter().zip(b).filter(|(a, b)| a != b).count()).collect();
        let faces: usize = bodies.iter().map(|b| b.1.faces().count()).sum(); let row = [1, o.held.len(), bodies.len(), faces, cr.iter().filter(|c| c.0 > 0).count(), cr.iter().filter(|c| c.1 > 1e-6).count(), cr.iter().filter(|c| c.1 > 1e-5).count(), bad.iter().filter(|b| **b > 0).count()];
        for (a, r) in all.iter_mut().zip(row) { *a += r }
        println!("FILE {name} bodies {}/{} faces {faces} crossed {} over-1um {} over-10um {} misread-bodies {} points {} changed {} flips {fl}", row[2], row[1], row[4], row[5], row[6], row[7], bodies.len() * 300, bad.iter().sum::<usize>());
        for (((k, b), c), x) in bodies.iter().zip(&cr).zip(&bad) { if c.1 > 1e-6 || *x > 0 { println!("BODY {name} {k} faces {} pairs {} longest {:.1e} changed {x}", b.faces().count(), c.0, c.1) } }
    }
    println!("TOTAL files {} held {} healed {} faces {} crossed {} over-1um {} over-10um {} misread-bodies {}", all[0], all[1], all[2], all[3], all[4], all[5], all[6], all[7]);
}
