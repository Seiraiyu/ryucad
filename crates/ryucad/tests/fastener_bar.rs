//! Design 1500's bars for fastener joints (plan 50.A), on one thread: on
//! the 28.D hole bar's 400 × 250 plate tapped M6 in a 40 × 25 pattern,
//! capped by a plate with the same pattern of ⌀6.4 holes, `fasteners.list`
//! answers its 1,000 joints within 0.1 s warm (listed once already) and
//! `fasteners.check` within 0.5 s warm. `fasteners.place --all` (plan
//! 50.B) writes their one seed and a following pattern within 1 s, and
//! `--no-pattern` through to nuts with washers on a 20 × 5 pattern, 100
//! stacks (300 instances and their mates), within 60 s, each warm (the
//! joints listed once already). Design 1500's 1,000 unpatterned stacks
//! place within 30 s, the top plate fixed: with the plate free the closing
//! solve is cubic (#2729). That one runs with `RYUCAD_BARS=1` only.
//! With `RYUCAD_BARS=1` the bars are
//! asserted as they are, else ten times looser. Every timing names the
//! machine. Release builds only.
//!
//! `RYUCAD_BARS=1 cargo test -p ryucad --release --test fastener_bar -- --nocapture`

mod common;

use common::must;
use ryucad::session::Session;
use serde_json::{Value, json};
use std::path::Path;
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
/// point at (5, 5), hole `h` there with `fields`, and a `grid` pattern of
/// it 10 mm apart.
fn plate(s: &mut Session, id: &str, z: f64, fields: Value, grid: (u32, u32)) {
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
               "direction": "x", "spacing": 10, "count": grid.0,
               "direction2": "y", "spacing2": 10, "count2": grid.1}),
    );
}

/// The 28.D plate tapped M6 through (`base`) under a plate of the same
/// pattern of `top`'s hole `fields`, in assembly `frame`, both holed in
/// a `grid` pattern.
fn plates(top: Value, base: Value, grid: (u32, u32)) -> (tempfile::TempDir, Session) {
    let dir = tempfile::tempdir().unwrap();
    ryucad::server::init(dir.path(), None).unwrap();
    let mut s = Session::open(dir.path()).unwrap();
    plate(&mut s, "base", 10.0, base, grid);
    plate(&mut s, "top", 5.0, top, grid);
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
    (dir, s)
}

/// `⌀6.4` through, capping an M6 tapped plate.
fn project_with_plates() -> (tempfile::TempDir, Session) {
    plates(
        json!({"diameter": 6.4, "depth": "through_all"}),
        json!({"spec": "M6x1.0-6H THRU"}),
        (40, 25),
    )
}

/// Both plates through for an ISO 4762 M6, `top`'s holes naming it, in
/// a `grid` pattern.
fn through_plates(grid: (u32, u32)) -> (tempfile::TempDir, Session) {
    plates(
        json!({"form": "simple", "depth": "through_all",
               "fastener": {"standard": "iso4762", "size": "M6"}}),
        json!({"diameter": 6.4, "depth": "through_all"}),
        grid,
    )
}

/// components.json: ACME M6 socket heads 6 to 30 mm, an HN M6 hex nut
/// and an FW M6 flat washer.
fn write_table(dir: &Path) {
    let v = json!({"format": 2, "kind": "ryucad.components", "series": {
        "ACME": {"family": "socket_head_screw", "sizes": {"M6": {"thread": "iso_metric:M6",
            "lengths": ["6 mm", "8 mm", "10 mm", "12 mm", "16 mm", "20 mm", "25 mm", "30 mm"],
            "head_diameter": "10 mm", "head_height": "6 mm",
            "socket_across_flats": "5 mm", "socket_depth": "3 mm"}}},
        "HN": {"family": "hex_nut", "sizes": {"M6": {"thread": "iso_metric:M6",
            "across_flats": "10 mm", "height": "5.2 mm"}}},
        "FW": {"family": "washer", "sizes": {"M6": {"thread": "iso_metric:M6",
            "inner_diameter": "6.4 mm", "outer_diameter": "12 mm", "thickness": "1.6 mm"}}}}});
    std::fs::write(
        dir.join("components.json"),
        serde_json::to_string_pretty(&v).unwrap(),
    )
    .unwrap();
}

