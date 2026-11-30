//! `ryuplm review` against a stand-in service: the branch's pull request
//! found, status and threads read, a comment pinned to an item reference,
//! approvals, Merge in asked, refusals as review codes.

use assert_cmd::Command;
use ryu_review::testing::{Fake, json};
use serde_json::{Value, json as j};
use std::path::Path;

fn git(root: &Path, args: &[&str]) {
    let out = std::process::Command::new("git")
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

fn ryuplm(root: &Path, url: &str, args: &[&str]) -> (i32, Value) {
    let out = Command::cargo_bin("ryuplm")
        .unwrap()
        .current_dir(root)
        .env("RYUPLM_NO_DAEMON", "1")
        .env("RYUPLM_CONFIG_DIR", root.with_file_name("config"))
        .env("RYUPLM_REVIEW_URL", url)
        .env("RYUPLM_REVIEW_TOKEN", "tok")
        .env("RYUPLM_ID_SEED", "review")
        .args(args)
        .output()
        .unwrap();
    (
        out.status.code().unwrap(),
        serde_json::from_slice(&out.stdout).unwrap(),
    )
}

/// A catalogue with one item, committed on a branch of a clone whose
/// origin is a GitHub repository. Its folder and the item's ID.
fn catalogue(dir: &Path) -> (std::path::PathBuf, String) {
    let root = dir.join("repo");
    std::fs::create_dir_all(&root).unwrap();
    let root = root.canonicalize().unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    let (code, v) = ryuplm(&root, "http://127.0.0.1:9", &["init"]);
    assert_eq!(code, 0, "{v}");
    let (code, v) = ryuplm(&root, "http://127.0.0.1:9", &["item", "create", "KIT-1"]);
    assert_eq!(code, 0, "{v}");
    let id = v["result"]["item"]["id"].as_str().unwrap().to_owned();
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-q", "-m", "a kit"]);
    git(&root, &["checkout", "-q", "-b", "feature/kit"]);
    git(
        &root,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/acme/items.git",
        ],
    );
    (root, id)
}

#[test]
fn review_against_a_fake_service() {
    let dir = tempfile::tempdir().unwrap();
    let (root, id) = catalogue(dir.path());
    let reference = format!("item/{id}");
    let fake = Fake::start(vec![
        json(
            "GET",
            "/api/v1/repos/acme/items/pulls?branch=feature%2Fkit",
            200,
            j!({"pulls": [{"number": 4}]}),
        ),
        json(
            "GET",
            "/api/v1/repos/acme/items/pulls/4",
            200,
            j!({"checks": {"ryuplm / check": "success"}}),
        ),
        json(
            "GET",
            "/api/v1/repos/acme/items/pulls/4/threads?state=open",
            200,
            j!({"threads": []}),
        ),
        json(
            "POST",
            "/api/v1/repos/acme/items/pulls/4/threads",
            201,
            j!({"id": "t1", "ref": reference}),
        ),
        json("POST", "/api/v1/threads/t1/comments", 201, j!({"id": "c2"})),
        json(
            "POST",
            "/api/v1/threads/t1/resolve",
            200,
            j!({"id": "t1", "state": "resolved"}),
        ),
        json(
            "POST",
            "/api/v1/threads/t1/reopen",
            200,
            j!({"id": "t1", "state": "open"}),
        ),
        json(
            "GET",
            "/api/v1/repos/acme/items/pulls/4/approvals",
            200,
            j!({"records": []}),
        ),
        json(
            "POST",
            "/api/v1/repos/acme/items/pulls/4/merge-in",
            409,
            j!({"error": {"code": "merge_unavailable", "message": "conflicts",
                          "details": {"reason": "conflicts"}}}),
        ),
    ]);
    let review = |args: &[&str]| {
        let mut all = vec!["review"];
        all.extend_from_slice(args);
        ryuplm(&root, &fake.url, &all)
    };
    let (code, v) = review(&["status"]);
    assert_eq!(
        (code, &v["result"]["pull"], &v["result"]["repo"]),
        (0, &j!(4), &j!("acme/items")),
        "{v}"
    );
    assert_eq!(v["result"]["checks"]["ryuplm / check"], "success");
    let (code, v) = review(&["threads", "--open"]);
    assert_eq!(code, 0, "{v}");
    let (code, v) = review(&["comment", &reference, "why two?"]);
    assert_eq!((code, &v["result"]["id"]), (0, &j!("t1")), "{v}");
    for args in [
        vec!["reply", "t1", "because"],
        vec!["resolve", "t1"],
        vec!["reopen", "t1"],
        vec!["approvals"],
    ] {
        let (code, v) = review(&args);
        assert_eq!(code, 0, "{args:?}: {v}");
    }
    let (code, v) = review(&["update"]);
    assert_eq!(
        (code, &v["error"]["code"]),
        (1, &j!("review_merge_unavailable")),
        "{v}"
    );
    // A reference that isn't one is refused here, before the service.
    let (code, v) = review(&["comment", "sheet:1", "x"]);
    assert_eq!(
        (code, &v["error"]["code"]),
        (1, &j!("invalid_param")),
        "{v}"
    );
    let seen = fake.seen.lock().unwrap();
    assert!(seen.iter().all(|s| s.auth.as_deref() == Some("Bearer tok")));
    let posted = seen
        .iter()
        .find(|s| s.method == "POST" && s.path.ends_with("/threads"))
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&posted.body).unwrap(),
        j!({"ref": reference, "body": "why two?"})
    );
    assert!(!seen.iter().any(|s| s.body.contains("sheet:1")));
}

