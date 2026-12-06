//! `ryueda review` against a stand-in service: the branch's pull request
//! found, status and threads read, a comment pinned to a thread anchor,
//! sheets downloaded, Merge in asked, refusals as review codes.

#[path = "support/breakout.rs"]
mod breakout;
#[path = "support/draw.rs"]
mod draw;
#[path = "support/gitrepo.rs"]
mod gitrepo;
use gitrepo::*;

use ryu_review::testing::{Fake, json};
use serde_json::{Value, json as j};
use std::path::Path;

fn review(board: &Path, run: &Path, url: &str, args: &[&str]) -> (i32, Value) {
    let mut all = vec!["review"];
    all.extend_from_slice(args);
    let out = ryueda_cmd(board, run, false, &all)
        .env("RYUEDA_REVIEW_URL", url)
        .env("RYUEDA_REVIEW_TOKEN", "tok")
        .output()
        .unwrap();
    (
        out.status.code().unwrap(),
        serde_json::from_slice(&out.stdout).unwrap(),
    )
}

#[test]
fn review_against_a_fake_service() {
    let dir = tempfile::tempdir().unwrap();
    let run = dir.path().join("run");
    let top = dir.path().join("repo");
    std::fs::create_dir_all(&top).unwrap();
    let board = breakout_in_git(&top, &run);
    git(&top, &["checkout", "-q", "-b", "feature/r1"]);
    git(
        &top,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/acme/boards.git",
        ],
    );
    let fake = Fake::start(vec![
        json(
            "GET",
            "/api/v1/repos/acme/boards/pulls?branch=feature%2Fr1",
            200,
            j!({"pulls": [{"number": 4}]}),
        ),
        json(
            "GET",
            "/api/v1/repos/acme/boards/pulls/4",
            200,
            j!({
                "checks": {"ryueda / check": "success"},
                "renders": [
                    {"project": "board", "block": "breakout", "sheet": "s1", "side": "before",
                     "url": "/api/v1/artifacts/b"},
                    {"project": "board", "block": "breakout", "sheet": "s1", "side": "after",
                     "url": "/api/v1/artifacts/a"},
                    {"project": "board", "board": "main", "view": "top", "side": "after",
                     "format": "svg", "url": "/api/v1/artifacts/m"},
                    {"project": "board", "board": "main", "view": "copper.in1", "side": "before",
                     "url": "/api/v1/artifacts/n"}]}),
        ),
        (
            "GET",
            "/api/v1/artifacts/b".to_owned(),
            200,
            "image/png",
            vec![1],
        ),
        (
            "GET",
            "/api/v1/artifacts/a".to_owned(),
            200,
            "image/png",
            vec![2],
        ),
        (
            "GET",
            "/api/v1/artifacts/m".to_owned(),
            200,
            "image/svg+xml",
            vec![3],
        ),
        (
            "GET",
            "/api/v1/artifacts/n".to_owned(),
            200,
            "image/png",
            vec![4],
        ),
        json(
            "GET",
            "/api/v1/repos/acme/boards/pulls/4/threads?state=open",
            200,
            j!({"threads": []}),
        ),
        json(
            "POST",
            "/api/v1/repos/acme/boards/pulls/4/threads",
            201,
            j!({"id": "t1", "ref": "board:breakout/r1"}),
        ),
        json(
            "POST",
            "/api/v1/repos/acme/boards/pulls/4/merge-in",
            409,
            j!({"error": {"code": "merge_unavailable", "message": "conflicts",
                          "details": {"reason": "conflicts"}}}),
        ),
    ]);
    let (code, v) = review(&board, &run, &fake.url, &["status"]);
    assert_eq!(
        (code, &v["result"]["pull"], &v["result"]["repo"]),
        (0, &j!(4), &j!("acme/boards")),
        "{v}"
    );
    let (code, v) = review(&board, &run, &fake.url, &["threads", "--open"]);
    assert_eq!(code, 0, "{v}");
    let (code, v) = review(
        &board,
        &run,
        &fake.url,
        &["comment", "board:breakout/r1", "why 10k?"],
    );
    assert_eq!((code, &v["result"]["id"]), (0, &j!("t1")), "{v}");
    let (code, v) = review(&board, &run, &fake.url, &["renders", "--out", "shots"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(
        std::fs::read(board.join("shots/board-breakout-s1-after.png")).unwrap(),
        vec![2]
    );
    assert_eq!(
        std::fs::read(board.join("shots/board-main-top-after.svg")).unwrap(),
        vec![3],
        "a board's view"
    );
    assert_eq!(
        std::fs::read(board.join("shots/board-main-copper.in1-before.png")).unwrap(),
        vec![4]
    );
    assert_eq!(v["result"]["files"].as_array().unwrap().len(), 4, "{v}");
    let (code, v) = review(&board, &run, &fake.url, &["update"]);
    assert_eq!(
        (code, &v["error"]["code"]),
        (1, &j!("review_merge_unavailable")),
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
        j!({"ref": "board:breakout/r1", "body": "why 10k?"})
    );
}

#[test]
fn where_used_across_the_organization() {
    let dir = tempfile::tempdir().unwrap();
    let run = dir.path().join("run");
    let top = dir.path().join("repo");
    std::fs::create_dir_all(&top).unwrap();
    let board = breakout_in_git(&top, &run);
    // In a design project --org is refused: where-used is asked in a
    // library project.
    let out = ryueda_cmd(&board, &run, false, &["where-used", "r_4k7", "--org"])
        .env("RYUEDA_REVIEW_URL", "http://127.0.0.1:9")
        .env("RYUEDA_REVIEW_TOKEN", "tok")
        .output()
        .unwrap();
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["error"]["code"], "invalid_param", "{v}");
    let (lib, _) = library(&top, &run, false);
    let manifest = std::fs::read_to_string(lib.join("ryueda.json")).unwrap();
    let project = serde_json::from_str::<Value>(&manifest).unwrap()["project"]
        .as_str()
        .unwrap()
        .to_owned();
    let fake = Fake::start(vec![
        json(
            "GET",
            &format!("/api/v1/where-used?project={project}&part=r_4k7&label=A"),
            200,
            j!({"schema": 1, "rows": [{"repo": "acme/boards", "design": "board"}]}),
        ),
        json(
            "GET",
            &format!("/api/v1/where-used?project={project}&part=r_4k7"),
            200,
            j!({"schema": 2}),
        ),
    ]);
    let ask = |args: &[&str]| {
        let mut all = vec!["where-used", "r_4k7", "--org"];
        all.extend_from_slice(args);
        let out = ryueda_cmd(&lib, &run, false, &all)
            .env("RYUEDA_REVIEW_URL", &fake.url)
            .env("RYUEDA_REVIEW_TOKEN", "tok")
            .output()
            .unwrap();
        (
            out.status.code().unwrap(),
            serde_json::from_slice::<Value>(&out.stdout).unwrap(),
        )
    };
    let (code, v) = ask(&["--label", "A"]);
    assert_eq!(
        (code, &v["result"]["rows"][0]["design"]),
        (0, &j!("board")),
        "{v}"
    );
    let (code, v) = ask(&[]);
    assert_eq!(
        (code, &v["error"]["code"]),
        (4, &j!("review_failed")),
        "schema 2 isn't read: {v}"
    );
}

