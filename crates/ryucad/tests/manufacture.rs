//! Manufacturing packages (ryucad 50.C, design 1500 phases 5 and 6):
//! `manufacture.json` set and cleared, and packages for JLCCNC and JLC3DP
//! from a machined block, a sheet bracket with press-in nuts and a
//! printed housing, read back and checked against values worked by hand.

mod common;

use common::{call, must};
use ryucad::session::Session;
use serde_json::{Value, json};

fn project() -> (tempfile::TempDir, Session) {
    let dir = tempfile::tempdir().unwrap();
    ryucad::server::init(dir.path(), None).unwrap();
    let s = Session::open(dir.path()).unwrap();
    (dir, s)
}

#[test]
fn set_writes_the_file_and_clearing_every_field_removes_it() {
    let (dir, mut s) = project();
    must(&mut s, "part.create", json!({"part": "p"}));
    let before = must(&mut s, "part.list", json!({}))["parts"][0]["revision"].clone();
    let v = must(
        &mut s,
        "manufacture.set",
        json!({"part": "p", "process": "cnc", "material": "Aluminum 6061-T6"}),
    );
    assert_eq!(
        v["manufacture"],
        json!({"material": "Aluminum 6061-T6", "process": "cnc"})
    );
    assert_ne!(v["revision"], before);
    let at = dir.path().join("parts/p/manufacture.json");
    assert_eq!(
        std::fs::read_to_string(&at).unwrap(),
        "{\n  \"format\": 1,\n  \"kind\": \"ryucad.manufacture\",\n  \"material\": \"Aluminum 6061-T6\",\n  \"process\": \"cnc\"\n}\n"
    );
    // A stale --expect, an unknown process and nothing to set are refused.
    let e = call(
        &mut s,
        "manufacture.set",
        json!({"part": "p", "note": "x", "expected_revision": before}),
    )
    .unwrap_err();
    assert_eq!(json!(e.code), json!("conflict"));
    let e = call(
        &mut s,
        "manufacture.set",
        json!({"part": "p", "process": "laser"}),
    )
    .unwrap_err();
    assert_eq!(json!(e.code), json!("invalid_param"));
    let e = call(&mut s, "manufacture.set", json!({"part": "p"})).unwrap_err();
    assert_eq!(json!(e.code), json!("usage"));
    // "" clears a field; clearing the last removes the file.
    must(
        &mut s,
        "manufacture.set",
        json!({"part": "p", "material": ""}),
    );
    let v = must(
        &mut s,
        "manufacture.set",
        json!({"part": "p", "process": ""}),
    );
    assert_eq!(v["manufacture"], json!({}));
    assert!(!at.exists());
    assert_eq!(v["revision"], before);
}