#[test]
fn review_needs_a_github_clone() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let (code, v) = ryuplm(&root, "http://127.0.0.1:9", &["review", "status"]);
    assert_eq!(
        (code, &v["error"]["code"]),
        (1, &j!("not_a_git_repo")),
        "{v}"
    );
}

#[test]
fn where_used_across_the_organization_asks_the_service() {
    let dir = tempfile::tempdir().unwrap();
    let (root, id) = catalogue(dir.path());
    let manifest: Value =
        serde_json::from_slice(&std::fs::read(root.join("ryuplm.json")).unwrap()).unwrap();
    let project = manifest["project"].as_str().unwrap().to_owned();
    let path = format!("/api/v1/where-used?project={project}&item={id}");
    let fake = Fake::start(vec![json(
        "GET",
        &path,
        200,
        j!({"schema": 1, "item": id, "working": [{"parent": "0000000000009", "repo": "acme/kits"}], "released": []}),
    )]);
    // By number: the item is found here, and asked for by its ID.
    let (code, v) = ryuplm(&root, &fake.url, &["where-used", "KIT-1", "--org"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["result"]["working"][0]["repo"], "acme/kits");
    let seen = fake.seen.lock().unwrap();
    assert_eq!(seen[0].path, path);
    assert_eq!(seen[0].auth.as_deref(), Some("Bearer tok"));
    drop(seen);
    // Another schema is refused, never half read.
    let two = Fake::start(vec![json("GET", &path, 200, j!({"schema": 2}))]);
    let (code, v) = ryuplm(&root, &two.url, &["where-used", &id, "--org"]);
    // review_failed is not the agent's fault: exit 4 (Code::exit_code).
    assert_eq!(
        (code, &v["error"]["code"]),
        (4, &j!("review_failed")),
        "{v}"
    );
    // --org asks the service only: the local flags don't go with it.
    let (code, v) = ryuplm(
        &root,
        &fake.url,
        &["where-used", "KIT-1", "--org", "--working"],
    );
    assert_eq!((code, &v["error"]["code"]), (2, &j!("usage")), "{v}");
}

#[test]
fn review_eco_asks_by_eco_or_by_pull_request() {
    let dir = tempfile::tempdir().unwrap();
    let (root, _) = catalogue(dir.path());
    let (code, v) = ryuplm(
        &root,
        "http://127.0.0.1:9",
        &[
            "eco",
            "create",
            "--title",
            "Thicker",
            "--number",
            "ECO-00042",
        ],
    );
    assert_eq!(code, 0, "{v}");
    let eco = v["result"]["eco"]["id"].as_str().unwrap().to_owned();
    let fake = Fake::start(vec![
        json(
            "GET",
            &format!("/api/v1/repos/acme/items/changes/{eco}"),
            200,
            // Each `closes` entry with its request's title and state, as
            // the service gives them (design 1063): passed through as given.
            j!({"schema": 1, "eco": {"id": eco, "state": "draft",
                "closes": [{"issue": "#12", "title": "Bracket cracks", "state": "planned"}]}}),
        ),
        json(
            "GET",
            "/api/v1/repos/acme/items/pulls/4/ecos",
            200,
            j!({"schema": 1, "ecos": [{"id": eco, "still_needed": []}]}),
        ),
        json(
            "GET",
            "/api/v1/repos/acme/items/pulls?branch=feature%2Fkit",
            200,
            j!({"pulls": [{"number": 4}]}),
        ),
        json(
            "GET",
            "/api/v1/repos/acme/items/pulls/5/ecos",
            200,
            j!({"schema": 2}),
        ),
    ]);
    let review = |args: &[&str]| {
        let mut all = vec!["review", "eco"];
        all.extend_from_slice(args);
        ryuplm(&root, &fake.url, &all)
    };
    let (code, v) = review(&["ECO-00042"]);
    assert_eq!(
        (code, &v["result"]["eco"]["state"]),
        (0, &j!("draft")),
        "{v}"
    );
    assert_eq!(v["result"]["eco"]["closes"][0]["state"], "planned", "{v}");
    let (code, v) = review(&["4"]);
    assert_eq!((code, &v["result"]["pull"]), (0, &j!(4)), "{v}");
    let (code, v) = review(&[]);
    assert_eq!((code, &v["result"]["ecos"][0]["id"]), (0, &j!(eco)), "{v}");
    let (code, v) = review(&["5"]);
    assert_eq!(
        (code, &v["error"]["code"]),
        (4, &j!("review_failed")),
        "{v}"
    );
    let (code, v) = review(&["ECO-9"]);
    assert_eq!(
        (code, &v["error"]["code"]),
        (1, &j!("invalid_param")),
        "{v}"
    );
}

#[test]
fn review_changes_lists_the_repositorys_or_the_organizations() {
    let dir = tempfile::tempdir().unwrap();
    let (root, _) = catalogue(dir.path());
    let fake = Fake::start(vec![
        json(
            "GET",
            "/api/v1/repos/acme/items/changes?state=draft&priority=critical",
            200,
            j!({"schema": 1, "ecos": []}),
        ),
        json(
            "GET",
            "/api/v1/repos/acme/items/changes",
            200,
            j!({"schema": 1, "ecos": [{"number": "ECO-1"}]}),
        ),
        json(
            "GET",
            "/api/v1/orgs/acme/changes?state=implemented",
            200,
            j!({"schema": 1, "ecos": []}),
        ),
    ]);
    let r = |args: &[&str]| {
        let mut all = vec!["review", "changes"];
        all.extend_from_slice(args);
        ryuplm(&root, &fake.url, &all)
    };
    let (code, v) = r(&["--state", "draft", "--priority", "critical"]);
    assert_eq!(code, 0, "{v}");
    let (code, v) = r(&[]);
    assert_eq!(
        (code, &v["result"]["ecos"][0]["number"]),
        (0, &j!("ECO-1")),
        "{v}"
    );
    let (code, v) = r(&["--org", "--state", "implemented"]);
    assert_eq!(code, 0, "{v}");
    let (code, v) = r(&["--priority", "soon"]);
    assert_eq!(
        (code, &v["error"]["code"]),
        (1, &j!("invalid_param")),
        "{v}"
    );
}

#[test]
fn review_approve_self_posts_the_head_it_saw() {
    let dir = tempfile::tempdir().unwrap();
    let (root, _) = catalogue(dir.path());
    let out = std::process::Command::new("git")
        .current_dir(&root)
        .args(["rev-parse", "HEAD"])
        .output()
        .unwrap();
    let head = String::from_utf8(out.stdout).unwrap().trim().to_owned();
    let fake = Fake::start(vec![
        json(
            "POST",
            "/api/v1/repos/acme/items/pulls/4/self-approval",
            201,
            j!({"schema": 1, "approved": true}),
        ),
        json(
            "POST",
            "/api/v1/repos/acme/items/pulls/6/self-approval",
            403,
            j!({"error": {"code": "eco_not_author", "message": "only the author approves as proposer"}}),
        ),
        json(
            "POST",
            "/api/v1/repos/acme/items/pulls/7/self-approval",
            409,
            j!({"error": {"code": "self_not_allowed", "message": "approvals.self is off"}}),
        ),
    ]);
    let r = |args: &[&str]| {
        let mut all = vec!["review", "approve"];
        all.extend_from_slice(args);
        ryuplm(&root, &fake.url, &all)
    };
    let (code, v) = r(&["4", "--self"]);
    assert_eq!((code, &v["result"]["approved"]), (0, &j!(true)), "{v}");
    assert_eq!(
        r(&["6", "--self"]).1["error"]["code"],
        "review_eco_not_author"
    );
    assert_eq!(
        r(&["7", "--self"]).1["error"]["code"],
        "review_self_not_allowed"
    );
    let (code, v) = r(&["4"]);
    assert_eq!((code, &v["error"]["code"]), (2, &j!("usage")), "{v}");
    let seen = fake.seen.lock().unwrap();
    let posted = seen
        .iter()
        .find(|s| s.path.ends_with("/pulls/4/self-approval"))
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&posted.body).unwrap(),
        j!({"commit": head})
    );
}

