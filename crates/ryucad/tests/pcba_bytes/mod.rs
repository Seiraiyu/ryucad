//! A PCBA document from bytes (ryueda 9.B, plan 1183 Task 24):
//! `ryu_mcad::testing::two_parts()` mutated by the bytes (coordinates
//! far, zero and negative, contours left open, models missing and
//! scaled, thousands of holes), laid out with its model and imported as
//! a dry run into a new project. Every answer is `Ok` or an error that
//! isn't `internal`; any panic is a bug. The fuzz target `pcba` runs it
//! on libFuzzer's bytes, `tests/pcba_props.rs` on seeded ones.

use ryu_mcad as mcad;
use ryucad::error::Code;
use ryucad::proto::Request;
use ryucad::server::handle;
use ryucad::session::Session;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const MODEL: &[u8] = include_bytes!("../../../ryueda/tests/data/models/box_1x2x3.step");

fn scratch(what: &str) -> PathBuf {
    static N: AtomicU64 = AtomicU64::new(0);
    std::env::temp_dir().join(format!(
        "ryucad-pcba-bytes-{}-{what}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ))
}

/// A new project, made once and copied for each run (ryueda 9.C). Made
/// before it is stored, never inside `get_or_init`: nothing that can
/// steal rayon work runs under the lock.
fn template() -> &'static Path {
    static T: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    if let Some(t) = T.get() {
        return t;
    }
    let root = scratch("template");
    std::fs::create_dir_all(&root).unwrap();
    ryucad::server::init(&root, None).unwrap();
    let _ = T.set(root);
    T.get().expect("set")
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let t = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy(&e.path(), &t);
        } else {
            std::fs::copy(e.path(), t).unwrap();
        }
    }
}

/// A coordinate from `x`: zero, small, far, or negative far.
fn coord(x: u8, y: u8) -> i64 {
    let v = i64::from(y) * 1_000_000;
    match x % 6 {
        0 => 0,
        1 => v,
        2 => -v,
        3 => i64::from(y) << 40,
        4 => -(i64::from(y) << 40),
        _ => i64::from(x) * 37,
    }
}

/// `two_parts()` with its model the box, mutated by `data`, two bytes an
/// op; whether the model file is laid out.
pub fn document(data: &[u8]) -> (mcad::Pcba, bool) {
    let b3 = blake3::hash(MODEL).to_hex().to_string();
    let mut d = mcad::testing::two_parts();
    d.parts.get_mut("s1/u1").unwrap().models[0].model = mcad::ModelRef::Step {
        file: format!("models/{b3}.step"),
        blake3: b3,
    };
    let mut present = true;
    for w in data.chunks(3).take(16) {
        let (op, x, y) = (w[0], *w.get(1).unwrap_or(&0), *w.get(2).unwrap_or(&0));
        let u1 = d.parts.get_mut("s1/u1").unwrap();
        match op % 10 {
            0 => u1.at = [coord(x, y), coord(y, x)],
            1 => {
                d.board.outline.edges.pop();
            }
            2 => d.board.thickness_nm = coord(x, y),
            3 => present = false,
            4 => u1.models[0].scale_ppm[usize::from(x) % 3] = i64::from(y) * 10_000,
            5 => {
                // At most 1,084: the blank of thousands more built under
                // ASan made each run seconds long (9.B's 23 runs in 758 s).
                let n = usize::from(x) * 4 + usize::from(y) % 64;
                for i in 0..n {
                    d.board.holes.push(mcad::Hole {
                        key: format!("h/{i}"),
                        at: [
                            1_000_000 + (i as i64 % 180) * 100_000,
                            1_000_000 + (i as i64 / 180) * 100_000,
                        ],
                        to: None,
                        drill_nm: 50_000,
                        plated: i % 2 == 0,
                        kind: mcad::HoleKind::Via,
                    });
                }
            }
            6 => {
                u1.models[0].offset_nm = [coord(x, y), coord(y, x), coord(x ^ y, y)];
                u1.models[0].rotation_mdeg =
                    [i64::from(x) * 1_411, i64::from(y) * -977, coord(x, y)];
            }
            7 => {
                u1.dnp = x % 2 == 0;
                u1.side = if y % 2 == 0 {
                    mcad::Side::Top
                } else {
                    mcad::Side::Bottom
                };
                u1.rotation_mdeg = coord(y, x);
            }
            8 => {
                let h = &mut d.board.holes[0];
                h.drill_nm = coord(x, y);
                h.to = (y % 2 == 0).then_some([coord(y, x), coord(x, y)]);
            }
            _ => {
                d.board.cutouts.push(mcad::Contour {
                    start: [coord(x, y), coord(y, x)],
                    edges: vec![mcad::Edge::Arc {
                        mid: [coord(y, y), coord(x, x)],
                        to: [coord(x, y), coord(y, x)],
                    }],
                });
            }
        }
    }
    (d, present)
}

/// Imports `data`'s document as a dry run: `Ok`, or an error that isn't
/// internal.
pub fn check(data: &[u8]) {
    let (d, present) = document(data);
    let out = scratch("out");
    std::fs::create_dir_all(out.join("models")).unwrap();
    if present {
        for p in d.parts.values() {
            for m in &p.models {
                if let mcad::ModelRef::Step { file, .. } = &m.model {
                    std::fs::write(out.join(file), MODEL).unwrap();
                }
            }
        }
    }
    let path = out.join("two.pcba.json");
    std::fs::write(&path, mcad::to_text(&d)).unwrap();
    let root = scratch("project");
    copy(template(), &root);
    let mut s = Session::open(&root).unwrap();
    let r = Request::from_rpc(
        "import",
        Some(json!({"path": path.to_string_lossy(), "solid": true, "dry_run": true})),
    )
    .and_then(|req| handle(&mut s, req));
    drop(s);
    let _ = std::fs::remove_dir_all(&out);
    let _ = std::fs::remove_dir_all(&root);
    if let Err(e) = r {
        assert_ne!(e.code, Code::Internal, "{e:?}");
    }
}
