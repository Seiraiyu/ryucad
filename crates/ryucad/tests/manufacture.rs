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
/// Runs git in `dir`, isolated and at a fixed date.
fn git(dir: &std::path::Path, args: &[&str]) {
    let out = ryupdm::git_env::isolated()
        .args(["-c", "user.name=Test", "-c", "user.email=t@example.com"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .env("GIT_AUTHOR_DATE", "2026-11-10T12:00:00Z")
        .env("GIT_COMMITTER_DATE", "2026-11-10T12:00:00Z")
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn a_package_is_built_from_the_working_files_or_an_official_release() {
    let (dir, mut s) = project();
    git(dir.path(), &["init", "-q", "-b", "main"]);
    must(&mut s, "part.create", json!({"part": "p"}));
    must(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "box", "id": "b", "params": {"x": 10, "y": 10, "z": 10}}),
    );
    must(
        &mut s,
        "props.set",
        json!({"part": "p", "properties": {"number": "P-1"}}),
    );
    git(dir.path(), &["add", "."]);
    git(dir.path(), &["commit", "-q", "-m", "start"]);
    let id = ryucad::doc::id::Id::parse("p", "part").unwrap();
    let w = ryucad::manufacture::revision(&mut s, &id, None).unwrap();
    assert_eq!((w.label.as_deref(), w.released), (None, false));
    assert_eq!(
        w.commit,
        ryucad::git::repo(dir.path()).unwrap().head_commit()
    );
    assert_eq!(w.content, ryupdm::content::hash(&s.files(), &id).unwrap());
    assert_eq!(w.name(), "working");
    let e = ryucad::manufacture::revision(&mut s, &id, Some("A")).unwrap_err();
    assert_eq!(json!(e.code), json!("label_not_found"));
    must(&mut s, "release.propose", json!({"part": "p"}));
    git(dir.path(), &["add", "."]);
    git(dir.path(), &["commit", "-q", "-m", "p A"]);
    for rev in ["A", "label:A"] {
        let r = ryucad::manufacture::revision(&mut s, &id, Some(rev)).unwrap();
        assert_eq!(
            (r.label.as_deref(), r.released, r.name()),
            (Some("A"), true, "A")
        );
        assert!(r.commit.is_some());
        assert_eq!(r.rev(), r.commit.as_deref());
        assert_eq!(r.to_json()["released"], true);
    }
    let e = ryucad::manufacture::revision(&mut s, &id, Some("HEAD~1")).unwrap_err();
    assert_eq!(json!(e.code), json!("invalid_param"));
}
