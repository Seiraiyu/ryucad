//! Scratch (#2492): how long each body of a file takes to mesh, cold.
//! `TIMES <group> <name> <faces> <coarse, 1 thread> <4 threads> <normal, 1> <4> <triangles, normal>`
use ryucad::mesh::Quality;
use ryukei::name::OpKey;
use std::path::{Path, PathBuf};
use std::time::Instant;

fn pool(n: usize) -> rayon::ThreadPool {
    rayon::ThreadPoolBuilder::new()
        .num_threads(n)
        .build()
        .unwrap()
}

fn file(group: &str, path: &Path, one: &rayon::ThreadPool, four: &rayon::ThreadPool) {
    use rayon::prelude::*;
    let t = Instant::now();
    let Ok(bytes) = std::fs::read(path) else {
        panic!("{} is missing", path.display())
    };
    let opened = match ryustep::open(&bytes) {
        Ok(o) => o,
        Err(e) => return println!("SKIP {group} {e:?}"),
    };
    let opts = ryustep::ReadOptions {
        key: OpKey::from_bytes(b"ryucad.feature\0body\0body"),
        heal: Default::default(),
    };
    let n = opened.held.len();
    let bodies: Vec<_> = four.install(|| {
        (0..n)
            .into_par_iter()
            .map(|k| {
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    opened.body(k, &opts).result.ok().map(|r| r.0)
                }))
                .ok()
                .flatten()
            })
            .collect()
    });
    let healed = bodies.iter().flatten().count();
    println!(
        "HEALED {group} {healed} of {n} in {:.0} s",
        t.elapsed().as_secs_f64()
    );
    let work = ryukei::work::Work::unlimited();
    for (k, body) in bodies.iter().enumerate() {
        let Some(body) = body else { continue };
        let Some((lo, hi)) = ryucad::inspect::loose_extent(body) else {
            continue;
        };
        let d = (0..3).map(|i| (hi[i] - lo[i]).powi(2)).sum::<f64>().sqrt();
        let mut row = Vec::new();
        let mut triangles = 0;
        for q in [Quality::Coarse, Quality::Normal] {
            for p in [one, four] {
                let t = Instant::now();
                let m = p.install(|| ryukei::mesh::tessellate_with(body, &q.params(d), &work));
                row.push(format!("{:.6}", t.elapsed().as_secs_f64()));
                triangles = m.map_or(0, |m| m.triangles.len());
            }
        }
        println!(
            "TIMES {group} {k} {} {} {triangles}",
            body.faces().count(),
            row.join(" ")
        );
    }
}

fn step_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(d) = std::fs::read_dir(dir) else {
        return;
    };
    for e in d {
        let p = e.unwrap().path();
        if p.is_dir() {
            step_files(&p, out);
        } else if p
            .extension()
            .is_some_and(|x| ["step", "stp", "STEP", "stpZ"].iter().any(|s| x == *s))
        {
            out.push(p);
        }
    }
}

#[test]
#[ignore]
fn times() {
    let (one, four) = (pool(1), pool(4));
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
    let what = std::env::var("TIMES_OF").unwrap();
    let mut files = Vec::new();
    match what.as_str() {
        "nist" => {
            step_files(&root.join("corpus/NIST-PMI-STEP-Files"), &mut files);
            step_files(&root.join("corpus/occt"), &mut files);
        }
        "kicad" => step_files(&root.join("kicad/kicad-packages3D-9.0.9"), &mut files),
        v => files.push(root.join("corpus/voron").join(v)),
    }
    files.sort();
    let every = std::env::var("TIMES_EVERY").map_or(1, |n| n.parse().unwrap());
    println!("FILES {what} {}", files.len());
    assert!(!files.is_empty());
    for p in files.iter().step_by(every) {
        file(&what.replace(' ', "_"), p, &one, &four);
    }
}

/// The committed projects' bodies, through the session; the scratch line
/// in `mesh::make_with` prints each. One thread (RAYON_NUM_THREADS=1).
#[test]
#[ignore]
fn projects() {
    use serde_json::json;
    let corpus = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus");
    for name in [
        "radial-engine",
        "gearbox",
        "printer-frame",
        "enclosure",
        "infill-bracket",
        "flat-pack-card",
        "mfg-parts",
    ] {
        let dir = tempfile::tempdir().unwrap();
        copy(&corpus.join(name), dir.path());
        let mut s = ryucad::session::Session::open(dir.path()).unwrap();
        let mut call = |m: &str, p: serde_json::Value| {
            let r = ryucad::proto::Request::from_rpc(m, Some(p)).unwrap();
            ryucad::server::handle(&mut s, r)
        };
        let parts = match call("rebuild", json!({})) {
            Ok(v) => v,
            Err(e) => e
                .details
                .get("report")
                .cloned()
                .unwrap_or(e.details.clone()),
        };
        println!("PROJECT {name}");
        for p in parts["parts"].as_array().unwrap() {
            let id = p["part"].as_str().unwrap().to_owned();
            for q in ["coarse", "normal"] {
                println!("ASK {name} {id} {q}");
                if let Err(e) = call("mesh.get", json!({"part": id, "quality": q})) {
                    println!("ERR {name} {id} {q} {:?}", e.code);
                }
            }
        }
    }
}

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
