//! Plan 1850's bars for `mfg check`: a part checked for the first time in
//! under a second and again, unchanged, in under 50 ms, on ryumfg's seeded
//! block, the gearbox housing and NIST's FTC-10. Opening the project and
//! rebuilding the part aren't counted. With `RYUCAD_BARS=1` the bars are
//! asserted as they are, else ten times looser. Release builds only: a
//! debug build takes minutes.
//!
//! `RYUCAD_BARS=1 cargo test -p ryucad --release --test mfg_bar -- --nocapture`

mod common;

use common::{call, must, project};
use ryucad::session::Session;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::time::Instant;

const FIRST: f64 = 1.0;
const AGAIN: f64 = 0.05;

/// How much looser than recorded the bars are.
fn slack() -> f64 {
    match std::env::var_os("RYUCAD_BARS").is_some() {
        true => 1.0,
        false => 10.0,
    }
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus")
}

/// A check's seconds, whatever it finds.
fn check(s: &mut Session, part: &str) -> f64 {
    let ask = json!({"part": part, "process": "cnc", "method": "milled"});
    let t = Instant::now();
    if let Err(e) = call(s, "mfg.check", ask) {
        assert_eq!(json!(e.code), "check_failed", "{part}: {e:?}");
    }
    t.elapsed().as_secs_f64()
}

#[test]
#[cfg_attr(debug_assertions, ignore = "a release bar")]
fn a_part_is_checked_in_a_second_and_again_in_no_time() {
    let mut late = Vec::new();
    let mut time = |s: &mut Session, part: &str| {
        // The body and its rows are there before the clock starts.
        must(s, "holes.list", json!({"part": part}));
        let (first, again) = (check(s, part), check(s, part));
        println!("{part}: {first:.3} s, again {:.1} ms", again * 1e3);
        if first > FIRST * slack() || again > AGAIN * slack() {
            late.push(part.to_owned());
        }
    };
    let mut s = Session::open(&root().join("mfg-parts")).unwrap();
    time(&mut s, "block-bad");
    let mut s = Session::open(&root().join("gearbox")).unwrap();
    time(&mut s, "housing");
    let (_dir, mut s) = project();
    let file = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../ryustep/tests/corpus")
        .read_dir()
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.to_string_lossy().contains("ftc_10"))
        .expect("NIST's FTC-10");
    must(
        &mut s,
        "import",
        json!({"path": file, "part": "ftc10", "solid": true}),
    );
    time(&mut s, "ftc10");
    assert!(late.is_empty(), "over the bar: {late:?}");
}