/// `ryueda review package` asks the service for a release's package, as
/// `ryucad review package` does (ryupdm 9.A): one not built says its
/// state, a queued build is pending, and share posts its days.
#[test]
fn packages_asked_of_the_service() {
    let dir = tempfile::tempdir().unwrap();
    let run = dir.path().join("run");
    let top = dir.path().join("repo");
    std::fs::create_dir_all(&top).unwrap();
    let board = breakout_in_git(&top, &run);
    git(
        &top,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/acme/boards.git",
        ],
    );
    let package = "/api/v1/repos/acme/boards/releases/main/A/package";
    let fake = Fake::start(vec![
        json("GET", package, 200, j!({"state": "building"})),
        json("POST", package, 202, j!({"state": "queued"})),
        json(
            "POST",
            &format!("{package}/share"),
            201,
            j!({"url": "https://review.example/s/1"}),
        ),
    ]);
    let (code, v) = review(&board, &run, &fake.url, &["package", "get", "main", "A"]);
    assert_ne!(code, 0, "{v}");
    assert_eq!(v["error"]["code"], "review_not_found", "{v}");
    assert_eq!(v["error"]["details"]["state"], "building", "{v}");
    assert!(!board.join("main-A.zip").exists(), "nothing written");
    // A build the service queued (202) reads as pending, as it does for
    // `ryucad review package build`: the shared client's rule.
    let (code, v) = review(&board, &run, &fake.url, &["package", "build", "main", "A"]);
    assert_ne!(code, 0, "{v}");
    assert_eq!(v["error"]["code"], "review_pending", "{v}");
    let (code, v) = review(
        &board,
        &run,
        &fake.url,
        &["package", "share", "main", "A", "--days", "3"],
    );
    assert_eq!(
        (code, &v["result"]["url"]),
        (0, &j!("https://review.example/s/1")),
        "{v}"
    );
    let seen = fake.seen.lock().unwrap();
    let shared = seen
        .iter()
        .find(|s| s.method == "POST" && s.path.ends_with("/share"))
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&shared.body).unwrap(),
        j!({"days": 3})
    );
}
