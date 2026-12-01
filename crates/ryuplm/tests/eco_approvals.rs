//! ECO approvals in a real Git repository, in process (plan 4.B): an ECO
//! under a priority rule merged with a signed attestation, unapproved,
//! self-approved with and without approvals.self, forged, revoked,
//! missing and moved; squash, merge and rebase merges; and the tip's
//! rules on an open ECO.

use ryupdm::attest::{self, Approval, Attestation, Outcome, Pull, RecordKind, TEST_SEED, User};
use ryuplm::proto::Request;
use serde_json::{Value, json};
use std::path::Path;
use std::process::Command;

fn git(root: &Path, args: &[&str]) -> String {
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
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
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

fn settings(root: &Path, approvals: Value) {
    ok(
        root,
        Request::SettingsEdit {
            change: ryuplm::settings::Change {
                approvals: Some(approvals),
                ..Default::default()
            },
            expected_revision: None,
        },
    );
}

/// The rules: a critical ECO needs dana; the test key trusted; `self` as
/// asked.
fn rules(self_on: bool) -> Value {
    let mut v = json!({"rules": [
        {"count": 1, "from": ["dana"], "parts": ["*"], "priority": ["critical"]}],
        "keys": {attest::test_key_id(): attest::hex(&attest::public_key(&TEST_SEED))}});
    if self_on {
        v["self"] = json!(true);
    }
    v
}

/// A catalogue on main with BRK-1 released and `rules(self_on)`, then a
/// critical ECO changing it on branch `thicker`, merged into main as `how`
/// asks (`merge`, `squash` or `rebase`). The ECO's ID.
fn implemented(root: &Path, self_on: bool, how: &str) -> String {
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
    settings(root, rules(self_on));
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
    git(root, &["checkout", "-q", "-b", "thicker"]);
    ok(
        root,
        Request::ItemEdit {
            item: "BRK-1".into(),
            fields: serde_json::from_value(json!({"description": "3 mm"})).unwrap(),
            unset: vec![],
            expected_revision: None,
        },
    );
    let id = new_eco(root, "ECO-00042", "critical");
    git(root, &["add", "-A"]);
    git(root, &["commit", "-q", "-m", "thicker"]);
    git(root, &["checkout", "-q", "main"]);
    match how {
        "merge" => {
            git(
                root,
                &["merge", "-q", "--no-ff", "thicker", "-m", "merge thicker"],
            );
        }
        "squash" => {
            git(root, &["merge", "-q", "--squash", "thicker"]);
            git(root, &["commit", "-q", "-m", "thicker (#7)"]);
        }
        "rebase" => {
            git(root, &["checkout", "-q", "thicker"]);
            git(root, &["rebase", "-q", "main"]);
            git(root, &["checkout", "-q", "main"]);
            git(root, &["merge", "-q", "--ff-only", "thicker"]);
        }
        _ => unreachable!(),
    }
    id
}

/// A new ECO of `priority` affecting BRK-1; its ID.
fn new_eco(root: &Path, number: &str, priority: &str) -> String {
    let e = ok(
        root,
        Request::EcoCreate {
            fields: serde_json::from_value(json!({"title": "Thicker", "priority": priority}))
                .unwrap(),
            number: Some(number.into()),
            next: None,
            request: None,
            expected_revision: None,
        },
    );
    let id = e["eco"]["id"].as_str().unwrap().to_owned();
    ok(
        root,
        Request::EcoAffect {
            eco: id.clone(),
            parts: vec!["BRK-1".into()],
            uncovered: false,
            against: None,
            dispositions: disp(),
            expected_revision: None,
        },
    );
    id
}

fn show(root: &Path, id: &str) -> Value {
    ok(root, Request::EcoShow { eco: id.into() })
}

fn approval(root: &Path, id: &str) -> Value {
    show(root, id)["approval"].clone()
}

/// What the service would sign for the ECO, from `eco show`'s answer:
/// approved by `by`, proposed by `proposer`; and its official commit.
fn attestation(
    root: &Path,
    id: &str,
    by: Option<(&User, bool)>,
    proposer: &User,
) -> (Attestation, String) {
    let s = show(root, id);
    let a = &s["approval"];
    let commit = s["implemented"]["commit"].as_str().unwrap().to_owned();
    let manifest: Value =
        serde_json::from_slice(&std::fs::read(root.join("ryuplm.json")).unwrap()).unwrap();
    let at = Attestation {
        approvals: by
            .map(|(u, by_self)| Approval {
                at: "2026-12-01T09:14:03Z".into(),
                commit: "1".repeat(40),
                github: u.clone(),
                review: 1,
                via: vec![],
                by_self,
            })
            .into_iter()
            .collect(),
        commit: commit.clone(),
        label: "ECO-00042".into(),
        missing: vec![],
        outcome: if by.is_some() {
            Outcome::Approved
        } else {
            Outcome::Unapproved
        },
        part: ryuplm::id::Id::parse(id, "part").unwrap(),
        project: ryuplm::id::ProjectId::parse(manifest["project"].as_str().unwrap()).unwrap(),
        proposed_by: proposer.clone(),
        pull: Some(Pull {
            number: 7,
            repo: "acme/items".into(),
        }),
        record: a["record"].as_str().unwrap().to_owned(),
        record_kind: RecordKind::Eco,
        rules: a["rules"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
            .map(|(i, r)| ryupdm::approvals::Rule::from_json(r, &format!("/rules/{i}")).unwrap())
            .collect(),
        rules_at: a["rules_at"].as_str().unwrap().to_owned(),
        signed_at: "2026-12-01T09:20:11Z".into(),
    };
    (at, commit)
}

fn tag_message(root: &Path, id: &str, message: &str, commit: &str) {
    std::fs::write(root.join(".git/ATTEST_MSG"), message).unwrap();
    git(
        root,
        &[
            "tag",
            "-f",
            "-a",
            "--cleanup=verbatim",
            "-F",
            ".git/ATTEST_MSG",
            &format!("ryupdm/{id}/eco/attestation"),
            commit,
        ],
    );
}

fn tag(root: &Path, id: &str, at: &Attestation, commit: &str) {
    tag_message(root, id, &attest::sign(at, &TEST_SEED), commit);
}

fn dana() -> User {
    User {
        id: 2,
        login: "dana".into(),
    }
}

fn erin() -> User {
    User {
        id: 3,
        login: "erin".into(),
    }
}

#[test]
fn an_eco_under_rules_is_missing_its_tag_until_the_service_signs_it() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().canonicalize().unwrap();
    let id = implemented(&root, false, "merge");
    let a = approval(&root, &id);
    assert_eq!(a["status"], "missing", "{a}");
    assert_eq!(a["tag"], format!("ryupdm/{id}/eco/attestation"));
    assert_eq!(a["self"], false);
    let c = check(&root);
    assert!(
        codes(&c).contains(&"eco_attestation_missing".to_owned()),
        "{c}"
    );
    // eco list gives the same.
    let l = ok(
        &root,
        Request::EcoList {
            state: Some("implemented".into()),
            priority: None,
            item: None,
        },
    );
    assert_eq!(l["ecos"][0]["approval"], a);
}

#[test]
fn an_approved_eco_verifies_and_check_is_quiet() {
    for how in ["merge", "squash", "rebase"] {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().canonicalize().unwrap();
        let id = implemented(&root, false, how);
        let (at, commit) = attestation(&root, &id, Some((&dana(), false)), &erin());
        tag(&root, &id, &at, &commit);
        let a = approval(&root, &id);
        assert_eq!(
            (&a["status"], &a["approvers"][0]["login"]),
            (&json!("approved"), &json!("dana")),
            "{how}: {a}"
        );
        let c = check(&root);
        assert!(
            !codes(&c)
                .iter()
                .any(|c| c.starts_with("eco_attestation") || c == "eco_unapproved"),
            "{how}: {c}"
        );
    }
}

#[test]
fn unapproved_forged_and_moved_tags_are_findings() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().canonicalize().unwrap();
    let id = implemented(&root, false, "merge");
    let (at, commit) = attestation(&root, &id, None, &erin());
    tag(&root, &id, &at, &commit);
    assert_eq!(approval(&root, &id)["status"], "unapproved");
    assert!(codes(&check(&root)).contains(&"eco_unapproved".to_owned()));
    // Forged: signed by a key nobody trusts.
    tag_message(&root, &id, &attest::sign(&at, &[8; 32]), &commit);
    let a = approval(&root, &id);
    assert_eq!(
        (&a["status"], &a["clause"]),
        (&json!("invalid"), &json!("unknown_key")),
        "{a}"
    );
    assert!(codes(&check(&root)).contains(&"eco_attestation_invalid".to_owned()));
    // Moved: the tag at the commit before.
    tag(&root, &id, &at, &format!("{commit}~1"));
    assert_eq!(approval(&root, &id)["clause"], "commit");
    // Lightweight, at the right commit: said so, not as another commit.
    git(
        &root,
        &[
            "tag",
            "-f",
            &format!("ryupdm/{id}/eco/attestation"),
            &commit,
        ],
    );
    assert_eq!(approval(&root, &id)["clause"], "lightweight");
}

