//! Design 1529's bars for sketch text (plan 55.C), on rayon's own pool
//! (the machine's cores, as a session runs). A 100-character label is
//! laid out and united in under 20 ms; `sketch.get` gives its bounds (and
//! its polylines) in under 30 ms on a warm session. `MERRY CHRISTMAS`
//! embossed on a plate rebuilds cold in under 500 ms. The label engraved
//! rebuilds cold in under 3 s, and warm in under 50 ms after an unrelated
//! parameter changes. The bar for the same label with every glyph
//! overlapping its neighbour (100 ms) is ryukei's
//! `unite_glyphs::the_overlapping_label_unites_within_its_bar`. With
//! `RYUCAD_BARS=1` the bars are asserted as they are, else ten times
//! looser. Every timing names the machine. Release builds only.
//!
//! `RYUCAD_BARS=1 cargo test -p ryucad --release --test text_bar -- --nocapture`

mod common;

use common::must;
use ryucad::doc::id::Id;
use ryucad::session::Session;
use serde_json::{Value, json};
use std::time::Instant;

/// How much looser than recorded the bars are: ten times without
/// `RYUCAD_BARS`.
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

/// The best of three runs of `f`, in seconds, and what the last returned.
fn best<T>(mut f: impl FnMut() -> T) -> (f64, T) {
    let mut fastest = f64::INFINITY;
    let mut last = None;
    for _ in 0..3 {
        let t = Instant::now();
        let out = f();
        fastest = fastest.min(t.elapsed().as_secs_f64());
        last = Some(out);
    }
    (fastest, last.expect("three runs"))
}

/// A 100-character label: capitals, lower case, digits and punctuation,
/// on one line, no glyph touching the next.
const LABEL: &str = "RYUCAD 55.C SKETCH TEXT: Lettering for agents, 0123456789 \
                     -- embossed, engraved & placed by numbers.";

fn p() -> Id {
    Id::parse("p", "part").unwrap()
}

fn id(s: &str) -> Id {
    Id::parse(s, "feature").unwrap()
}

/// Part `p` in millimetres: a 400 × 60 × 5 plate `b`, sketch `t` on its
/// top holding text `t1` of `text` (5 mm caps from (10, 30)), and extrude
/// `e` of it by `operation` into the plate.
fn plate(text: &str, operation: &str) -> (tempfile::TempDir, Session) {
    let (dir, mut s) = common::project();
    let add = |s: &mut Session, mut f: Value| {
        f["part"] = json!("p");
        must(s, "feature.add", f)
    };
    add(
        &mut s,
        json!({"type": "box", "id": "b", "params": {"x": 400, "y": 60, "z": 5}}),
    );
    add(
        &mut s,
        json!({"type": "sketch", "id": "t", "placement": {"origin": [0, 0, 5]}}),
    );
    must(
        &mut s,
        "sketch.edit",
        json!({"part": "p", "sketch": "t", "ops": [
            {"op": "add", "type": "text", "id": "t1", "text": text, "height": "5 mm",
             "at": [10, 30]}]}),
    );
    let mut e = json!({"type": "extrude", "id": "e", "sketch": "t", "operation": operation,
                       "targets": ["b"], "extent": {"type": "blind", "length": "0.6 mm"}});
    if operation == "cut" {
        e["reverse"] = json!(true);
    }
    add(&mut s, e);
    (dir, s)
}

#[test]
fn the_label_is_100_characters() {
    assert_eq!(LABEL.chars().count(), 100);
}

#[test]
#[cfg_attr(debug_assertions, ignore = "slow in a debug build")]
fn a_100_character_label_lays_out_and_unites_within_20_ms() {
    let (_d, s) = plate(LABEL, "join");
    let part = s.project().part(&p()).unwrap().clone();
    let Some(Ok(ryucad::doc::files::Feature::Sketch(sketch))) = part.features.get(&id("t")) else {
        unreachable!("sketch t")
    };
    let (secs, loops) = best(|| {
        let placed = ryucad::text::place_all(&p(), &id("t"), sketch, &part.fonts).unwrap();
        let t1 = &placed[&Id::parse("t1", "entity").unwrap()];
        ryucad::text::united(t1).unwrap().loops.len()
    });
    assert!(loops >= 80, "{loops} loops");
    println!(
        "100-character label laid out and united, {}: {:.1} ms ({loops} loops)",
        machine(),
        secs * 1e3
    );
    assert!(secs <= 0.02 * slack(), "{secs:.4} s");
}

#[test]
#[cfg_attr(debug_assertions, ignore = "slow in a debug build")]
fn sketch_get_gives_the_labels_bounds_within_30_ms_warm() {
    let (_d, mut s) = plate(LABEL, "join");
    let get = |s: &mut Session| must(s, "sketch.get", json!({"part": "p", "sketch": "t"}));
    get(&mut s);
    let (secs, v) = best(|| get(&mut s));
    let t1 = &v["entities"]["t1"];
    assert!(t1["bounds"]["sketch"].is_array(), "{t1}");
    assert!(t1["polylines"].as_array().unwrap().len() >= 80);
    println!(
        "sketch.get of the label, warm, {}: {:.1} ms",
        machine(),
        secs * 1e3
    );
    assert!(secs <= 0.03 * slack(), "{secs:.4} s");
}

/// The cold rebuild of `text` extruded by `operation`, its bar in
/// seconds: the best of three full rebuilds, nothing cached.
fn cold(text: &str, operation: &str, bar: f64, what: &str) {
    let (_d, s) = plate(text, operation);
    let part = s.project().part(&p()).unwrap().clone();
    let (secs, r) = best(|| ryucad::rebuild::rebuild_part(&part));
    assert_eq!(r.failed(), 0, "{:?}", r.features);
    println!("{what}, cold, {}: {:.0} ms", machine(), secs * 1e3);
    assert!(secs <= bar * slack(), "{secs:.3} s against {bar} s");
}

#[test]
#[cfg_attr(debug_assertions, ignore = "slow in a debug build")]
fn merry_christmas_embossed_rebuilds_cold_within_500_ms() {
    cold("MERRY CHRISTMAS", "join", 0.5, "MERRY CHRISTMAS embossed");
}

#[test]
#[cfg_attr(debug_assertions, ignore = "minutes in a debug build")]
fn the_label_engraved_rebuilds_cold_within_3_s() {
    cold(LABEL, "cut", 3.0, "the 100-character label engraved");
}

#[test]
#[cfg_attr(debug_assertions, ignore = "minutes in a debug build")]
fn the_label_engraved_rebuilds_warm_within_50_ms() {
    let (_d, mut s) = plate(LABEL, "cut");
    assert_eq!(s.rebuilt(&p()).unwrap().failed(), 0);
    // The best of three: each sets the parameter, then times the rebuild.
    let mut rebuild = f64::INFINITY;
    for n in 1..=3 {
        must(
            &mut s,
            "param.set",
            json!({"scope": "project", "parameters": {"spare": format!("{n} mm")}}),
        );
        let t = Instant::now();
        let failed = s.rebuilt(&p()).unwrap().failed();
        rebuild = rebuild.min(t.elapsed().as_secs_f64());
        assert_eq!(failed, 0);
    }
    println!(
        "the label engraved, warm (an unrelated parameter), {}: {:.1} ms",
        machine(),
        rebuild * 1e3
    );
    assert!(rebuild <= 0.05 * slack(), "{rebuild:.4} s");
}
