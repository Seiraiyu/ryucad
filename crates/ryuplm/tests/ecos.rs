//! ECOs in a real Git repository, in process: coverage against the
//! release branch, an ECO implemented by its merge, an earlier ECO
//! covering a later release, implemented ECOs refused changes, and a
//! base's eco.required judged even when the change turns it off.

use ryuplm::proto::Request;
use serde_json::{Value, json};
use std::path::Path;
use std::process::Command;

fn git(root: &Path, args: &[&str]) {
    let out = Command::new("git")
        .current_dir(root)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .env_remove("GIT_DIR")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn ask(root: &Path, req: Request) -> ryuplm::error::Result<Value> {
    ryuplm::server::handle_safely(&mut None, None, Some("agent"), root, req).map(|a| a.result)
}

fn ok(root: &Path, req: Request) -> Value {
    ask(root, req).unwrap_or_else(|e| panic!("{e:?}"))
}

/// `check`'s report: with errors it answers `check_failed`, the report in
/// its details.
fn check(root: &Path) -> Value {
    match ask(
        root,
        Request::Check {
            within: vec![],
            against: None,
            as_of: None,
        },
    ) {
        Ok(v) => v,
        Err(e) if e.code == ryuplm::error::Code::CheckFailed => e.details["report"].clone(),
        Err(e) => panic!("{e:?}"),
    }
}

fn codes(v: &Value) -> Vec<String> {
    v["faults"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["code"].as_str().unwrap().to_owned())
        .collect()
}

fn disp() -> ryuplm::ecos::Dispositions {
    ryuplm::ecos::Dispositions {
        stock: Some("use_as_is".into()),
        wip: Some("rework".into()),
        field: Some("use_as_is".into()),
        effectivity: Some("immediate".into()),
        notes: None,
    }
}

/// A catalogue on main with item BRK-1 released (proposed on a branch,
/// merged), and eco.required on.
fn released(root: &Path) {
    git(root, &["init", "-q", "-b", "main"]);
    ryuplm::server::init(root, None).unwrap();
    ok(
        root,
        Request::ItemCreate {
            fields: serde_json::from_value(json!({"name": "Bracket"})).unwrap(),
            number: Some("BRK-1".into()),
            next: None,
            expected_revision: None,
        },
    );
    ok(
        root,
        Request::SettingsEdit {
            change: ryuplm::settings::Change {
                eco_required: Some(true),
                ..Default::default()
            },
            expected_revision: None,
        },
    );
    git(root, &["add", "-A"]);
    git(root, &["commit", "-q", "-m", "catalogue"]);
    git(root, &["checkout", "-q", "-b", "rel"]);
    ok(
        root,
        Request::ReleasePropose {
            items: vec!["BRK-1".into()],
            all: false,
            dry_run: false,
            note: None,
            expected_revision: None,
        },
    );
    git(root, &["add", "-A"]);
    git(root, &["commit", "-q", "-m", "release BRK-1 A"]);
    git(root, &["checkout", "-q", "main"]);
    git(root, &["merge", "-q", "--no-ff", "rel", "-m", "merge rel"]);
}

#[test]
fn a_change_to_a_released_item_needs_an_eco_and_its_merge_implements_it() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().canonicalize().unwrap();
    released(&root);
    assert_eq!(
        check(&root).get("eco").map(|e| e["uncovered"].clone()),
        Some(json!(0))
    );
    // A change on a branch: uncovered.
    git(&root, &["checkout", "-q", "-b", "thicker"]);
    ok(
        &root,
        Request::ItemEdit {
            item: "BRK-1".into(),
            fields: serde_json::from_value(json!({"description": "3 mm"})).unwrap(),
            unset: vec![],
            expected_revision: None,
        },
    );
    let c = check(&root);
    assert!(codes(&c).contains(&"eco_uncovered".to_owned()), "{c}");
    assert_eq!(c["errors"], 1, "{c}");
    let e = ok(
        &root,
        Request::EcoCheck {
            against: None,
            within: vec![],
        },
    );
    assert_eq!(e["base"]["rev"], "main");
    assert_eq!(e["changes"][0]["changes"], json!(["file"]));
    assert_eq!(e["uncovered"], 1);
    // An ECO covers it.
    let eco = ok(
        &root,
        Request::EcoCreate {
            fields: ryuplm::ecos::New {
                title: Some("Thicker bracket".into()),
                ..Default::default()
            },
            number: None,
            next: Some(String::new()),
            request: None,
            expected_revision: None,
        },
    )["eco"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    ok(
        &root,
        Request::EcoAffect {
            eco: eco.clone(),
            parts: vec![],
            uncovered: true,
            against: None,
            dispositions: disp(),
            expected_revision: None,
        },
    );
    let c = check(&root);
    assert_eq!(c["errors"], 0, "{c}");
    assert_eq!(c["eco"]["ecos"], json!([eco]));
    // Turning eco.required off in the same change doesn't spare it.
    ok(
        &root,
        Request::SettingsEdit {
            change: ryuplm::settings::Change {
                eco_required: Some(false),
                ..Default::default()
            },
            expected_revision: None,
        },
    );
    ok(
        &root,
        Request::EcoUnaffect {
            eco: eco.clone(),
            parts: vec!["BRK-1".into()],
            expected_revision: None,
        },
    );
    assert!(codes(&check(&root)).contains(&"eco_uncovered".to_owned()));
    ok(
        &root,
        Request::EcoAffect {
            eco: eco.clone(),
            parts: vec!["BRK-1".into()],
            uncovered: false,
            against: None,
            dispositions: disp(),
            expected_revision: None,
        },
    );
    ok(
        &root,
        Request::SettingsEdit {
            change: ryuplm::settings::Change {
                eco_required: Some(true),
                ..Default::default()
            },
            expected_revision: None,
        },
    );
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-q", "-m", "thicker bracket, ECO-00001"]);
    git(&root, &["checkout", "-q", "main"]);
    git(
        &root,
        &["merge", "-q", "--no-ff", "thicker", "-m", "merge thicker"],
    );
    let shown = ok(&root, Request::EcoShow { eco: eco.clone() });
    assert_eq!(shown["state"], "implemented");
    let tip = String::from_utf8(
        Command::new("git")
            .current_dir(&root)
            .args(["rev-parse", "HEAD"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    assert_eq!(shown["implemented"]["commit"], tip.trim());
    // Implemented: refused, through ryuplm and the commit guard.
    let e = ask(
        &root,
        Request::EcoEdit {
            eco: eco.clone(),
            fields: ryuplm::ecos::New {
                title: Some("x".into()),
                ..Default::default()
            },
            unset: vec![],
            expected_revision: None,
        },
    )
    .unwrap_err();
    assert_eq!(e.code, ryuplm::error::Code::EcoImplementedChanged);
    // A later release of the item is covered by that ECO.
    git(&root, &["checkout", "-q", "-b", "rel-b"]);
    ok(
        &root,
        Request::ReleasePropose {
            items: vec!["BRK-1".into()],
            all: false,
            dry_run: false,
            note: None,
            expected_revision: None,
        },
    );
    let e = ok(
        &root,
        Request::EcoCheck {
            against: None,
            within: vec![],
        },
    );
    assert_eq!(e["changes"][0]["changes"], json!(["release"]));
    assert_eq!(e["changes"][0]["earlier"], json!(eco));
    assert_eq!(e["uncovered"], 0);
    let h = ok(
        &root,
        Request::ItemHistory {
            item: "BRK-1".into(),
        },
    );
    assert_eq!(h["implemented"][0]["eco"], json!(eco));
}

#[test]
fn work_before_the_first_release_needs_no_eco() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().canonicalize().unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    ryuplm::server::init(&root, None).unwrap();
    ok(
        &root,
        Request::SettingsEdit {
            change: ryuplm::settings::Change {
                eco_required: Some(true),
                ..Default::default()
            },
            expected_revision: None,
        },
    );
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-q", "-m", "catalogue"]);
    git(&root, &["checkout", "-q", "-b", "new"]);
    ok(
        &root,
        Request::ItemCreate {
            fields: Default::default(),
            number: Some("NEW-1".into()),
            next: None,
            expected_revision: None,
        },
    );
    ok(
        &root,
        Request::ReleasePropose {
            items: vec!["NEW-1".into()],
            all: false,
            dry_run: false,
            note: None,
            expected_revision: None,
        },
    );
    let c = check(&root);
    assert_eq!(c["errors"], 0, "{c}");
    assert_eq!(c["eco"]["changes"], 0);
}

/// A catalogue whose settings hold what only ryuplm reads (eco.required,
/// a rule with priority) still has its release rules read at the tip:
/// ryupdm's history reads ryupdm.json as ryuplm, not as ryucad (plan 4.B,
/// Task 6).
#[test]
fn ryuplms_own_settings_keep_release_rules_read() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().canonicalize().unwrap();
    released(&root);
    let rules = json!({"rules": [
        {"count": 1, "from": ["alice"], "parts": ["*"]},
        {"count": 1, "from": ["alice"], "parts": ["*"], "priority": ["*"]}]});
    ok(
        &root,
        Request::SettingsEdit {
            change: ryuplm::settings::Change {
                approvals: Some(rules),
                ..Default::default()
            },
            expected_revision: None,
        },
    );
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-q", "-m", "rules"]);
    let mut s = ryuplm::session::Session::open(&root).unwrap();
    let (_, r) = ryuplm::release::history(&mut s).unwrap();
    let a = r
        .tip_approvals
        .expect("the tip's settings read as ryuplm reads them");
    assert_eq!(a.rules.len(), 2);
    let part = ryuplm::id::Id::parse("p", "part").unwrap();
    assert_eq!(a.applicable(&part).len(), 1, "the release rule only");
}