#[test]
fn self_approval_holds_only_under_approvals_self() {
    for (self_on, want) in [(true, "approved"), (false, "invalid")] {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().canonicalize().unwrap();
        let id = implemented(&root, self_on, "squash");
        let (at, commit) = attestation(&root, &id, Some((&dana(), true)), &dana());
        tag(&root, &id, &at, &commit);
        let a = approval(&root, &id);
        assert_eq!(a["status"], want, "self {self_on}: {a}");
        assert_eq!(a["self"], self_on);
        if self_on {
            assert_eq!(a["approvers"][0]["self"], true);
        } else {
            assert_eq!(a["clause"], "self_not_allowed");
        }
    }
}

#[test]
fn an_open_eco_says_what_the_tip_requires() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().canonicalize().unwrap();
    implemented(&root, true, "merge");
    git(&root, &["checkout", "-q", "-b", "more"]);
    let low = new_eco(&root, "ECO-00043", "low");
    // No rule takes a low ECO: no approval.
    assert!(approval(&root, &low).is_null());
    ok(
        &root,
        Request::EcoEdit {
            eco: low.clone(),
            fields: serde_json::from_value(json!({"priority": "critical"})).unwrap(),
            unset: vec![],
            expected_revision: None,
        },
    );
    let a = approval(&root, &low);
    assert_eq!(
        (&a["required"], &a["self"]),
        (&json!(true), &json!(true)),
        "{a}"
    );
    assert_eq!(a["rules"][0]["priority"], json!(["critical"]));
    assert_eq!(
        a["record"].as_str().unwrap().len(),
        64,
        "the working file's BLAKE3"
    );
}

#[test]
fn a_revoked_key_proves_nothing() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().canonicalize().unwrap();
    let id = implemented(&root, false, "merge");
    let (at, commit) = attestation(&root, &id, Some((&dana(), false)), &erin());
    tag(&root, &id, &at, &commit);
    let mut r = rules(false);
    r["keys"][attest::test_key_id()] = json!({"key": attest::hex(&attest::public_key(&TEST_SEED)),
                                               "revoked": "2026-11-30"});
    settings(&root, r);
    git(&root, &["commit", "-qam", "revoke"]);
    assert_eq!(approval(&root, &id)["status"], "revoked");
    assert!(codes(&check(&root)).contains(&"eco_attestation_revoked".to_owned()));
}
