//! Design 1500's bars for fastener joints (plan 50.A), on one thread: on
//! the 28.D hole bar's 400 × 250 plate tapped M6 in a 40 × 25 pattern,
//! capped by a plate with the same pattern of ⌀6.4 holes, `fasteners.list`
//! answers its 1,000 joints within 0.1 s warm (listed once already) and
//! `fasteners.check` within 0.5 s warm. With `RYUCAD_BARS=1` the bars are
//! asserted as they are, else ten times looser. Every timing names the
//! machine. Release builds only.
//!
//! `RYUCAD_BARS=1 cargo test -p ryucad --release --test fastener_bar -- --nocapture`

mod common;

use common::must;
use ryucad::session::Session;
use serde_json::{Value, json};
use std::sync::Mutex;
use std::time::Instant;

/// How much looser than a bar a timing may be: none with `RYUCAD_BARS`.
fn slack() -> f64 {
    if std::env::var_os("RYUCAD_BARS").is_some() {
        1.0
    } else {
        10.0
    }
}

/// What a timing ran on.
fn machine() -> String {
    format!(
        "{} {} with {} cores",
        std::env::consts::OS,
        std::env::consts::ARCH,
        std::thread::available_parallelism().map_or(0, |n| n.get())
    )
}

fn pool() -> rayon::ThreadPool {
    rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .unwrap()
}

/// The best of two runs of `f` on one thread, in seconds, and what the
/// last returned.
fn best<T: Send>(f: impl Fn() -> T + Sync) -> (f64, T) {
    let pool = pool();
    let mut fastest = f64::INFINITY;
    let mut last = None;
    for _ in 0..2 {
        let t = Instant::now();
        let out = pool.install(&f);
        fastest = fastest.min(t.elapsed().as_secs_f64());
        last = Some(out);
    }
    (fastest, last.expect("two runs"))
}

/// Part `id`: a 400 × 250 plate `z` mm thick, a sketch on its top with a
/// point at (5, 5), hole `h` there with `fields`, and a 40 × 25 pattern
/// of it 10 mm apart.
fn plate(s: &mut Session, id: &str, z: f64, fields: Value) {
    must(s, "part.create", json!({"part": id}));
    must(
        s,
        "feature.add",
        json!({"part": id, "type": "box", "id": "b", "params": {"x": 400, "y": 250, "z": z}}),
    );
    must(
        s,
        "feature.add",
        json!({"part": id, "type": "sketch", "id": "t", "placement": {"origin": [0, 0, z]}}),
    );
    must(
        s,
        "sketch.edit",
        json!({"part": id, "sketch": "t", "ops": [
            {"op": "add", "type": "point", "at": [5, 5]},
            {"op": "add", "type": "fix", "a": "p1"}]}),
    );
    let mut h = json!({"part": id, "type": "hole", "id": "h", "sketch": "t"});
    for (k, v) in fields.as_object().unwrap() {
        h[k] = v.clone();
    }
    must(s, "feature.add", h);
    must(
        s,
        "feature.add",
        json!({"part": id, "type": "pattern", "id": "grid", "features": ["h"],
               "direction": "x", "spacing": 10, "count": 40,
               "direction2": "y", "spacing2": 10, "count2": 25}),
    );
}

#[test]
#[cfg_attr(debug_assertions, ignore = "minutes in a debug build")]
fn a_thousand_joints_list_and_check_warm_within_their_bars() {
    let dir = tempfile::tempdir().unwrap();
    ryucad::server::init(dir.path(), None).unwrap();
    let mut s = Session::open(dir.path()).unwrap();
    plate(&mut s, "base", 10.0, json!({"spec": "M6x1.0-6H THRU"}));
    plate(
        &mut s,
        "top",
        5.0,
        json!({"diameter": 6.4, "depth": "through_all"}),
    );
    must(
        &mut s,
        "part.create",
        json!({"part": "frame", "kind": "assembly"}),
    );
    must(
        &mut s,
        "feature.add",
        json!({"part": "frame", "type": "instance", "id": "b", "of": "base", "fixed": true}),
    );
    must(
        &mut s,
        "feature.add",
        json!({"part": "frame", "type": "instance", "id": "t", "of": "top",
               "placement": {"origin": [0, 0, 10]}}),
    );
    // The parts rebuilt and their holes listed first, so the cold time is
    // the joints' own.
    must(&mut s, "holes.list", json!({"part": "base"}));
    must(&mut s, "holes.list", json!({"part": "top"}));
    let t = Instant::now();
    let v = pool().install(|| must(&mut s, "fasteners.list", json!({"part": "frame"})));
    println!(
        "fasteners.list cold: {:.3} s ({})",
        t.elapsed().as_secs_f64(),
        machine()
    );
    assert_eq!(v["count"], 1000);
    assert!(
        v["joints"]
            .as_array()
            .unwrap()
            .iter()
            .all(|j| j.get("uncertain").is_none())
    );
    let s = Mutex::new(s);
    let (warm, _) = best(|| {
        must(
            &mut s.lock().unwrap(),
            "fasteners.list",
            json!({"part": "frame"}),
        )
    });
    let (check, v) = best(|| {
        must(
            &mut s.lock().unwrap(),
            "fasteners.check",
            json!({"part": "frame"}),
        )
    });
    println!(
        "fasteners.list warm: {warm:.4} s, fasteners.check warm: {check:.4} s ({})",
        machine()
    );
    assert_eq!(
        v["findings"].as_array().unwrap().len(),
        1000,
        "every joint unfastened"
    );
    assert!(
        warm <= 0.1 * slack(),
        "fasteners.list warm {warm:.4} s, bar 0.1 s"
    );
    assert!(
        check <= 0.5 * slack(),
        "fasteners.check warm {check:.4} s, bar 0.5 s"
    );
}