#[test]
fn review_requests_lists_the_repositorys_or_the_organizations() {
    let dir = tempfile::tempdir().unwrap();
    let (root, _) = catalogue(dir.path());
    let (code, v) = ryuplm(&root, "http://127.0.0.1:9", &["item", "create", "KIT-9"]);
    assert_eq!(code, 0, "{v}");
    let item = v["result"]["item"]["id"].as_str().unwrap().to_owned();
    let list =
        j!({"schema": 1, "requests": [{"number": 12, "state": "open"}], "total": 1, "page": 1});
    let fake = Fake::start(vec![
        json(
            "GET",
            "/api/v1/repos/acme/items/requests",
            200,
            list.clone(),
        ),
        json(
            "GET",
            &format!("/api/v1/repos/acme/items/requests?state=planned&item={item}"),
            200,
            list.clone(),
        ),
        json(
            "GET",
            "/api/v1/orgs/acme/requests?state=open",
            200,
            list.clone(),
        ),
        json(
            "GET",
            "/api/v1/repos/acme/items/requests?state=declined",
            200,
            j!({"schema": 2}),
        ),
    ]);
    let review = |args: &[&str]| {
        let mut all = vec!["review", "requests"];
        all.extend_from_slice(args);
        ryuplm(&root, &fake.url, &all)
    };
    for args in [
        &[][..],
        &["--state", "planned", "--item", "KIT-9"],
        &["--state", "open", "--org"],
    ] {
        let (code, v) = review(args);
        assert_eq!(
            (code, &v["result"]["requests"][0]["number"]),
            (0, &j!(12)),
            "{args:?}: {v}"
        );
    }
    let (code, v) = review(&["--state", "declined"]);
    assert_eq!(
        (code, &v["error"]["code"]),
        (4, &j!("review_failed")),
        "{v}"
    );
    let (code, v) = review(&["--state", "draft"]);
    assert_eq!(
        (code, &v["error"]["code"]),
        (1, &j!("invalid_param")),
        "{v}"
    );
    let (code, v) = review(&["--item", "NOPE"]);
    assert_eq!(
        (code, &v["error"]["code"]),
        (1, &j!("item_not_found")),
        "{v}"
    );
}