/// The parts rebuilt, their holes and the joints listed, so a timing is
/// the call's own.
fn warm(s: &mut Session) {
    must(s, "holes.list", json!({"part": "base"}));
    must(s, "holes.list", json!({"part": "top"}));
    must(s, "fasteners.list", json!({"part": "frame"}));
}

/// One run of `f`, in seconds, and what it returned. A write can't be
/// repeated in place, so it is timed once.
fn once<T>(f: impl FnOnce() -> T) -> (f64, T) {
    let t = Instant::now();
    let out = f();
    (t.elapsed().as_secs_f64(), out)
}

#[test]
#[cfg_attr(debug_assertions, ignore = "minutes in a debug build")]
fn a_thousand_joints_place_as_one_write_within_their_bars() {
    let pool = pool();
    pool.install(|| {
        let (dir, mut s) = project_with_plates();
        write_table(dir.path());
        warm(&mut s);
        let (t, v) = once(|| {
            must(
                &mut s,
                "fasteners.place",
                json!({"part": "frame", "all": true, "screw": "ACME"}),
            )
        });
        assert_eq!(v["placed"].as_array().unwrap().len(), 1, "one seed");
        assert_eq!(v["placed"][0]["count"], 1000);
        println!(
            "fasteners.place --all (patterned): {t:.3} s ({})",
            machine()
        );
        assert!(
            t <= 1.0 * slack(),
            "fasteners.place --all {t:.3} s, bar 1 s"
        );

        let (dir, mut s) = through_plates((20, 5));
        write_table(dir.path());
        warm(&mut s);
        let (t, v) = once(|| {
            must(
                &mut s,
                "fasteners.place",
                json!({"part": "frame", "all": true, "screw": "ACME", "nut": "HN",
                       "washer": "FW", "no_pattern": true}),
            )
        });
        assert_eq!(v["placed"].as_array().unwrap().len(), 100);
        assert_eq!(v["placed"][0]["pieces"].as_array().unwrap().len(), 3);
        println!(
            "fasteners.place --all --no-pattern (100 stacks, 300 instances): {t:.3} s ({})",
            machine()
        );
        assert!(
            t <= 60.0 * slack(),
            "fasteners.place --no-pattern {t:.3} s, bar 60 s (100 stacks)"
        );
    });
}

/// Design 1500's 1,000 stacks, each piece its own instance and mate, the
/// top plate fixed, within 30 s (#1931). Only with `RYUCAD_BARS`.
#[test]
#[cfg_attr(debug_assertions, ignore = "minutes in a debug build")]
fn a_thousand_stacks_with_no_pattern_place_within_their_bar() {
    if std::env::var_os("RYUCAD_BARS").is_none() {
        eprintln!("skipped: a bar judged with RYUCAD_BARS=1");
        return;
    }
    pool().install(|| {
        let (dir, mut s) = through_plates((40, 25));
        must(
            &mut s,
            "feature.edit",
            json!({"part": "frame", "id": "t", "fixed": true}),
        );
        write_table(dir.path());
        warm(&mut s);
        let (t, v) = once(|| {
            must(
                &mut s,
                "fasteners.place",
                json!({"part": "frame", "all": true, "screw": "ACME", "nut": "HN",
                       "washer": "FW", "no_pattern": true}),
            )
        });
        assert_eq!(v["placed"].as_array().unwrap().len(), 1000);
        println!(
            "fasteners.place --all --no-pattern (1,000 stacks, the top plate fixed): {t:.3} s ({})",
            machine()
        );
        assert!(
            t <= 30.0,
            "fasteners.place --no-pattern {t:.3} s, bar 30 s (1,000 stacks, the top plate fixed)"
        );
    });
}

#[test]
#[cfg_attr(debug_assertions, ignore = "minutes in a debug build")]
fn a_thousand_joints_list_and_check_warm_within_their_bars() {
    let (_dir, mut s) = project_with_plates();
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
