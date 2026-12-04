//! The PCBA bars (ryueda 9.B, design 1037), on a scale document made
//! here with `ryu-mcad`'s types: ryucad's tests can't run ryueda's CLI,
//! so they can't have `board mcad` write ryueda's generated board. 5,000
//! parts on a 300 × 250 mm board 1.6 mm thick, each carrying one of the
//! three test models (`crates/ryueda/tests/data/models`), top and bottom,
//! turned by quarters and eighths, and 2,000 vias' holes.
//!
//! 1. The document imported cold (an empty disk cache): 30 s.
//! 2. Updated with one part moved, through the warm session: 2 s.
//! 3. A 2,000-hole blank built alone (a document with no parts): 5 s.
//!
//! With `RYUCAD_BARS=1` the bars are asserted as they are, else ten times
//! looser. Every timing names the machine. Release builds, a quiet
//! machine:
//!
//! `RYUCAD_BARS=1 cargo test -p ryucad --release --test pcba_bar -- --ignored --nocapture`

use ryu_mcad as mcad;
use ryucad::proto::Request;
use ryucad::server::{handle, init};
use ryucad::session::Session;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;
use std::time::Instant;

fn slack() -> f64 {
    if std::env::var_os("RYUCAD_BARS").is_some() {
        1.0
    } else {
        10.0
    }
}

fn machine() -> String {
    format!(
        "{} {} with {} cores",
        std::env::consts::OS,
        std::env::consts::ARCH,
        std::thread::available_parallelism().map_or(0, |n| n.get())
    )
}

const MODELS: [&str; 3] = ["box_1x2x3", "box_2x2x1", "cyl_5x10"];

/// The scale document with `parts` parts and `holes` vias, and the model
/// files' bytes by BLAKE3.
fn scale(parts: usize, holes: usize) -> (mcad::Pcba, BTreeMap<String, Vec<u8>>) {
    let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("../ryueda/tests/data/models");
    let files: Vec<(String, Vec<u8>)> = MODELS
        .iter()
        .map(|m| {
            let b = std::fs::read(here.join(format!("{m}.step"))).unwrap();
            (blake3::hash(&b).to_hex().to_string(), b)
        })
        .collect();
    let mut d = mcad::testing::two_parts();
    d.parts.clear();
    let (w, h) = (300_000_000i64, 250_000_000i64);
    d.board.outline = mcad::Contour {
        start: [0, 0],
        edges: vec![
            mcad::Edge::Line { to: [w, 0] },
            mcad::Edge::Line { to: [w, h] },
            mcad::Edge::Line { to: [0, h] },
            mcad::Edge::Line { to: [0, 0] },
        ],
    };
    let template = mcad::testing::two_parts().parts["s1/u1"].clone();
    for i in 0..parts {
        let (col, row) = ((i % 100) as i64, (i / 100) as i64);
        let (b3, _) = &files[i % 3];
        let mut p = template.clone();
        p.designator = format!("U{}", i + 1);
        p.footprint = format!("lib/self/footprint/{}", MODELS[i % 3]);
        p.at = [1_500_000 + col * 2_950_000, 1_500_000 + row * 4_900_000];
        p.rotation_mdeg = [0, 45_000, 90_000, 180_000][i % 4];
        p.side = if i % 2 == 0 {
            mcad::Side::Top
        } else {
            mcad::Side::Bottom
        };
        p.models[0].model = mcad::ModelRef::Step {
            file: format!("models/{b3}.step"),
            blake3: b3.clone(),
        };
        d.parts.insert(format!("s1/u{}", i + 1), p);
    }
    d.board.holes = (0..holes)
        .map(|i| mcad::Hole {
            key: format!("via/v{i}"),
            at: [
                2_900_000 + (i % 80) as i64 * 3_650_000,
                3_100_000 + (i / 80) as i64 * 9_800_000,
            ],
            to: None,
            drill_nm: 300_000,
            plated: true,
            kind: mcad::HoleKind::Via,
        })
        .collect();
    (d, files.into_iter().collect())
}

/// `d` and its models laid out in `dir`; the document's path.
fn lay_out(dir: &Path, d: &mcad::Pcba, files: &BTreeMap<String, Vec<u8>>) -> std::path::PathBuf {
    std::fs::create_dir_all(dir.join("models")).unwrap();
    for (b3, b) in files {
        std::fs::write(dir.join(format!("models/{b3}.step")), b).unwrap();
    }
    let path = dir.join("scale.pcba.json");
    std::fs::write(&path, mcad::to_text(d)).unwrap();
    path
}

fn import(s: &mut Session, params: Value) -> Value {
    handle(s, Request::from_rpc("import", Some(params)).unwrap()).unwrap()
}

/// A new project whose disk cache is its own, empty.
fn project() -> (tempfile::TempDir, Session) {
    let dir = tempfile::tempdir().unwrap();
    init(dir.path(), None).unwrap();
    // SAFETY: the bars run one at a time (`--test-threads` or not, each
    // sets the same variable to a folder of its own before opening).
    unsafe { std::env::set_var("RYUCAD_CACHE_DIR", dir.path().join(".cache")) };
    let s = Session::open(dir.path()).unwrap();
    (dir, s)
}

fn failed(v: &Value) -> usize {
    v["parts"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|p| p["features"].as_array().unwrap())
        .filter(|f| f["ok"] == false)
        .count()
}

#[test]
#[ignore = "release, a quiet machine: cargo test -p ryucad --release --test pcba_bar -- --ignored"]
fn the_scale_pcba_imports_cold_and_updates_warm() {
    let (d, files) = scale(5_000, 2_000);
    let out = tempfile::tempdir().unwrap();
    let path = lay_out(out.path(), &d, &files);
    let (_dir, mut s) = project();
    let t = Instant::now();
    let v = import(&mut s, json!({"path": path, "solid": true}));
    let cold = t.elapsed().as_secs_f64();
    assert_eq!(failed(&v), 0);
    println!(
        "{}: the 5,000-part PCBA imported cold in {cold:.2} s",
        machine()
    );
    assert!(cold < 30.0 * slack(), "{cold} s");
    // One part moved, through the same (warm) session.
    let mut moved = d.clone();
    moved.parts.get_mut("s1/u1").unwrap().at[0] += 1_000_000;
    let out2 = tempfile::tempdir().unwrap();
    let path2 = lay_out(out2.path(), &moved, &files);
    let t = Instant::now();
    let u = import(
        &mut s,
        json!({"path": path2, "solid": true, "update": "imports/scale.pcba.json"}),
    );
    let warm = t.elapsed().as_secs_f64();
    assert_eq!(u["update"], true);
    println!("{}: one part moved, updated warm in {warm:.2} s", machine());
    assert!(warm < 2.0 * slack(), "{warm} s");
}

#[test]
#[ignore = "release, a quiet machine: cargo test -p ryucad --release --test pcba_bar -- --ignored"]
fn a_2000_hole_blank_builds_alone() {
    let (d, files) = scale(0, 2_000);
    let out = tempfile::tempdir().unwrap();
    let path = lay_out(out.path(), &d, &files);
    let (_dir, mut s) = project();
    let t = Instant::now();
    let v = import(&mut s, json!({"path": path, "solid": true}));
    let took = t.elapsed().as_secs_f64();
    assert_eq!(failed(&v), 0);
    println!("{}: the 2,000-hole blank built in {took:.2} s", machine());
    assert!(took < 5.0 * slack(), "{took} s");
}