#[test]
fn review_request_answers_one_and_feeds_an_eco() {
    let dir = tempfile::tempdir().unwrap();
    let (root, _) = catalogue(dir.path());
    let one = |repo: &str| {
        j!({"schema": 1, "request": {"repo": repo, "number": 12, "title": "Bracket cracks",
        "state": "open", "reason": "defect", "priority": "high", "description": "It cracks.", "parts": [], "ecos": []}})
    };
    let fake = Fake::start(vec![
        json(
            "GET",
            "/api/v1/repos/acme/items/requests/12",
            200,
            one("acme/items"),
        ),
        json(
            "GET",
            "/api/v1/repos/acme/support/requests/12",
            200,
            one("acme/support"),
        ),
        json(
            "GET",
            "/api/v1/repos/acme/items/requests/13",
            404,
            j!({"error": {"code": "not_found", "message": "no such request"}}),
        ),
    ]);
    let review = |t: &str| ryuplm(&root, &fake.url, &["review", "request", t]);
    for (t, closes) in [
        ("12", "#12"),
        ("#12", "#12"),
        ("acme/items#12", "#12"),
        ("ACME/Items#12", "#12"),
        ("acme/support#12", "acme/support#12"),
    ] {
        let (code, v) = review(t);
        assert_eq!(
            (code, &v["result"]["request"]["closes"]),
            (0, &j!(closes)),
            "{t}: {v}"
        );
    }
    let (code, v) = review("13");
    assert_eq!(
        (code, &v["error"]["code"]),
        (1, &j!("review_not_found")),
        "{v}"
    );
    for bad in ["twelve", "acme#12", "#0"] {
        let (code, v) = review(bad);
        assert_eq!(
            (code, &v["error"]["code"]),
            (1, &j!("invalid_param")),
            "{bad}: {v}"
        );
    }
    // Its answer, as printed, starts an ECO.
    let (_, v) = review("acme/support#12");
    std::fs::write(root.join("request.json"), v.to_string()).unwrap();
    let (code, e) = ryuplm(
        &root,
        &fake.url,
        &["eco", "create", "--next", "--request", "request.json"],
    );
    assert_eq!(code, 0, "{e}");
    assert_eq!(
        (&e["result"]["eco"]["title"], &e["result"]["eco"]["closes"]),
        (&j!("Bracket cracks"), &j!(["acme/support#12"]))
    );
}
