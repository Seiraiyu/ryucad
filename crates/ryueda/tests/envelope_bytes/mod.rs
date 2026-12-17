//! An envelope from bytes (ryueda 9.C, plan 1188 Task 23):
//! `ryu_mcad::envelope::testing::plate()` mutated by the bytes
//! (coordinates far, zero and negative, contours left open, IDs twice,
//! up to 255 small circles that never touch, circles past the drill,
//! heights below 0, a quaternion off unit, a thickness of any sign), or
//! the bytes themselves as
//! the file, applied as a dry run to a 40 × 30 mm board. Thousands of
//! overlapping holes are left out: DRC's memory on them is #1358's.
//! Every answer is `Ok` or an error whose code isn't `internal` and whose
//! details are declared; any panic is a bug. The fuzz target `envelope`
//! runs it on libFuzzer's bytes, `tests/envelope_props.rs` on seeded
//! ones.

use ryu_mcad::envelope::{self as env, Circle, Sides};
use ryueda::error::Code;
use ryueda::proto::Request;
use ryueda::session::Session;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

fn scratch(what: &str) -> PathBuf {
    static N: AtomicU64 = AtomicU64::new(0);
    std::env::temp_dir().join(format!(
        "ryueda-envelope-bytes-{}-{what}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ))
}

fn put(root: &Path, path: &str, kind: &str, mut v: Value) {
    v["format"] = json!(ryueda::conn::format_of(kind, &v));
    v["kind"] = json!(kind);
    let at = root.join(path);
    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    std::fs::write(at, ryueda::canonical::to_string(&v)).unwrap();
}

/// A project with one design (a block, no parts) and board `b`.
fn project(root: &Path) {
    put(
        root,
        "ryueda.json",
        "ryueda.project",
        json!({"project": "0123456789abcdef0123456789abcdef", "default_unit": "mm"}),
    );
    put(
        root,
        "blocks/top/block.json",
        "ryueda.block",
        json!({"name": "Top"}),
    );
    put(
        root,
        "designs/d.json",
        "ryueda.design",
        json!({"name": "D", "root": "top"}),
    );
    put(
        root,
        "boards/b/board.json",
        "ryueda.board",
        json!({"name": "B", "design": "d", "preset": "jlc-2l",
        "outline": {"start": [0, 0], "edges": [{"type": "line", "to": [40_000_000, 0]},
            {"type": "line", "to": [40_000_000, 30_000_000]}, {"type": "line", "to": [0, 30_000_000]},
            {"type": "line", "to": [0, 0]}]}}),
    );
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

/// The envelope file's bytes `data` makes.
pub fn document(data: &[u8]) -> Vec<u8> {
    if data.first().is_some_and(|b| b % 13 == 0) {
        return data[1..].to_vec();
    }
    let mut d = env::testing::plate();
    for w in data.chunks(3).take(16) {
        let (op, x, y) = (w[0], *w.get(1).unwrap_or(&0), *w.get(2).unwrap_or(&0));
        match op % 9 {
            0 => d.outline.contour.start = [coord(x, y), coord(y, x)],
            1 => {
                d.outline.contour.edges.pop();
            }
            2 => {
                let i = usize::from(x) % d.circles.len().max(1);
                if let Some(c) = d.circles.get_mut(i) {
                    c.at = [coord(x, y), coord(y, x)];
                    c.diameter_nm = coord(y, x);
                }
            }
            3 => {
                // Up to 255 circles no larger than 0.45 mm on a 0.8 mm grid:
                // they never touch. Thousands overlapping made DRC judge
                // millions of hole pairs, past libFuzzer's 2 GB (fuzz.yml
                // run 47440412735's `ivVE`), which tests nothing ryueda
                // must do.
                let n = usize::from(x);
                for i in 0..n {
                    d.circles.push(Circle {
                        id: format!("circle/x{i}"),
                        at: [
                            1_000_000 + (i as i64 % 45) * 800_000,
                            4_000_000 + (i as i64 / 45) * 800_000,
                        ],
                        diameter_nm: 100_000 + i64::from(y % 8) * 50_000,
                    });
                }
            }
            4 => {
                if let Some(c) = d.circles.first().cloned() {
                    d.circles.push(c);
                }
            }
            5 => d.keepouts[0].max_height_nm = Some(coord(x, y)),
            6 => {
                d.keepouts[0].side = [Sides::Top, Sides::Bottom, Sides::Both][usize::from(x) % 3];
                d.keepouts[0].contour.start = [coord(y, x), coord(x, y)];
            }
            7 => d.frame.rotation_q30 = [coord(x, y), coord(y, x), 0, 0],
            _ => d.cutouts.clear(),
        }
    }
    // ryueda 20.A: a trailing pair of bytes is the plate's thickness, so
    // every seed before it keeps its meaning.
    if data.len() % 3 == 2 {
        let n = data.len();
        d.thickness_nm = Some(coord(data[n - 2], data[n - 1]));
    }
    env::to_text(&d).into_bytes()
}

/// Applies `data`'s envelope as a dry run: `Ok`, or an error that isn't
/// internal.
pub fn check(data: &[u8]) {
    let _ = answer(data);
}

/// [`check`]'s answer: the dry run's result, or its typed refusal.
pub fn answer(data: &[u8]) -> Result<Value, ryueda::error::Error> {
    let root = scratch("project");
    project(&root);
    let file = root.join("e.envelope.json");
    std::fs::write(&file, document(data)).unwrap();
    let mut s = Session::open(&root).unwrap();
    let job = ryu_session::job::Job::default();
    let r = Request::from_rpc(
        "board.envelope.apply",
        Some(json!({"board": "b", "file": file.to_string_lossy(), "dry_run": true})),
    )
    .and_then(|req| ryueda::server::answer(&mut s, None, None, req, &job));
    drop(s);
    let _ = std::fs::remove_dir_all(&root);
    match r {
        Ok(a) => Ok(a.into_json().map(|e| e.result).unwrap_or(Value::Null)),
        Err(e) => {
            assert_ne!(e.code, Code::Internal, "{e:?}");
            ryueda::error::details::check(&e);
            Err(e)
        }
    }
}
