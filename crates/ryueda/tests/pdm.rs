//! PDM through Git (design 629): releases proposed, made official,
//! tagged and checked; merges that break PDM; the commit guard. In
//! process and through the daemon alike.

#[path = "support/breakout.rs"]
mod breakout;
#[path = "support/breakout_board.rs"]
mod breakout_board;
#[path = "support/buck.rs"]
mod buck;
#[path = "support/buck_board.rs"]
mod buck_board;
#[path = "support/buck_parts.rs"]
mod buck_parts;
#[path = "support/draw.rs"]
mod draw;
#[path = "support/gitrepo.rs"]
mod gitrepo;
use gitrepo::*;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// `ryueda args` in `dir`, which must succeed; its `result`.
fn ok(dir: &Path, run: &Path, daemon: bool, args: &[&str]) -> Value {
    let (code, v) = ryueda(dir, run, daemon, args);
    assert_eq!(code, 0, "{args:?}: {v}");
    v["result"].clone()
}

/// The kinds `merge status` lists.
fn kinds(v: &Value) -> Vec<String> {
    v["conflicts"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["kind"].as_str().map(str::to_owned))
        .collect()
}

#[test]
fn a_merge_of_two_proposals_of_one_part_is_one_conflict_whole() {
    for daemon in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let (top, run) = (d.path().join("repo"), d.path().join("run"));
        std::fs::create_dir_all(&top).unwrap();
        let (lib, parts) = library(&top, &run, daemon);
        assert!(parts.contains(&"r_4k7".to_owned()), "{parts:?}");
        git(&top, &["checkout", "-q", "-b", "other"]);
        ok(
            &lib,
            &run,
            daemon,
            &["props", "set", "r_4k7", "description=one"],
        );
        ok(&lib, &run, daemon, &["release", "propose", "r_4k7"]);
        git(&top, &["add", "-A"]);
        git(&top, &["commit", "-q", "-m", "A on other"]);
        git(&top, &["checkout", "-q", "main"]);
        ok(
            &lib,
            &run,
            daemon,
            &["props", "set", "r_4k7", "description=two"],
        );
        ok(&lib, &run, daemon, &["release", "propose", "r_4k7"]);
        git(&top, &["add", "-A"]);
        git(&top, &["commit", "-q", "-m", "A on main"]);
        let _ = git_try(&top, &[], &["merge", "-q", "--no-edit", "other"]);
        let v = ok(&lib, &run, daemon, &["merge", "status"]);
        let k = kinds(&v);
        assert!(k.iter().any(|k| k == "value"), "{v}");
    }
}

#[test]
fn a_clean_merge_that_breaks_pdm_is_pdm_broke() {
    for daemon in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let (top, run) = (d.path().join("repo"), d.path().join("run"));
        std::fs::create_dir_all(&top).unwrap();
        let (lib, _) = library(&top, &run, daemon);
        // Each side alone is fine; merged, two parts share a number.
        git(&top, &["checkout", "-q", "-b", "other"]);
        ok(
            &lib,
            &run,
            daemon,
            &["props", "set", "r_4k7", "number=100-0099"],
        );
        git(&top, &["add", "-A"]);
        git(&top, &["commit", "-q", "-m", "other"]);
        git(&top, &["checkout", "-q", "main"]);
        ok(
            &lib,
            &run,
            daemon,
            &["props", "set", "c_100n", "number=100-0099"],
        );
        git(&top, &["add", "-A"]);
        git(&top, &["commit", "-q", "-m", "main"]);
        let (merged, why) = git_try(&top, &[], &["merge", "-q", "--no-commit", "other"]);
        assert!(merged, "{why}");
        let v = ok(&lib, &run, daemon, &["merge", "status"]);
        let broke: Vec<&Value> = v["conflicts"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["kind"] == "pdm_broke")
            .collect();
        assert!(!broke.is_empty(), "{v}");
        assert!(
            broke
                .iter()
                .all(|c| c["error"]["code"] == "part_number_duplicate"),
            "{v}"
        );
        git(&top, &["merge", "--abort"]);
    }
}

#[test]
fn a_stale_proposal_a_merge_completes_is_withdrawn() {
    for daemon in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let (top, run) = (d.path().join("repo"), d.path().join("run"));
        std::fs::create_dir_all(&top).unwrap();
        let (lib, _) = library(&top, &run, daemon);
        // Ours proposes r_4k7; theirs changes it: merged, the proposal no
        // longer describes the part. On a work branch: main is the release
        // branch, where a record is official at once.
        git(&top, &["checkout", "-q", "-b", "work"]);
        git(&top, &["checkout", "-q", "-b", "other"]);
        ok(
            &lib,
            &run,
            daemon,
            &["libcomp", "edit", "r_4k7", "--value", "4k99"],
        );
        git(&top, &["add", "-A"]);
        git(&top, &["commit", "-q", "-m", "other"]);
        git(&top, &["checkout", "-q", "work"]);
        ok(&lib, &run, daemon, &["release", "propose", "r_4k7"]);
        git(&top, &["add", "-A"]);
        git(&top, &["commit", "-q", "-m", "proposed"]);
        let (merged, why) = git_try(&top, &[], &["merge", "-q", "--no-commit", "other"]);
        assert!(merged, "{why}");
        let v = ok(&lib, &run, daemon, &["merge", "status"]);
        let Some(c) = v["conflicts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["kind"] == "pdm_broke" && c["repairs"][0]["id"] == "withdraw")
            .cloned()
        else {
            panic!("no withdraw: {v}");
        };
        ok(
            &lib,
            &run,
            daemon,
            &[
                "merge",
                "resolve",
                c["id"].as_str().unwrap(),
                "--repair",
                "withdraw",
            ],
        );
        assert!(!lib.join("releases/r_4k7/A.json").exists());
        let v = ok(&lib, &run, daemon, &["merge", "status"]);
        assert!(!kinds(&v).iter().any(|k| k == "pdm_broke"), "{v}");
        git(&top, &["merge", "--abort"]);
    }
}

#[test]
fn the_hook_refuses_a_commit_that_makes_a_proposal_stale() {
    let d = tempfile::tempdir().unwrap();
    let (top, run) = (d.path().join("repo"), d.path().join("run"));
    std::fs::create_dir_all(&top).unwrap();
    let (lib, _) = library(&top, &run, false);
    ok(&lib, &run, false, &["git", "install"]);
    // On a work branch: main is the release branch.
    git(&top, &["checkout", "-q", "-b", "work"]);
    ok(&lib, &run, false, &["release", "propose", "r_4k7"]);
    git(&top, &["add", "-A"]);
    git(&top, &["commit", "-q", "-m", "propose A"]);
    // The component changes; its proposal no longer describes it.
    ok(
        &lib,
        &run,
        false,
        &["libcomp", "edit", "r_4k7", "--value", "4k99"],
    );
    git(&top, &["add", "-A"]);
    let (passed, stderr) = git_try(&top, &[], &["commit", "-q", "-m", "edit"]);
    assert!(!passed, "the hook refuses it");
    assert!(stderr.contains("release_stale"), "{stderr}");
    // A commit that changes nothing a record describes goes through.
    git(&top, &["reset", "-q", "--hard"]);
    std::fs::write(top.join("README"), "notes\n").unwrap();
    git(&top, &["add", "-A"]);
    let (passed, stderr) = git_try(&top, &[], &["commit", "-q", "-m", "notes"]);
    assert!(passed, "{stderr}");
}

#[test]
fn watchers_hear_of_release_states() {
    let d = tempfile::tempdir().unwrap();
    let (top, run) = (d.path().join("repo"), d.path().join("run"));
    std::fs::create_dir_all(&top).unwrap();
    let (lib, _) = library(&top, &run, true);
    // On a work branch: main is the release branch.
    git(&top, &["checkout", "-q", "-b", "work"]);
    let watch = ryueda_cmd(
        &lib,
        &run,
        true,
        &[
            "--as",
            "watcher",
            "watch",
            "--topic",
            "pdm",
            "--count",
            "2",
            "--timeout",
            "20",
        ],
    );
    let waiting = std::thread::spawn(move || {
        let mut watch = watch;
        watch.output().unwrap()
    });
    // Wait until the watcher's `pdm` subscription is registered, not
    // only its participant (#1225): `daemon status` says what each
    // participant watches, and nothing a request does before then is
    // news to it. `busy` (a request holds the session) says nothing.
    let subscribed = || {
        let v = ok(&lib, &run, true, &["daemon", "status"]);
        v["participants"].as_array().is_some_and(|l| {
            l.iter().any(|x| {
                x["name"] == "watcher"
                    && x["watching"]
                        .as_array()
                        .is_some_and(|t| t.iter().any(|t| t == "pdm"))
            })
        })
    };
    let since = std::time::Instant::now();
    while !subscribed() {
        assert!(
            !waiting.is_finished(),
            "the watch ended before it subscribed"
        );
        assert!(
            since.elapsed() < std::time::Duration::from_secs(15),
            "the watcher never subscribed to pdm"
        );
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    // Subscribed: one proposal is news, and its undo is more. Each is
    // told when its request is answered, from the files the daemon just
    // wrote or removed, whatever file events say of them (#1225).
    ok(&lib, &run, true, &["release", "propose", "r_4k7"]);
    ok(&lib, &run, true, &["undo"]);
    let out = waiting.join().unwrap();
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["result"]["timed_out"], false, "{v}");
    // The proposal, then its undo: in work throughout, proposed only
    // between.
    for (i, proposed) in [(0, true), (1, false)] {
        let note = &v["result"]["notifications"][i];
        assert_eq!(note["method"], "pdm.changed", "{v}");
        let part = &note["params"]["parts"][0];
        assert_eq!(part["part"], "r_4k7", "{v}");
        assert_eq!(part["state"]["state"], "in_work", "{v}");
        assert_eq!(part["state"]["proposed"].is_object(), proposed, "{v}");
    }
    ok(&lib, &run, true, &["daemon", "stop"]);
}

/// What `git args` printed in `dir`, trimmed.
fn git_out(dir: &Path, args: &[&str]) -> String {
    let out = git_command(dir).args(args).output().unwrap();
    assert!(out.status.success(), "git {args:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

/// The service's signed tag on the record at `rel` (relative to the
/// repository), official at `commit`, as ryucad's tests make it, the
/// project at `prefix`.
fn attest(top: &Path, prefix: &str, rel: &str, commit: &str) {
    use ryupdm::attest::*;
    use ryupdm::record::{Kind, Record};
    let bytes = std::fs::read(top.join(rel)).unwrap();
    let v: Value = serde_json::from_slice(&bytes).unwrap();
    let record = Record::from_json_in(&v, Kind::Release, "ryueda").unwrap();
    let rules = vec![ryupdm::approvals::Rule {
        priority: vec![],
        parts: vec!["*".into()],
        count: 1,
        from: vec!["alice".into(), "bob".into()],
    }];
    let a = Attestation {
        approvals: vec![Approval {
            at: "2026-11-02T09:14:03Z".into(),
            commit: commit.into(),
            github: User {
                id: 1,
                login: "alice".into(),
            },
            review: 1,
            via: vec![],
            by_self: false,
        }],
        commit: commit.into(),
        label: record.label().into(),
        missing: vec![],
        outcome: Outcome::Approved,
        part: record.part().clone(),
        project: record.project().clone(),
        proposed_by: User {
            id: 2,
            login: "dana".into(),
        },
        pull: Some(Pull {
            number: 1,
            repo: "acme/widgets".into(),
        }),
        record: blake3::hash(&bytes).to_hex().to_string(),
        record_kind: Kind::Release.into(),
        rules,
        rules_at: git_out(top, &["rev-parse", &format!("{commit}^")]),
        signed_at: "2026-11-02T09:20:11Z".into(),
    };
    let name = ryupdm::history::tag_name_of(prefix, record.part(), record.label(), Kind::Release);
    let file = top.join(".git/ATTEST_MSG");
    std::fs::write(&file, sign(&a, &TEST_SEED)).unwrap();
    git(
        top,
        &[
            "tag",
            "-a",
            "--cleanup=verbatim",
            "-F",
            file.to_str().unwrap(),
            &name,
            commit,
        ],
    );
}

#[test]
fn components_release_with_all_become_official_tag_and_go_modified() {
    for daemon in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let (top, run) = (d.path().join("repo"), d.path().join("run"));
        std::fs::create_dir_all(&top).unwrap();
        let (lib, parts) = library(&top, &run, daemon);
        let v = ok(
            &lib,
            &run,
            daemon,
            &["release", "propose", "--all", "--note", "first"],
        );
        assert_eq!(v["proposed"].as_array().unwrap().len(), parts.len(), "{v}");
        assert_eq!(v["refused"], json!([]), "{v}");
        git(&top, &["add", "-A"]);
        git(&top, &["commit", "-q", "-m", "release A"]);
        let v = ok(&lib, &run, daemon, &["release", "list"]);
        assert_eq!(v["schema"], ryueda::OUTPUT_SCHEMA, "{v}");
        assert!(
            v["records"]
                .as_array()
                .unwrap()
                .iter()
                .all(|r| r["status"] == "official"),
            "{v}"
        );
        let v = ok(&lib, &run, daemon, &["release", "sync"]);
        assert_eq!(v["created"].as_array().unwrap().len(), parts.len(), "{v}");
        let tags = git_out(&top, &["tag", "-l"]);
        assert!(tags.contains("ryupdm/lib/r_4k7/A"), "{tags}");
        // The resistor's symbol changes: the resistor is modified, the rest
        // stay released, and --all proposes B of the resistor alone.
        let sym = lib.join("library/symbols/r.json");
        let mut v: Value = serde_json::from_slice(&std::fs::read(&sym).unwrap()).unwrap();
        v["name"] = json!("R_new");
        std::fs::write(&sym, ryueda::canonical::to_string(&v)).unwrap();
        let v = ok(&lib, &run, daemon, &["release", "list", "r_4k7"]);
        assert_eq!(v["parts"][0]["state"], "modified", "{v}");
        let v = ok(&lib, &run, daemon, &["release", "propose", "--all"]);
        let labels: Vec<(&str, &str)> = v["proposed"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| (p["part"].as_str().unwrap(), p["label"].as_str().unwrap()))
            .collect();
        assert_eq!(labels, [("r_4k7", "B")], "{v}");
        let v = ok(&lib, &run, daemon, &["release", "check"]);
        assert_eq!(v["passed"], true, "{v}");
        if daemon {
            ok(&lib, &run, true, &["daemon", "stop"]);
        }
    }
}

/// #1473: records on a branch that isn't the release branch. `release
/// list`, `check` and `sync` warn `release_branch_missing`, naming the
/// branch checked out, ryueda's own settings command and the branches the
/// repository has; naming the branch there is quiets them.
#[test]
fn a_missing_release_branch_is_a_warning() {
    for daemon in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let (top, run) = (d.path().join("repo"), d.path().join("run"));
        std::fs::create_dir_all(&top).unwrap();
        let (lib, _) = library(&top, &run, daemon);
        ok(&lib, &run, daemon, &["release", "propose", "--all"]);
        git(&top, &["add", "-A"]);
        git(&top, &["commit", "-q", "-m", "release A"]);
        git(&top, &["branch", "-m", "master"]);
        for args in [
            &["release", "list"][..],
            &["release", "check"],
            &["release", "sync"],
        ] {
            let v = ok(&lib, &run, daemon, args);
            let f = &v["findings"]
                .as_array()
                .unwrap_or_else(|| panic!("{args:?}: {v}"))[0];
            assert_eq!(f["code"], "release_branch_missing", "{args:?}: {v}");
            assert_eq!(f["severity"], "warning", "{v}");
            assert_eq!(f["details"]["release_branch"], "main", "{v}");
            assert_eq!(f["details"]["current"], "master", "{v}");
            assert_eq!(f["details"]["branches"], json!(["master"]), "{v}");
            let m = f["message"].as_str().unwrap();
            assert!(
                m.contains("`ryueda pdm configure --release-branch master`"),
                "{m}"
            );
        }
        ok(
            &lib,
            &run,
            daemon,
            &["pdm", "configure", "--release-branch", "master"],
        );
        let v = ok(&lib, &run, daemon, &["release", "check"]);
        assert!(
            v["findings"]
                .as_array()
                .unwrap()
                .iter()
                .all(|f| f["code"] != "release_branch_missing"),
            "{v}"
        );
        if daemon {
            ok(&lib, &run, true, &["daemon", "stop"]);
        }
    }
}

#[test]
fn approvals_are_verified_offline_from_the_services_tags() {
    use ryupdm::attest::{TEST_SEED, hex, public_key, test_key_id};
    let d = tempfile::tempdir().unwrap();
    let (top, run) = (d.path().join("repo"), d.path().join("run"));
    std::fs::create_dir_all(&top).unwrap();
    let (lib, _) = library(&top, &run, false);
    let approvals = json!({"keys": {test_key_id(): hex(&public_key(&TEST_SEED))},
                           "rules": [{"count": 1, "from": ["alice", "bob"], "parts": ["*"]}]});
    ok(
        &lib,
        &run,
        false,
        &["pdm", "configure", "--approvals", &approvals.to_string()],
    );
    git(&top, &["add", "-A"]);
    git(&top, &["commit", "-q", "-m", "rules"]);
    let v = ok(&lib, &run, false, &["release", "propose", "r_4k7"]);
    assert_eq!(v["proposed"][0]["approval"]["required"], true, "{v}");
    git(&top, &["add", "-A"]);
    git(&top, &["commit", "-q", "-m", "A"]);
    let official = git_out(&top, &["rev-parse", "HEAD"]);
    let v = ok(&lib, &run, false, &["release", "sync"]);
    assert_eq!(v["left_to_service"].as_array().unwrap().len(), 1, "{v}");
    attest(&top, "lib/", "lib/releases/r_4k7/A.json", &official);
    let v = ok(&lib, &run, false, &["release", "list"]);
    let a = &v["records"][0]["approval"];
    assert_eq!(
        (a["status"].as_str(), a["approvers"][0]["login"].as_str()),
        (Some("approved"), Some("alice")),
        "{v}"
    );
    assert_eq!(a["key"], test_key_id());
}

#[test]
fn a_design_releases_with_its_results() {
    for daemon in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let (top, run) = (d.path().join("repo"), d.path().join("run"));
        std::fs::create_dir_all(&top).unwrap();
        let board = breakout_in_git(&top, &run);
        git(&top, &["branch", "-M", "main"]);
        ok(&board, &run, daemon, &["pdm", "init"]);
        ok(
            &board,
            &run,
            daemon,
            &["props", "set", "board", "number=200-0001"],
        );
        let dry = ok(
            &board,
            &run,
            daemon,
            &["release", "propose", "board", "--dry-run"],
        );
        let problems = dry["parts"][0]["problems"].as_array().unwrap().clone();
        // Every component without a maker part number gets one.
        let list = ok(&board, &run, daemon, &["libcomp", "list"]);
        for c in list["libcomps"].as_array().unwrap() {
            if c["mpn"].as_str().unwrap_or_default().is_empty() {
                let id = c["id"].as_str().unwrap();
                ok(
                    &board,
                    &run,
                    daemon,
                    &[
                        "libcomp",
                        "edit",
                        id,
                        "--manufacturer",
                        "Yageo",
                        "--mpn",
                        &format!("TEST-{id}"),
                    ],
                );
            }
        }
        let dry = ok(
            &board,
            &run,
            daemon,
            &["release", "propose", "board", "--dry-run"],
        );
        assert_eq!(
            dry["parts"][0]["ready"], true,
            "before: {problems:?}, now: {dry}"
        );
        let v = ok(&board, &run, daemon, &["release", "propose", "board"]);
        let rec = &v["proposed"][0]["record"];
        assert!(
            rec["results"]["netlist"].is_string() && rec["results"]["erc"].is_string(),
            "{v}"
        );
        git(&top, &["add", "-A"]);
        git(&top, &["commit", "-q", "-m", "board A"]);
        let v = ok(&board, &run, daemon, &["release", "check", "--results"]);
        assert_eq!(v["passed"], true, "{v}");
        if daemon {
            ok(&board, &run, true, &["daemon", "stop"]);
        }
    }
}

/// The breakout (`board`) beside `lib` in one repository, naming `lib` as
/// `passives` and placing `comp` from it instead of from its own library.
fn board_placing(top: &Path, run: &Path, daemon: bool, comp: &str) -> PathBuf {
    let board = breakout_in_git(top, run);
    ok(&board, run, daemon, &["lib", "add", "passives", "../lib"]);
    place_from_passives(&board, comp);
    git(top, &["add", "-A"]);
    git(top, &["commit", "-q", "-m", "board places passives"]);
    board
}

/// Every component of `board` placing its own `comp` places `passives`'s.
fn place_from_passives(board: &Path, comp: &str) {
    let mut moved = false;
    for b in std::fs::read_dir(board.join("blocks")).unwrap() {
        let dir = b.unwrap().path().join("components");
        for f in std::fs::read_dir(&dir).into_iter().flatten() {
            let f = f.unwrap().path();
            let mut v: Value = serde_json::from_slice(&std::fs::read(&f).unwrap()).unwrap();
            if v["of"]["id"] == comp && v["of"].get("library").is_none() {
                v["of"]["library"] = json!("passives");
                std::fs::write(
                    &f,
                    format!("{}\n", serde_json::to_string_pretty(&v).unwrap()),
                )
                .unwrap();
                moved = true;
            }
        }
    }
    assert!(moved, "the breakout places {comp}");
}

/// The first of `board`'s component files that places `comp`.
fn component_file_of(board: &Path, comp: &str) -> PathBuf {
    let mut files: Vec<PathBuf> = std::fs::read_dir(board.join("blocks"))
        .unwrap()
        .flat_map(|b| {
            std::fs::read_dir(b.unwrap().path().join("components"))
                .into_iter()
                .flatten()
        })
        .map(|f| f.unwrap().path())
        .collect();
    files.sort();
    files
        .into_iter()
        .find(|f| {
            let v: Value = serde_json::from_slice(&std::fs::read(f).unwrap()).unwrap();
            v["of"]["id"] == comp
        })
        .unwrap_or_else(|| panic!("{} places {comp}", board.display()))
}

/// Edits the description of the first footprint `comp` lists in `lib`,
/// so the component releases again.
fn edit_footprint_of(lib: &Path, comp: &str, text: &str) {
    let c: Value = serde_json::from_slice(
        &std::fs::read(lib.join(format!("library/components/{comp}.json"))).unwrap(),
    )
    .unwrap();
    let fp = c["footprints"][0]["footprint"]["id"].as_str().unwrap();
    let at = lib.join(format!("library/footprints/{fp}.json"));
    let mut v: Value = serde_json::from_slice(&std::fs::read(&at).unwrap()).unwrap();
    v["description"] = json!(text);
    std::fs::write(
        &at,
        format!("{}\n", serde_json::to_string_pretty(&v).unwrap()),
    )
    .unwrap();
}

/// `board` released at A (numbered, every own component given a maker
/// part number) and committed, so the release is official.
fn release_board(top: &Path, board: &Path, run: &Path, daemon: bool) {
    let _ = ryueda(board, run, daemon, &["pdm", "init"]);
    ok(
        board,
        run,
        daemon,
        &["props", "set", "board", "number=200-0001"],
    );
    let list = ok(board, run, daemon, &["libcomp", "list"]);
    for c in list["libcomps"].as_array().unwrap() {
        if c["mpn"].as_str().unwrap_or_default().is_empty() {
            let id = c["id"].as_str().unwrap();
            ok(
                board,
                run,
                daemon,
                &[
                    "libcomp",
                    "edit",
                    id,
                    "--manufacturer",
                    "Yageo",
                    "--mpn",
                    &format!("TEST-{id}"),
                ],
            );
        }
    }
    let dry = ok(
        board,
        run,
        daemon,
        &["release", "propose", "board", "--dry-run"],
    );
    assert_eq!(dry["parts"][0]["ready"], true, "{dry}");
    ok(board, run, daemon, &["release", "propose", "board"]);
    git(top, &["add", "-A"]);
    git(top, &["commit", "-q", "-m", "board A"]);
}

/// #1410: a board's proposal commits through the guard from the
/// repository's top, its project a subfolder placing a sibling library's
/// component by label. The hook runs at the top; the board's content
/// resolved the library against the process's folder, so the guard read
/// another board than the proposal and called it stale.
#[test]
fn a_boards_proposal_commits_through_the_guard_from_the_repositorys_top() {
    let d = tempfile::tempdir().unwrap();
    let (top, run) = (d.path().join("repo"), d.path().join("run"));
    std::fs::create_dir_all(&top).unwrap();
    pinned_board_released(&top, &run);
}

/// #1413: the package of a board whose design pins a sibling library's
/// component by label builds from its official commit, and verifies. Its
/// official files were opened in a folder outside any repository, where
/// no label resolves.
#[test]
fn a_package_builds_when_its_design_pins_a_sibling_library() {
    let d = tempfile::tempdir().unwrap();
    let (top, run) = (d.path().join("repo"), d.path().join("run"));
    std::fs::create_dir_all(&top).unwrap();
    let board = pinned_board_released(&top, &run);
    let zip = d.path().join("board-A.zip");
    let v = ok(
        &board,
        &run,
        false,
        &[
            "release",
            "package",
            breakout_board::BOARD,
            "--out",
            zip.to_str().unwrap(),
        ],
    );
    assert!(zip.is_file(), "{v}");
    ok(
        &board,
        &run,
        false,
        &["release", "package", "verify", zip.to_str().unwrap()],
    );
    ok(
        &board,
        &run,
        false,
        &[
            "release",
            "package",
            "verify",
            zip.to_str().unwrap(),
            "--rebuild",
        ],
    );
}

/// #2270: what a release is judged as doesn't depend on the folder ryueda
/// runs in. Files held in memory (a session's, a commit's) didn't say
/// where their project is, so its sibling library was looked for from the
/// process's folder: anywhere but the project's own, a sound release read
/// `release_hash_mismatch` and nothing could be proposed.
#[test]
fn a_release_reads_alike_from_every_folder() {
    let d = tempfile::tempdir().unwrap();
    let (top, run) = (d.path().join("repo"), d.path().join("run"));
    std::fs::create_dir_all(&top).unwrap();
    let board = pinned_board_released(&top, &run);
    let b = breakout_board::BOARD;
    let elsewhere = d.path().join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    let project = board.to_str().unwrap();
    // The project's own folder, the repository's top, a folder below the
    // project, which finds it, and one outside the repository.
    let folders: [(PathBuf, Vec<&str>); 4] = [
        (board.clone(), vec![]),
        (top.clone(), vec!["-C", "board"]),
        (board.join("boards"), vec![]),
        (elsewhere, vec!["-C", project]),
    ];
    let reads: [&[&str]; 5] = [
        &["release", "check"],
        &["release", "list"],
        &["props", "show", b],
        &["diff", "--from", "HEAD~1"],
        &["bom"],
    ];
    let record = board.join(format!("releases/{b}/B.json"));
    let mut want: Option<(Vec<Value>, Value)> = None;
    for (i, (from, dir)) in folders.iter().enumerate() {
        for daemon in [false, true] {
            // A daemon of its own, started in that folder.
            let run = d.path().join(format!("run{i}"));
            let say = |args: &[&str]| {
                let args: Vec<&str> = dir.iter().chain(args).copied().collect();
                let v = ok(from, &run, daemon, &args);
                (args.join(" "), v)
            };
            let got: Vec<Value> = reads.iter().map(|r| say(r).1).collect();
            assert_eq!(got[0]["errors"], 0, "{from:?} {daemon}: {}", got[0]);
            assert!(!got[1].to_string().contains("modified"), "{}", got[1]);
            // Its next revision, proposed: the same record.
            say(&["props", "set", b, "number=PCB-2270"]);
            say(&["release", "propose", b]);
            let content = json_of(&record)["content"].clone();
            assert_eq!(say(&["release", "check"]).1["errors"], 0);
            if daemon {
                say(&["daemon", "stop"]);
            }
            git(&top, &["checkout", "-q", "."]);
            git(&top, &["clean", "-q", "-f", "-d", "board/releases"]);
            match &want {
                None => want = Some((got, content)),
                Some((g, c)) => {
                    for (r, (a, b)) in reads.iter().zip(g.iter().zip(&got)) {
                        assert_eq!(a, b, "{r:?} from {from:?}, daemon {daemon}");
                    }
                    assert_eq!(c, &content, "proposed from {from:?}, daemon {daemon}");
                }
            }
        }
    }
}

fn json_of(path: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

/// The breakout in `top/board`, placing `top/lib`'s first resistor pinned
/// at its label, its board laid out, numbered, proposed and committed
/// through the guard from `top` (official: main is the release branch).
fn pinned_board_released(top: &Path, run: &Path) -> PathBuf {
    let (top, run) = (top.to_path_buf(), run.to_path_buf());
    let (lib, parts) = library(&top, &run, false);
    let comp = parts.iter().find(|p| p.starts_with("r_")).unwrap().clone();
    ok(&lib, &run, false, &["release", "propose", "--all"]);
    git(&top, &["add", "-A"]);
    git(&top, &["commit", "-q", "-m", "library A"]);
    let board = board_placing(&top, &run, false, &comp);
    ok(
        &board,
        &run,
        false,
        &["lib", "pin", &format!("passives/{comp}"), "--latest"],
    );
    for args in breakout_board::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        ok(&board, &run, false, &args);
    }
    ok(&board, &run, false, &["git", "install"]);
    let _ = ryueda(&board, &run, false, &["pdm", "init"]);
    let b = breakout_board::BOARD;
    ok(&board, &run, false, &["props", "set", b, "number=PCB-1410"]);
    let p = ok(&board, &run, false, &["release", "propose", b]);
    assert_eq!(p["proposed"][0]["record"]["label"], "A", "{p}");
    git(&top, &["add", "-A"]);
    let (passed, stderr) = git_try(&top, &[], &["commit", "-q", "-m", "board A"]);
    assert!(passed, "the guard passes a fresh proposal: {stderr}");
    board
}

#[test]
fn a_design_places_a_sibling_librarys_components_by_label() {
    for daemon in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let (top, run) = (d.path().join("repo"), d.path().join("run"));
        std::fs::create_dir_all(&top).unwrap();
        let (lib, parts) = library(&top, &run, daemon);
        let comp = parts.iter().find(|p| p.starts_with("r_")).unwrap().clone();
        ok(&lib, &run, daemon, &["release", "propose", "--all"]);
        git(&top, &["add", "-A"]);
        git(&top, &["commit", "-q", "-m", "library A"]);
        let board = board_placing(&top, &run, daemon, &comp);
        let dry = ok(
            &board,
            &run,
            daemon,
            &["release", "propose", "board", "--dry-run"],
        );
        assert!(dry.to_string().contains("component_not_released"), "{dry}");
        let target = format!("passives/{comp}");
        // A dry pin answers as the pin would and writes nothing (15.A).
        let manifest = std::fs::read(board.join("ryueda.json")).unwrap();
        let v = ok(
            &board,
            &run,
            daemon,
            &["lib", "pin", &target, "--latest", "--dry-run"],
        );
        assert_eq!(v["dry_run"], true, "{v}");
        assert_eq!(v["pinned"][0]["to"], "A", "{v}");
        assert_eq!(std::fs::read(board.join("ryueda.json")).unwrap(), manifest);
        let v = ok(&board, &run, daemon, &["lib", "pin", &target, "--latest"]);
        assert_eq!(v["pinned"][0]["to"], "A", "{v}");
        let dry = ok(
            &board,
            &run,
            daemon,
            &["release", "propose", "board", "--dry-run"],
        );
        assert!(!dry.to_string().contains("component_not_released"), "{dry}");
        release_board(&top, &board, &run, daemon);
        let u = ok(&board, &run, daemon, &["lib", "uses"]);
        assert_eq!(u["schema"], ryueda::OUTPUT_SCHEMA, "{u}");
        let r = &u["released"][0];
        assert_eq!(
            (r["design"].as_str(), r["label"].as_str()),
            (Some("board"), Some("A")),
            "{u}"
        );
        assert_eq!(r["places"][0]["alias"], "passives", "{u}");
        assert_eq!(r["places"][0]["label"], "A", "{u}");
        // The library moves on: the footprint edited, its parts released at B.
        edit_footprint_of(&lib, &comp, "edited");
        ok(&lib, &run, daemon, &["release", "propose", "--all"]);
        git(&top, &["add", "-A"]);
        git(&top, &["commit", "-q", "-m", "library B"]);
        let parts_v = ok(&board, &run, daemon, &["lib", "parts", "passives"]);
        assert!(parts_v.to_string().contains("\"superseded\""), "{parts_v}");
        let o = ok(&board, &run, daemon, &["lib", "outdated"]);
        assert_eq!(o["outdated"][0]["latest"], "B", "{o}");
        let (_, check) = ryueda(&board, &run, daemon, &["check"]);
        assert!(check.to_string().contains("component_outdated"), "{check}");
        let v = ok(&board, &run, daemon, &["lib", "pin", &target, "--latest"]);
        assert_eq!(
            (
                v["pinned"][0]["from"].as_str(),
                v["pinned"][0]["to"].as_str()
            ),
            (Some("A"), Some("B")),
            "{v}"
        );
        // At the commit, still A; working, B; the release, A.
        let at = ok(&board, &run, daemon, &["lib", "uses", "--rev", "HEAD"]);
        assert!(at["commit"].is_string(), "{at}");
        assert_eq!(at["working"][0]["places"][0]["label"], "A", "{at}");
        assert_eq!(at["released"][0]["label"], "A", "{at}");
        let u = ok(&board, &run, daemon, &["lib", "uses"]);
        assert_eq!(u["working"][0]["places"][0]["label"], "B", "{u}");
        assert_eq!(u["released"][0]["places"][0]["label"], "A", "{u}");
        // A label that isn't official: refused, nothing written.
        let (code, v) = ryueda(
            &board,
            &run,
            daemon,
            &["lib", "pin", &target, "--label", "Z"],
        );
        assert_ne!(code, 0);
        assert_eq!(v["error"]["code"], "label_not_found", "{v}");
        // Back to working: allowed for a library in this repository.
        ok(&board, &run, daemon, &["lib", "pin", &target, "--working"]);
        if daemon {
            ok(&board, &run, true, &["daemon", "stop"]);
        }
    }
}

#[test]
fn boms_diffs_and_where_used_at_labels_and_in_checkouts() {
    for daemon in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let (top, run) = (d.path().join("repo"), d.path().join("run"));
        std::fs::create_dir_all(&top).unwrap();
        let (lib, parts) = library(&top, &run, daemon);
        let comp = parts.iter().find(|p| p.starts_with("r_")).unwrap().clone();
        ok(&lib, &run, daemon, &["release", "propose", "--all"]);
        git(&top, &["add", "-A"]);
        git(&top, &["commit", "-q", "-m", "library A"]);
        let board = board_placing(&top, &run, daemon, &comp);
        ok(
            &board,
            &run,
            daemon,
            &["lib", "pin", &format!("passives/{comp}"), "--latest"],
        );
        release_board(&top, &board, &run, daemon);
        // The BOM: the passives line at A, with its number from the library.
        let bom = ok(&board, &run, daemon, &["bom"]);
        // What ryuplm reads of this answer through `ryueda bom`
        // (ryuplm::reps::eda_answer, design 734 plan 0.B): the schema,
        // and each line's part, quantity, value, footprint and refdes.
        // Changing them breaks ryuplm's BOMs of ryueda designs.
        assert_eq!(bom["schema"], 1, "{bom}");
        for l in bom["lines"].as_array().unwrap() {
            assert!(l["part"].is_string() && l["quantity"].is_u64(), "{l}");
            for k in ["value", "footprint", "refdes"] {
                assert!(l[k].is_string(), "{k} in {l}");
            }
        }
        let line = bom["lines"]
            .as_array()
            .unwrap()
            .iter()
            .find(|l| l["part"].as_str().unwrap().ends_with(&format!(":{comp}")))
            .unwrap_or_else(|| panic!("{bom}"))
            .clone();
        assert_eq!(line["revision"], "A", "{line}");
        assert!(
            line["properties"]["number"]
                .as_str()
                .unwrap()
                .starts_with("100-"),
            "{line}"
        );
        assert_eq!(line["from"]["number"], "properties");
        assert!(line["quantity"].as_u64().unwrap() > 0);
        let at = ok(&board, &run, daemon, &["bom", "--rev", "label:A"]);
        assert_eq!(
            at["lines"], bom["lines"],
            "the release reads as the working files"
        );
        ok(&board, &run, daemon, &["bom", "--out", "bom.csv"]);
        let csv = std::fs::read_to_string(board.join("bom.csv")).unwrap();
        assert!(
            csv.lines().count() == bom["lines"].as_array().unwrap().len() + 1,
            "{csv}"
        );
        // A component's value edited between two warm BOMs shows in the
        // second (#976: the session's netlist goes when the files move);
        // put back, the BOM reads as before.
        let file = component_file_of(&board, &comp);
        let was = std::fs::read(&file).unwrap();
        let mut v: Value = serde_json::from_slice(&was).unwrap();
        v["value"] = json!("4k7 edited");
        std::fs::write(
            &file,
            format!("{}\n", serde_json::to_string_pretty(&v).unwrap()),
        )
        .unwrap();
        let edited = ok(&board, &run, daemon, &["bom"]);
        assert!(
            edited["lines"]
                .as_array()
                .unwrap()
                .iter()
                .any(|l| l["value"] == "4k7 edited"),
            "{edited}"
        );
        std::fs::write(&file, &was).unwrap();
        let back = ok(&board, &run, daemon, &["bom"]);
        assert_eq!(back["lines"], bom["lines"], "put back");
        // The library moves to B; the pin follows; the diff says so.
        edit_footprint_of(&lib, &comp, "edited");
        ok(&lib, &run, daemon, &["release", "propose", "--all"]);
        git(&top, &["add", "-A"]);
        git(&top, &["commit", "-q", "-m", "library B"]);
        ok(
            &board,
            &run,
            daemon,
            &["lib", "pin", &format!("passives/{comp}"), "--latest"],
        );
        let diff = ok(&board, &run, daemon, &["bom", "diff"]);
        assert_eq!(diff["summary"]["changed"], 1, "{diff}");
        assert_eq!(
            diff["changed"][0]["revision"],
            json!({"from": "A", "to": "B"}),
            "{diff}"
        );
        git(&top, &["add", "-A"]);
        git(&top, &["commit", "-q", "-m", "board at B"]);
        // #1078: the line revalued (every component placing it) reads as
        // one changed row; then the files are put back.
        let mut kept = Vec::new();
        for b in std::fs::read_dir(board.join("blocks")).unwrap() {
            for f in std::fs::read_dir(b.unwrap().path().join("components"))
                .into_iter()
                .flatten()
            {
                let f = f.unwrap().path();
                let was = std::fs::read(&f).unwrap();
                let mut v: Value = serde_json::from_slice(&was).unwrap();
                if v["of"]["id"] == comp.as_str() {
                    v["value"] = json!("330k");
                    std::fs::write(
                        &f,
                        format!("{}\n", serde_json::to_string_pretty(&v).unwrap()),
                    )
                    .unwrap();
                    kept.push((f, was));
                }
            }
        }
        assert!(!kept.is_empty());
        let d2 = ok(&board, &run, daemon, &["bom", "diff"]);
        assert_eq!(
            d2["summary"],
            json!({"added": 0, "removed": 0, "changed": 1}),
            "{d2}"
        );
        assert_eq!(d2["changed"][0]["value"]["to"], "330k", "{d2}");
        for (f, was) in kept {
            std::fs::write(f, was).unwrap();
        }
        // Where-used, in the library: the board's working design at B, and
        // its release A.
        let w = ok(
            &lib,
            &run,
            daemon,
            &["where-used", &comp, "--no-dependents"],
        );
        assert_eq!(w["working"][0]["design"], "board", "{w}");
        assert_eq!(w["working"][0]["label"], "B", "{w}");
        assert_eq!(w["working"][0]["folder"], "board", "{w}");
        let r = &w["released"][0];
        assert_eq!(
            (
                r["design"].as_str(),
                r["release"].as_str(),
                r["label"].as_str()
            ),
            (Some("board"), Some("A"), Some("A")),
            "{w}"
        );
        let only_a = ok(
            &lib,
            &run,
            daemon,
            &["where-used", &comp, "--label", "A", "--no-dependents"],
        );
        assert!(only_a["working"].as_array().unwrap().is_empty(), "{only_a}");
        // Another checkout of the repository, searched with --in.
        let other = d.path().join("other");
        git(
            d.path(),
            &[
                "clone",
                "-q",
                top.to_str().unwrap(),
                other.to_str().unwrap(),
            ],
        );
        let w = ok(
            &lib,
            &run,
            daemon,
            &["where-used", &comp, "--in", other.to_str().unwrap()],
        );
        // The answer names the clone by its real path: macOS's temporary
        // folder is /private/var behind /var, and Windows' is under the
        // long name behind RUNNER~1 (the dry runs of ryueda 5.D).
        let real = ryueda::source::plain(other.canonicalize().unwrap());
        assert!(
            w["working"].as_array().unwrap().iter().any(|r| r["folder"]
                .as_str()
                .unwrap()
                .starts_with(real.to_str().unwrap())),
            "{w}"
        );
        assert_eq!(w["dependents"].as_array().unwrap().len(), 1, "{w}");
        if daemon {
            ok(&board, &run, true, &["daemon", "stop"]);
            ok(&lib, &run, true, &["daemon", "stop"]);
        }
    }
}

#[test]
fn a_library_in_another_repository_is_fetched_pinned_updated_and_refused_when_rewritten() {
    for daemon in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let run = d.path().join("run");
        let libs = d.path().join("libs");
        std::fs::create_dir_all(&libs).unwrap();
        let (lib, parts) = library(&libs, &run, daemon);
        let comp = parts.iter().find(|p| p.starts_with("r_")).unwrap().clone();
        ok(&lib, &run, daemon, &["release", "propose", "--all"]);
        git(&libs, &["add", "-A"]);
        git(&libs, &["commit", "-q", "-m", "library A"]);
        let top = d.path().join("boards");
        std::fs::create_dir_all(&top).unwrap();
        let board = breakout_in_git(&top, &run);
        let url = format!("file://{}", libs.display());
        let v = ok(
            &board,
            &run,
            daemon,
            &["lib", "add", "passives", "--url", &url, "--path", "lib"],
        );
        assert!(v["library"]["project"].is_string(), "{v}");
        // At working: library_foreign_working; pinned: locked.
        let target = format!("passives/{comp}");
        let (code, v) = ryueda(&board, &run, daemon, &["lib", "pin", &target, "--working"]);
        assert_ne!(code, 0);
        assert_eq!(v["error"]["code"], "library_foreign_working", "{v}");
        ok(&board, &run, daemon, &["lib", "pin", &target, "--latest"]);
        assert!(board.join("ryueda.lock").exists());
        place_from_passives(&board, &comp);
        let (_, check) = ryueda(&board, &run, daemon, &["check"]);
        let report = match check.get("result") {
            Some(r) => r.clone(),
            None => check["error"]["details"]["report"].clone(),
        };
        assert!(
            report.is_object() && report.get("deps").is_none(),
            "{check}"
        );
        // The library releases B; fetched, outdated, updated.
        edit_footprint_of(&lib, &comp, "edited");
        ok(&lib, &run, daemon, &["release", "propose", "--all"]);
        git(&libs, &["add", "-A"]);
        git(&libs, &["commit", "-q", "-m", "library B"]);
        let f = ok(&board, &run, daemon, &["lib", "fetch"]);
        assert_eq!(f["fetched"][0]["branches"][0]["changed"], true, "{f}");
        let o = ok(&board, &run, daemon, &["lib", "outdated"]);
        assert_eq!(o["outdated"][0]["latest"], "B", "{o}");
        let dry = ok(&board, &run, daemon, &["lib", "update", "--dry-run"]);
        assert_eq!(dry["schema"], ryueda::OUTPUT_SCHEMA, "{dry}");
        assert_eq!(dry["moved"][0]["to"], "B", "{dry}");
        let files =
            || ["ryueda.json", "ryueda.lock"].map(|f| std::fs::read(board.join(f)).unwrap());
        let before = files();
        let v = ok(&board, &run, daemon, &["lib", "update"]);
        assert_eq!(v["lock_changed"], true, "{v}");
        // One change: undo (the daemon's) restores the manifest and the
        // lock, redo both.
        let after = files();
        assert_ne!(before, after);
        if daemon {
            ok(&board, &run, true, &["undo"]);
            assert!(files() == before, "undo of lib update");
            ok(&board, &run, true, &["redo"]);
            assert!(files() == after, "redo of lib update");
        }
        let diff = ok(&board, &run, daemon, &["diff"]);
        assert!(
            diff.get("pins").is_some() && diff.get("deps").is_some(),
            "{diff}"
        );
        let u = ok(&board, &run, daemon, &["lib", "uses"]);
        assert_eq!(u["working"][0]["places"][0]["alias"], "passives", "{u}");
        assert_eq!(u["working"][0]["places"][0]["label"], "B", "{u}");
        // The library's history rewritten: B released again at another
        // commit. The pin is refused until updated.
        git(&libs, &["reset", "-q", "--hard", "HEAD~1"]);
        edit_footprint_of(&lib, &comp, "edited again");
        ok(&lib, &run, daemon, &["release", "propose", "--all"]);
        git(&libs, &["add", "-A"]);
        git(&libs, &["commit", "-q", "-m", "library B again"]);
        ok(&board, &run, daemon, &["lib", "fetch"]);
        let (_, check) = ryueda(&board, &run, daemon, &["check"]);
        assert!(
            check.to_string().contains("dependency_rewritten"),
            "{check}"
        );
        // Updating is the decision: the lock moves to what it has now.
        let v = ok(&board, &run, daemon, &["lib", "update"]);
        assert_eq!(v["lock_changed"], true, "{v}");
        let (_, check) = ryueda(&board, &run, daemon, &["check"]);
        assert!(
            !check.to_string().contains("dependency_rewritten"),
            "{check}"
        );
        if daemon {
            ok(&board, &run, true, &["daemon", "stop"]);
        }
    }
}

/// #1472 (#1486): the organisation style from a library in another
/// repository. `project edit --style-from` pins its `style.json` in the
/// lock at its release branch's tip; its locks hold; `lib outdated` and
/// `lib update` move it as they move a component's label.
#[test]
fn an_organisation_style_from_another_repository_is_pinned() {
    let d = tempfile::tempdir().unwrap();
    let run = d.path().join("run");
    let libs = d.path().join("libs");
    std::fs::create_dir_all(&libs).unwrap();
    let (lib, _) = library(&libs, &run, false);
    let style = |title: &str| {
        format!(
            r#"{{"kind": "ryueda.style", "format": 1, "locks": ["title_block"], "title_block": {{"title": "{title}"}}}}"#
        )
    };
    std::fs::write(lib.join("style.json"), style("{title}")).unwrap();
    git(&libs, &["add", "-A"]);
    git(&libs, &["commit", "-q", "-m", "the style"]);
    let first = git_out(&libs, &["rev-parse", "HEAD"]).trim().to_owned();
    let top = d.path().join("boards");
    std::fs::create_dir_all(&top).unwrap();
    let board = breakout_in_git(&top, &run);
    let url = format!("file://{}", libs.display());
    ok(
        &board,
        &run,
        false,
        &["lib", "add", "passives", "--url", &url, "--path", "lib"],
    );
    // The organisation's title reads {title}, locked: the project sets
    // the property first, as the write guard refuses an error it brings.
    ok(
        &board,
        &run,
        false,
        &["project", "edit", "--property", "title=Breakout"],
    );
    ok(
        &board,
        &run,
        false,
        &["project", "edit", "--style-from", "passives"],
    );
    let lock: Value =
        serde_json::from_slice(&std::fs::read(board.join("ryueda.lock")).unwrap()).unwrap();
    let pinned = lock["projects"]
        .as_object()
        .unwrap()
        .values()
        .next()
        .unwrap()["style"]
        .clone();
    assert_eq!(pinned, json!(first), "{lock}");
    // The style is read at the pin: unsetting the property it locks is
    // refused, naming the pinned file.
    let (code, v) = ryueda(
        &board,
        &run,
        false,
        &["project", "edit", "--unset-property", "title"],
    );
    assert_ne!(code, 0, "{v}");
    let text = v.to_string();
    assert!(text.contains("title_block_property_unset"), "{v}");
    assert!(text.contains("@passives/style.json"), "{v}");
    let (_, v) = ryueda(&board, &run, false, &["check"]);
    assert!(!v.to_string().contains("title_block_property_unset"), "{v}");
    // The project's own style may not set a locked field.
    std::fs::write(
        board.join("style.json"),
        r#"{"kind": "ryueda.style", "format": 1, "title_block": {"title": "Mine"}}"#,
    )
    .unwrap();
    let (_, v) = ryueda(&board, &run, false, &["check"]);
    assert!(v.to_string().contains("style_locked"), "{v}");
    std::fs::remove_file(board.join("style.json")).unwrap();
    // The library's style moves on: outdated, then updated.
    std::fs::write(lib.join("style.json"), style("{design}")).unwrap();
    git(&libs, &["add", "-A"]);
    git(&libs, &["commit", "-q", "-m", "the style again"]);
    let second = git_out(&libs, &["rev-parse", "HEAD"]).trim().to_owned();
    ok(&board, &run, false, &["lib", "fetch"]);
    let o = ok(&board, &run, false, &["lib", "outdated"]);
    let entry = o["outdated"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["style"] == true)
        .unwrap_or_else(|| panic!("{o}"))
        .clone();
    assert_eq!(
        (entry["pinned"].clone(), entry["latest"].clone()),
        (json!(first), json!(second)),
        "{o}"
    );
    let u = ok(&board, &run, false, &["lib", "update"]);
    assert!(u.to_string().contains(&second), "{u}");
    let o = ok(&board, &run, false, &["lib", "outdated"]);
    assert!(
        o["outdated"]
            .as_array()
            .unwrap()
            .iter()
            .all(|x| x["style"] != true),
        "{o}"
    );
    // `lib pin --style` pins the newest commit too (#1946).
    std::fs::write(lib.join("style.json"), style("{design} 3")).unwrap();
    git(&libs, &["add", "-A"]);
    git(&libs, &["commit", "-q", "-m", "the style a third time"]);
    let third = git_out(&libs, &["rev-parse", "HEAD"]).trim().to_owned();
    ok(&board, &run, false, &["lib", "fetch"]);
    let v = ok(&board, &run, false, &["lib", "pin", "passives", "--style"]);
    assert!(v.to_string().contains(&third), "{v}");
    // A lock that holds nothing is no file.
    let locked = || std::fs::read_to_string(board.join("ryueda.lock")).unwrap_or_default();
    assert!(locked().contains(&third), "{}", locked());
    // This project's own library has no alias to pin.
    let (code, v) = ryueda(&board, &run, false, &["lib", "pin", "self", "--style"]);
    assert_ne!(code, 0, "{v}");
    assert_eq!(v["error"]["code"], "library_missing", "{v}");
    // The style let go: its pin goes, and the alias it came from is
    // refused as one the style doesn't come from.
    ok(
        &board,
        &run,
        false,
        &["project", "edit", "--style-from", ""],
    );
    assert!(!locked().contains("\"style\""), "{}", locked());
    let (code, v) = ryueda(&board, &run, false, &["lib", "pin", "passives", "--style"]);
    assert_ne!(code, 0, "{v}");
    assert!(
        v["error"]["message"]
            .as_str()
            .unwrap()
            .contains("style doesn't come from passives"),
        "{v}"
    );
}

/// #1472, review: doctor's lock repair keeps the organisation style's
/// pin, and a lock that lacks it is an issue repaired like a label's.
#[test]
fn doctor_keeps_and_restores_the_style_pin() {
    let d = tempfile::tempdir().unwrap();
    let run = d.path().join("run");
    let libs = d.path().join("libs");
    std::fs::create_dir_all(&libs).unwrap();
    let (lib, _) = library(&libs, &run, false);
    std::fs::write(
        lib.join("style.json"),
        r#"{"kind": "ryueda.style", "format": 1, "title_block": {"title": "{title}"}}"#,
    )
    .unwrap();
    git(&libs, &["add", "-A"]);
    git(&libs, &["commit", "-q", "-m", "the style"]);
    let tip = git_out(&libs, &["rev-parse", "HEAD"]).trim().to_owned();
    let top = d.path().join("boards");
    std::fs::create_dir_all(&top).unwrap();
    let board = breakout_in_git(&top, &run);
    let url = format!("file://{}", libs.display());
    ok(
        &board,
        &run,
        false,
        &["lib", "add", "passives", "--url", &url, "--path", "lib"],
    );
    ok(
        &board,
        &run,
        false,
        &["project", "edit", "--style-from", "passives"],
    );
    let lock_path = board.join("ryueda.lock");
    let read = || -> Value { serde_json::from_slice(&std::fs::read(&lock_path).unwrap()).unwrap() };
    let project = read()["projects"]
        .as_object()
        .unwrap()
        .keys()
        .next()
        .unwrap()
        .clone();
    let repaired = |code: &str| -> Value {
        let (_, v) = ryueda(&board, &run, false, &["doctor"]);
        let issue = v["result"]["issues"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["code"] == code)
            .unwrap_or_else(|| panic!("doctor reports {code}: {v}"))
            .clone();
        let id = issue["repairs"][0]["id"].as_str().unwrap().to_owned();
        let (c, r) = ryueda(&board, &run, false, &["doctor", "--repair", &id]);
        assert_eq!(c, 0, "{r}");
        read()
    };
    // A stale label nothing pins: the repair drops it, keeping the style.
    let mut l = read();
    l["projects"][&project]["labels"]["r_stale/A1"] =
        json!({"commit": tip, "content": "0".repeat(64)});
    std::fs::write(
        &lock_path,
        format!("{}\n", serde_json::to_string_pretty(&l).unwrap()),
    )
    .unwrap();
    let after = repaired("lock_unused");
    assert_eq!(after["projects"][&project]["style"], json!(tip), "{after}");
    assert_eq!(after["projects"][&project]["labels"], json!({}), "{after}");
    // The style's pin lost by hand: reported, and written again.
    let mut l = read();
    l["projects"][&project]
        .as_object_mut()
        .unwrap()
        .remove("style");
    std::fs::write(
        &lock_path,
        format!("{}\n", serde_json::to_string_pretty(&l).unwrap()),
    )
    .unwrap();
    let after = repaired("dependency_unlocked");
    assert_eq!(after["projects"][&project]["style"], json!(tip), "{after}");
}

/// #1477: a footprint pinned from another repository keeps its model's
/// bytes, and `board mcad` writes them; the design project has no copy.
#[test]
fn a_pinned_librarys_models_go_into_the_pcba() {
    let model = std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/models/box_1x2x3.step"),
    )
    .unwrap();
    pinned_models_go_into_the_pcba(model);
}

/// Review of #1477: a pinned model whose bytes aren't UTF-8 (real STEP
/// files carry Latin-1 names) is written byte for byte, not dropped.
#[test]
fn a_pinned_latin_1_model_goes_into_the_pcba() {
    let mut model = std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/models/box_1x2x3.step"),
    )
    .unwrap();
    let at = model.windows(10).position(|w| w == b"FILE_NAME(").unwrap() + 11;
    model.splice(at..at, *b"caf\xe9 ");
    assert!(std::str::from_utf8(&model).is_err());
    pinned_models_go_into_the_pcba(model);
}

fn pinned_models_go_into_the_pcba(model: Vec<u8>) {
    let d = tempfile::tempdir().unwrap();
    let run = d.path().join("run");
    let libs = d.path().join("libs");
    std::fs::create_dir_all(&libs).unwrap();
    let (lib, parts) = library(&libs, &run, false);
    let comp = parts.iter().find(|p| p.starts_with("r_")).unwrap().clone();
    std::fs::create_dir_all(lib.join("library/models")).unwrap();
    std::fs::write(lib.join("library/models/box_1x2x3.step"), &model).unwrap();
    let c: Value = serde_json::from_slice(
        &std::fs::read(lib.join(format!("library/components/{comp}.json"))).unwrap(),
    )
    .unwrap();
    let fp = c["footprints"][0]["footprint"]["id"].as_str().unwrap();
    ok(
        &lib,
        &run,
        false,
        &[
            "footprint",
            "edit",
            fp,
            "--ops",
            r#"[{"op": "add", "model": null, "path": "library/models/box_1x2x3.step"}]"#,
        ],
    );
    ok(&lib, &run, false, &["release", "propose", "--all"]);
    git(&libs, &["add", "-A"]);
    git(&libs, &["commit", "-q", "-m", "library A"]);
    let top = d.path().join("boards");
    std::fs::create_dir_all(&top).unwrap();
    let board = breakout_in_git(&top, &run);
    let url = format!("file://{}", libs.display());
    ok(
        &board,
        &run,
        false,
        &["lib", "add", "passives", "--url", &url, "--path", "lib"],
    );
    ok(
        &board,
        &run,
        false,
        &["lib", "pin", &format!("passives/{comp}"), "--latest"],
    );
    place_from_passives(&board, &comp);
    for args in breakout_board::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        ok(&board, &run, false, &args);
    }
    assert!(
        !board.join("library/models").exists(),
        "no copy in the design"
    );
    let a = ok(
        &board,
        &run,
        false,
        &["board", "mcad", breakout_board::BOARD, "--out", "m"],
    );
    assert_eq!(a["counts"]["models"], 1, "{a}");
    assert_eq!(a["findings"], json!([]), "{a}");
    assert!(
        a["models"][0].get("text").is_none(),
        "the text goes to the file: {a}"
    );
    let b3 = blake3::hash(&model).to_hex().to_string();
    assert_eq!(
        std::fs::read(board.join(format!("m/models/{b3}.step"))).unwrap(),
        model
    );
}

/// #1477, review: a design library's component whose footprint is in
/// another library (unpinned, its working tree) has its models looked up
/// where the footprint was read, not in the component's library.
#[test]
fn a_footprint_from_another_library_brings_its_models() {
    let d = tempfile::tempdir().unwrap();
    let run = d.path().join("run");
    let libs = d.path().join("libs");
    std::fs::create_dir_all(&libs).unwrap();
    let (lib, parts) = library(&libs, &run, false);
    let comp = parts.iter().find(|p| p.starts_with("r_")).unwrap().clone();
    let model = std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/models/box_1x2x3.step"),
    )
    .unwrap();
    std::fs::create_dir_all(lib.join("library/models")).unwrap();
    std::fs::write(lib.join("library/models/box_1x2x3.step"), &model).unwrap();
    let c: Value = serde_json::from_slice(
        &std::fs::read(lib.join(format!("library/components/{comp}.json"))).unwrap(),
    )
    .unwrap();
    let fp = c["footprints"][0]["footprint"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    ok(
        &lib,
        &run,
        false,
        &[
            "footprint",
            "edit",
            &fp,
            "--ops",
            r#"[{"op": "add", "model": null, "path": "library/models/box_1x2x3.step"}]"#,
        ],
    );
    let top = d.path().join("boards");
    std::fs::create_dir_all(&top).unwrap();
    let board = breakout_in_git(&top, &run);
    // A library beside the design in its repository, by its path: its
    // working tree.
    fn copy(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for e in std::fs::read_dir(from).unwrap() {
            let e = e.unwrap();
            if e.file_type().unwrap().is_dir() {
                copy(&e.path(), &to.join(e.file_name()));
            } else {
                std::fs::copy(e.path(), to.join(e.file_name())).unwrap();
            }
        }
    }
    copy(&lib, &top.join("passives"));
    ok(
        &board,
        &run,
        false,
        &["lib", "add", "passives", "../passives"],
    );
    // The design's own component names the other library's footprint.
    let own = board.join(format!("library/components/{comp}.json"));
    let mut v: Value = serde_json::from_slice(&std::fs::read(&own).unwrap()).unwrap();
    for u in v["footprints"].as_array_mut().unwrap() {
        u["footprint"]["library"] = json!("passives");
    }
    std::fs::write(
        &own,
        format!("{}\n", serde_json::to_string_pretty(&v).unwrap()),
    )
    .unwrap();
    for args in breakout_board::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        ok(&board, &run, false, &args);
    }
    let a = ok(
        &board,
        &run,
        false,
        &["board", "mcad", breakout_board::BOARD, "--out", "m"],
    );
    assert_eq!(a["findings"], json!([]), "{a}");
    assert_eq!(a["counts"]["models"], 1, "{a}");
    let b3 = blake3::hash(&model).to_hex().to_string();
    assert_eq!(
        std::fs::read(board.join(format!("m/models/{b3}.step"))).unwrap(),
        model
    );
}

/// The buck with its board laid out (ryueda 7.G's fixture), committed in
/// a repository of its own under `dir`: its top and project folders
/// (plan 14.D).
fn buck_board_project(dir: &Path) -> (PathBuf, PathBuf) {
    let top = dir.join("repo");
    let run = dir.join("run");
    std::fs::create_dir_all(&top).unwrap();
    git(&top, &["init", "-q"]);
    let board = top.join("buck");
    std::fs::create_dir_all(&board).unwrap();
    ok(&board, &run, false, &["init"]);
    for (path, text) in buck_parts::footprints() {
        let at = board.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
    for args in buck::script()
        .into_iter()
        .chain(buck_parts::script())
        .chain(buck_board::script())
    {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        ok(&board, &run, false, &args);
    }
    git(&top, &["add", "-A"]);
    git(&top, &["commit", "-q", "-m", "buck"]);
    (top, board)
}

/// A board is a part of its own, with its kind and the notice of a
/// random-looking ID (plan 14.D).
#[test]
fn a_board_is_a_part_with_properties_and_a_notice() {
    let dir = tempfile::tempdir().unwrap();
    let (_top, board) = buck_board_project(dir.path());
    let run = dir.path().join("run");
    let v = ok(&board, &run, false, &["props", "show", buck_board::BOARD]);
    assert_eq!(v["kind"], "board", "{v}");
    assert!(
        v["notices"]
            .as_array()
            .is_some_and(|n| n.iter().any(|n| n["code"] == "board_id_random")),
        "{v}"
    );
    assert_eq!(v["state"]["state"], "in_work", "{v}");
    let (code, v) = ryueda(&board, &run, false, &["props", "show", "nope"]);
    assert_ne!(code, 0);
    assert_eq!(v["error"]["code"], "not_found");
    assert!(
        v["error"]["message"]
            .as_str()
            .unwrap()
            .contains("design or board"),
        "{v}"
    );
}

/// `release list` names each part's kind (ryupdm 9.A): the buck's design
/// and its bare board, and a library's components.
#[test]
fn release_list_names_each_parts_kind() {
    let dir = tempfile::tempdir().unwrap();
    let (_top, board) = buck_board_project(dir.path());
    let run = dir.path().join("run");
    for daemon in [false, true] {
        let v = ok(&board, &run, daemon, &["release", "list"]);
        let kind = |part: &str| {
            v["parts"]
                .as_array()
                .unwrap()
                .iter()
                .find(|p| p["part"] == part)
                .unwrap_or_else(|| panic!("no part {part}: {}", v["parts"]))["kind"]
                .clone()
        };
        assert_eq!(kind(buck_board::BOARD), "board");
        assert_eq!(kind("supply"), "design");
    }
    ryueda(&board, &run, true, &["daemon", "stop"]);
    let lib_dir = tempfile::tempdir().unwrap();
    let top = lib_dir.path().join("repo");
    std::fs::create_dir_all(&top).unwrap();
    let lib_run = lib_dir.path().join("run");
    let (lib, _) = library(&top, &lib_run, false);
    let v = ok(&lib, &lib_run, false, &["release", "list"]);
    let parts = v["parts"].as_array().unwrap();
    assert!(!parts.is_empty(), "{v}");
    assert!(
        parts.iter().all(|p| p["kind"] == "component"),
        "{}",
        v["parts"]
    );
}

/// A board's readiness is its DRC and its properties (plan 14.D): the
/// buck's clean board lacks only its number; TP3 moved onto an SS track
/// gives a `board_drc_error` with the finding.
#[test]
fn a_boards_readiness_is_its_drc_and_its_properties() {
    let dir = tempfile::tempdir().unwrap();
    let (_top, board) = buck_board_project(dir.path());
    let run = dir.path().join("run");
    let b = buck_board::BOARD;
    ok(&board, &run, false, &["pdm", "init"]);
    let problems = |board: &Path| -> Vec<Value> {
        let v = ok(board, &run, false, &["release", "propose", b, "--dry-run"]);
        v["parts"][0]["problems"]
            .as_array()
            .cloned()
            .unwrap_or_default()
    };
    let clean = problems(&board);
    assert!(
        !clean.is_empty() && clean.iter().all(|p| p["code"] == "property_invalid"),
        "{clean:?}"
    );
    let (_ours, theirs) = buck_board::sides();
    for args in theirs {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        ok(&board, &run, false, &args);
    }
    ok(
        &board,
        &run,
        false,
        // 15.A: via 2gpn6wvatz in TP3/1 (drc_via_in_pad); the readiness is the point
        &[
            "board",
            "place",
            b,
            "TP3",
            "--at",
            "4.5,2.5",
            "--allow-errors",
        ],
    );
    let found = problems(&board);
    // TP3's: the theirs side's stub track is a board_drc_error of its own
    // (copper_dangling, #1388), so the finding is picked by its code.
    let drc = found
        .iter()
        .find(|p| {
            p["code"] == "board_drc_error"
                && p["details"]["finding"]["code"] == "net_claim_mismatch"
        })
        .unwrap_or_else(|| panic!("{found:?}"));
    assert_eq!(drc["details"]["board"], b);
}

/// A board that doesn't check is one readiness error (#1561): its check's
/// error once, not again through PI's and each SI channel's check.
#[test]
fn a_board_that_doesnt_check_is_one_readiness_error() {
    let dir = tempfile::tempdir().unwrap();
    let (_top, board) = buck_board_project(dir.path());
    let run = dir.path().join("run");
    let b = buck_board::BOARD;
    ok(&board, &run, false, &["pdm", "init"]);
    std::fs::write(board.join(format!("boards/{b}/board.json")), "{").unwrap();
    for daemon in [false, true] {
        let (_, v) = ryueda(
            &board,
            &run,
            daemon,
            &["release", "propose", b, "--dry-run"],
        );
        let found = v["result"]["parts"][0]["problems"]
            .as_array()
            .cloned()
            .unwrap_or_else(|| panic!("no problems: {v}"));
        let board_errors: Vec<&Value> = found
            .iter()
            .filter(|p| p["code"] != "property_invalid")
            .collect();
        assert_eq!(board_errors.len(), 1, "{found:#?}");
    }
    ryueda(&board, &run, true, &["daemon", "stop"]);
}

/// A board's proposal records its own content and its results, `drc` and
/// `islands` (plan 14.D).
#[test]
fn a_boards_proposal_records_its_drc_and_islands() {
    let dir = tempfile::tempdir().unwrap();
    let (_top, board) = buck_board_project(dir.path());
    let run = dir.path().join("run");
    let b = buck_board::BOARD;
    ok(&board, &run, false, &["pdm", "init"]);
    ok(&board, &run, false, &["props", "set", b, "number=PCB-0001"]);
    ok(&board, &run, false, &["release", "propose", b]);
    let rec: Value =
        serde_json::from_slice(&std::fs::read(board.join(format!("releases/{b}/A.json"))).unwrap())
            .unwrap();
    let keys: Vec<&String> = rec["results"].as_object().unwrap().keys().collect();
    assert_eq!(keys, ["drc", "islands"], "{rec}");
    let files = ryueda::session::current(&board).unwrap();
    let id = ryueda::id::Id::parse(b, "part").unwrap();
    use ryupdm::product::Product;
    assert_eq!(
        rec["content"],
        <ryueda::Eda as Product>::content(&files, &id).unwrap()
    );
}

/// Where-used of a board is the design that assembles it (plan 14.D).
#[test]
fn a_boards_where_used_is_its_design() {
    let dir = tempfile::tempdir().unwrap();
    let (_top, board) = buck_board_project(dir.path());
    let run = dir.path().join("run");
    let v = ok(&board, &run, false, &["where-used", buck_board::BOARD]);
    assert_eq!(v["part"], buck_board::BOARD);
    assert_eq!(
        v["working"],
        json!([{"design": "supply", "quantity": 1}]),
        "{v}"
    );
    assert_eq!(v["released"], json!([]));
}

/// The buck's board numbered, released at A, committed so the release is
/// official (plan 14.D).
fn release_buck_board(top: &Path, board: &Path, run: &Path) {
    let b = buck_board::BOARD;
    ok(board, run, false, &["pdm", "init"]);
    ok(board, run, false, &["props", "set", b, "number=PCB-0001"]);
    ok(board, run, false, &["release", "propose", b]);
    git(top, &["add", "-A"]);
    git(top, &["commit", "-q", "-m", "board A"]);
}

/// A board releases before its design, becomes official and is tagged
/// as any part (plan 14.D).
#[test]
fn a_board_releases_before_its_design_and_is_tagged() {
    let dir = tempfile::tempdir().unwrap();
    let (top, board) = buck_board_project(dir.path());
    let run = dir.path().join("run");
    let b = buck_board::BOARD;
    release_buck_board(&top, &board, &run);
    let v = ok(&board, &run, false, &["release", "list", b]);
    assert_eq!(v["parts"][0]["state"], "released", "{v}");
    let v = ok(&board, &run, false, &["release", "sync"]);
    assert_eq!(v["created"].as_array().unwrap().len(), 1, "{v}");
    let tags = git_out(&top, &["tag", "-l"]);
    assert!(tags.contains(&format!("ryupdm/buck/{b}/A")), "{tags}");
    // The design that assembles it is still in work.
    let v = ok(&board, &run, false, &["release", "list", "supply"]);
    assert_eq!(v["parts"][0]["state"], "in_work", "{v}");
}

/// A design waits for its board to be released as it is (plan 14.D).
#[test]
fn a_design_waits_for_its_board_to_be_released() {
    let dir = tempfile::tempdir().unwrap();
    let (top, board) = buck_board_project(dir.path());
    let run = dir.path().join("run");
    let b = buck_board::BOARD;
    ok(&board, &run, false, &["pdm", "init"]);
    let problems = || -> Vec<Value> {
        let v = ok(
            &board,
            &run,
            false,
            &["release", "propose", "supply", "--dry-run"],
        );
        v["parts"][0]["problems"]
            .as_array()
            .cloned()
            .unwrap_or_default()
    };
    let found = problems();
    let p = found
        .iter()
        .find(|p| p["code"] == "board_not_released")
        .unwrap_or_else(|| panic!("{found:?}"));
    assert_eq!(p["details"]["board"], b);
    assert_eq!(p["details"]["status"], "in_work");
    release_buck_board(&top, &board, &run);
    assert!(
        problems().iter().all(|p| p["code"] != "board_not_released"),
        "released as it is"
    );
}

/// A board's rails' unwaived PI errors are `board_drc_error`s of its
/// readiness, and a design's recorded reviews' open errors are problems
/// of its own until waived (ryueda 12.F).
#[test]
fn rails_and_reviews_errors_hold_a_release_back() {
    let dir = tempfile::tempdir().unwrap();
    let (_top, board) = buck_board_project(dir.path());
    let run = dir.path().join("run");
    let b = buck_board::BOARD;
    ok(&board, &run, false, &["pdm", "init"]);
    let problems = |part: &str| -> Vec<Value> {
        let v = ok(
            &board,
            &run,
            false,
            &["release", "propose", part, "--dry-run"],
        );
        v["parts"][0]["problems"]
            .as_array()
            .cloned()
            .unwrap_or_default()
    };
    let pi = |found: &[Value]| -> Vec<String> {
        found
            .iter()
            .filter(|p| p["code"] == "board_drc_error")
            .filter_map(|p| p["details"]["finding"]["code"].as_str())
            .filter(|c| c.starts_with("pi_"))
            .map(str::to_owned)
            .collect()
    };
    for args in buck_board::pi() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        ok(&board, &run, false, &args);
    }
    let clean = problems(b);
    assert!(pi(&clean).is_empty(), "{clean:?}");
    for args in buck_board::pi_faults() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        ok(&board, &run, false, &args);
    }
    let found = problems(b);
    assert!(pi(&found).contains(&"pi_ir_drop".to_owned()), "{found:?}");
    // A review's open error holds the design back until it is waived.
    let review = |p: &Value| p["code"] == "review_divider_ratio";
    assert!(!problems("supply").iter().any(review));
    ok(
        &board,
        &run,
        false,
        &["review", "record", "add", "--id", "r1"],
    );
    let f = ok(
        &board,
        &run,
        false,
        &[
            "review",
            "record",
            "finding",
            "r1",
            "--code",
            "review_divider_ratio",
            "--severity",
            "error",
            "--ref",
            "buck/u1/5",
            "--message",
            "check the divider",
        ],
    );
    let fid = f["finding"].as_str().unwrap().to_owned();
    let found = problems("supply");
    assert!(found.iter().any(review), "{found:?}");
    ok(
        &board,
        &run,
        false,
        &[
            "review",
            "record",
            "waive",
            "r1",
            &fid,
            "--reason",
            "as the datasheet sets it",
        ],
    );
    assert!(!problems("supply").iter().any(review));
}

/// The buck's design's release problems with a review's verdict given
/// (ryueda 22.F): the problems `release propose --dry-run` lists.
fn verdict_problems(verdict: &str) -> Vec<Value> {
    let dir = tempfile::tempdir().unwrap();
    let (_top, board) = buck_board_project(dir.path());
    let run = dir.path().join("run");
    ok(&board, &run, false, &["pdm", "init"]);
    ok(
        &board,
        &run,
        false,
        &["review", "record", "add", "--id", "r1"],
    );
    ok(
        &board,
        &run,
        false,
        &[
            "review",
            "record",
            "verdict",
            "r1",
            verdict,
            "--summary",
            "the divider's tolerance is unchecked",
        ],
    );
    let v = ok(
        &board,
        &run,
        false,
        &["release", "propose", "supply", "--dry-run"],
    );
    v["parts"][0]["problems"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

#[test]
fn release_check_refuses_a_not_ready_review() {
    let found = verdict_problems("not_ready");
    let p = found
        .iter()
        .find(|p| p["code"] == "review_not_ready")
        .unwrap_or_else(|| panic!("{found:?}"));
    assert_eq!(p["details"]["review"], "r1", "{p}");
    let m = p["message"].as_str().unwrap();
    assert!(
        m.contains("r1") && m.contains("review record verdict"),
        "{m}"
    );
}

#[test]
fn a_ready_verdict_lets_release_through() {
    let found = verdict_problems("ready");
    assert!(
        !found.iter().any(|p| p["code"] == "review_not_ready"),
        "{found:?}"
    );
}

/// A design's results cover its boards, by flat names (plan 14.D): a
/// record's result names are IDs.
#[test]
fn a_designs_results_cover_its_boards() {
    let dir = tempfile::tempdir().unwrap();
    let (_top, board) = buck_board_project(dir.path());
    let files = ryueda::session::current(&board).unwrap();
    let d = ryueda::id::Id::parse("supply", "part").unwrap();
    let r =
        ryueda::pdm::release::results(&board, &files, &d, &ryueda::pin::Pins::default()).unwrap();
    let b = buck_board::BOARD;
    let keys: Vec<&str> = r.keys().map(String::as_str).collect();
    assert_eq!(
        keys,
        [
            format!("drc_{b}").as_str(),
            "erc",
            format!("islands_{b}").as_str(),
            "netlist"
        ],
        "{r:?}"
    );
    let bid = ryueda::id::Id::parse(b, "part").unwrap();
    let own =
        ryueda::pdm::release::results(&board, &files, &bid, &ryueda::pin::Pins::default()).unwrap();
    assert_eq!(r[&format!("drc_{b}")], own["drc"], "the board's own");
}

/// A board whose file can't be read has no line, and the BOM says so
/// (#2550): nobody knows whether it is this design's.
#[test]
fn a_board_that_cant_be_read_is_a_problem_of_the_bom() {
    let dir = tempfile::tempdir().unwrap();
    let (p, run) = (dir.path().join("p"), dir.path().join("run"));
    std::fs::create_dir_all(p.join("boards/b1")).unwrap();
    ok(&p, &run, false, &["init"]);
    ok(
        &p,
        &run,
        false,
        &["block", "create", "Main", "--id", "main"],
    );
    ok(
        &p,
        &run,
        false,
        &["design", "create", "Main", "--root", "main", "--id", "main"],
    );
    std::fs::write(
        p.join("boards/b1/board.json"),
        r#"{"format": 999, "kind": "ryueda.board"}"#,
    )
    .unwrap();
    let v = ok(&p, &run, false, &["bom"]);
    assert_eq!(v["lines"], serde_json::json!([]));
    let said = v["problems"]
        .as_array()
        .unwrap_or_else(|| panic!("no problems: {v}"));
    assert_eq!(said.len(), 1, "{v}");
    assert_eq!(said[0]["code"], "format_too_new", "{v}");
    assert_eq!(said[0]["details"]["path"], "boards/b1/board.json", "{v}");
    assert_eq!(said[0]["details"]["format"], 999);
    assert!(said[0]["details"]["supported"].is_u64(), "{v}");
}

/// The BOM's last line is the bare board, with its number, counted by
/// the build (plan 14.D).
#[test]
fn the_boms_last_line_is_the_bare_board() {
    let dir = tempfile::tempdir().unwrap();
    let (top, board) = buck_board_project(dir.path());
    let run = dir.path().join("run");
    let b = buck_board::BOARD;
    ok(&board, &run, false, &["pdm", "init"]);
    ok(&board, &run, false, &["props", "set", b, "number=PCB-0001"]);
    let last = |args: &[&str]| -> (Value, Value) {
        let v = ok(&board, &run, false, args);
        (v["lines"].as_array().unwrap().last().unwrap().clone(), v)
    };
    let (l, v) = last(&["bom"]);
    assert_eq!(l["part"], format!("board/{b}"), "{l}");
    assert_eq!(v.get("problems"), None, "every board reads (#2550)");
    // ryuplm 10.A: a bare board's line says so, apart from any library
    // alias named `board`; the others say nothing.
    assert_eq!(l["kind"], "board", "{l}");
    let lines = v["lines"].as_array().unwrap();
    assert!(
        lines[..lines.len() - 1]
            .iter()
            .all(|x| x.get("kind").is_none()),
        "{v}"
    );
    assert!(
        v["findings"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["part"] != format!("board/{b}")),
        "a board has no maker part number: {v}"
    );
    assert_eq!(l["quantity"], 1);
    assert_eq!(l["revision"], "working");
    assert_eq!(l["properties"]["number"], "PCB-0001");
    assert_eq!(l["properties"]["name"], "buck");
    let (l, v) = last(&["bom", "--build"]);
    assert_eq!(l["quantity"], v["build_quantity"], "{v}");
    git(&top, &["add", "-A"]);
    git(&top, &["commit", "-q", "-m", "numbered"]);
    ok(&board, &run, false, &["release", "propose", b]);
    git(&top, &["add", "-A"]);
    git(&top, &["commit", "-q", "-m", "board A"]);
    let (l, _) = last(&["bom"]);
    assert_eq!(l["revision"], "A", "{l}");
}

/// The board and then its design released and official; a part moved on
/// the board then modifies both, and `release check --results` works
/// both releases' results out again as they were (plan 14.D).
#[test]
fn a_board_edit_revises_the_board_and_its_design() {
    let dir = tempfile::tempdir().unwrap();
    let (top, board) = buck_board_project(dir.path());
    let run = dir.path().join("run");
    let b = buck_board::BOARD;
    release_buck_board(&top, &board, &run);
    ok(
        &board,
        &run,
        false,
        &["props", "set", "supply", "number=PCBA-0001"],
    );
    let list = ok(&board, &run, false, &["libcomp", "list"]);
    for c in list["libcomps"].as_array().unwrap() {
        if c["mpn"].as_str().unwrap_or_default().is_empty() {
            let id = c["id"].as_str().unwrap();
            let mpn = format!("TEST-{id}");
            ok(
                &board,
                &run,
                false,
                &[
                    "libcomp",
                    "edit",
                    id,
                    "--manufacturer",
                    "Yageo",
                    "--mpn",
                    &mpn,
                ],
            );
        }
    }
    let dry = ok(
        &board,
        &run,
        false,
        &["release", "propose", "supply", "--dry-run"],
    );
    assert_eq!(dry["parts"][0]["ready"], true, "{dry}");
    ok(&board, &run, false, &["release", "propose", "supply"]);
    git(&top, &["add", "-A"]);
    git(&top, &["commit", "-q", "-m", "supply A"]);
    let rec: Value =
        serde_json::from_slice(&std::fs::read(board.join("releases/supply/A.json")).unwrap())
            .unwrap();
    assert!(rec["results"].get(format!("drc_{b}")).is_some(), "{rec}");
    let v = ok(&board, &run, false, &["release", "check", "--results"]);
    assert_eq!(v["passed"], true, "{v}");
    let used = ok(&board, &run, false, &["where-used", b]);
    assert_eq!(used["released"][0]["label"], "A", "{used}");
    // The commit guard refuses a commit that changes the board's official
    // record.
    let rec_path = board.join(format!("releases/{b}/A.json"));
    let official = std::fs::read(&rec_path).unwrap();
    let mut changed: Value = serde_json::from_slice(&official).unwrap();
    changed["note"] = json!("rewritten");
    std::fs::write(&rec_path, ryueda::canonical::to_string(&changed)).unwrap();
    git(&top, &["add", "-A"]);
    let (committed, said) = git_try(&top, &[], &["commit", "-q", "-m", "rewrite A"]);
    assert!(!committed, "the guard refuses it: {said}");
    std::fs::write(&rec_path, &official).unwrap();
    git(&top, &["add", "-A"]);
    // TP3 moved: the board and its design are both modified, by content.
    ok(
        &board,
        &run,
        false,
        // 15.A: via 2gpn6wvatz in TP3/1 (drc_via_in_pad); the revision is the point
        &[
            "board",
            "place",
            b,
            "TP3",
            "--at",
            "3.5,2.5",
            "--allow-errors",
        ],
    );
    for part in [b, "supply"] {
        let v = ok(&board, &run, false, &["release", "list", part]);
        assert_eq!(v["parts"][0]["state"], "modified", "{part}: {v}");
        assert_eq!(v["parts"][0]["changes"], json!(["content"]), "{part}: {v}");
    }
    // The official commits' results don't depend on the working board.
    let v = ok(&board, &run, false, &["release", "check", "--results"]);
    assert!(
        v["findings"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["code"] != "release_result_changed"),
        "{v}"
    );
}

/// The release a package is of (plan 14.E): the latest official one, or
/// the label asked; none for a part in work.
#[test]
fn a_package_is_of_an_official_release() {
    let dir = tempfile::tempdir().unwrap();
    let (top, board) = buck_board_project(dir.path());
    let run = dir.path().join("run");
    release_buck_board(&top, &board, &run);
    let mut s = ryueda::session::Session::open(&board).unwrap();
    let b = ryueda::id::Id::parse(buck_board::BOARD, "part").unwrap();
    let (label, commit, bytes) = ryueda::pdm::package::official(&mut s, &b, None).unwrap();
    assert_eq!(label, "A");
    assert_eq!(commit.len(), 40);
    assert!(!bytes.is_empty());
    let e = ryueda::pdm::package::official(&mut s, &b, Some("Z")).unwrap_err();
    assert_eq!(e.code, ryueda::error::Code::LabelNotFound);
    let d = ryueda::id::Id::parse("supply", "part").unwrap();
    let e = ryueda::pdm::package::official(&mut s, &d, None).unwrap_err();
    assert_eq!(e.code, ryueda::error::Code::LabelNotFound);
    assert_eq!(
        ryueda::pdm::package::formats(&ryueda::session::current(&board).unwrap()).unwrap(),
        ryueda::pdm::package::DEFAULT.to_vec()
    );
}

/// A board's package holds its fabrication files and its renders (plan
/// 14.E).
#[test]
fn a_boards_package_holds_its_fab_and_renders() {
    let dir = tempfile::tempdir().unwrap();
    let (top, board) = buck_board_project(dir.path());
    let run = dir.path().join("run");
    release_buck_board(&top, &board, &run);
    let mut s = ryueda::session::Session::open(&board).unwrap();
    let b = ryueda::id::Id::parse(buck_board::BOARD, "part").unwrap();
    let this = ryueda::pdm::package::this_build();
    let built = ryueda::pdm::package::build(&mut s, &b, None, None, &this, false).unwrap();
    let paths: Vec<&str> = built.files.iter().map(|(p, _)| p.as_str()).collect();
    assert!(paths.contains(&"record.json"));
    assert!(
        paths
            .iter()
            .any(|p| p.starts_with("fab/") && p.contains("-copper-top.")),
        "{paths:?}"
    );
    assert!(
        paths
            .iter()
            .any(|p| p.starts_with("fab/") && p.ends_with(".drl")),
        "{paths:?}"
    );
    assert!(paths.contains(&"fab/manifest.json"), "{paths:?}");
    assert!(paths.contains(&"render/top.png") && paths.contains(&"render/bottom.png"));
    assert!(
        !paths.iter().any(|p| p.starts_with("bom/")),
        "a board has no BOM"
    );
    assert_eq!(built.manifest.part, b);
    assert_eq!(built.manifest.label, "A");
    assert_eq!(built.manifest.number, "PCB-0001");
    assert_eq!(built.manifest.built_with.product, "ryueda");
    assert!(built.zip().is_ok());
}

/// The buck's design numbered, its parts given maker part numbers, and
/// released at A and committed (its board released first, plan 14.E).
fn release_buck_design(top: &Path, board: &Path, run: &Path) {
    ok(
        board,
        run,
        false,
        &["props", "set", "supply", "number=PCBA-0001"],
    );
    let list = ok(board, run, false, &["libcomp", "list"]);
    for c in list["libcomps"].as_array().unwrap() {
        if c["mpn"].as_str().unwrap_or_default().is_empty() {
            let id = c["id"].as_str().unwrap();
            let mpn = format!("TEST-{id}");
            ok(
                board,
                run,
                false,
                &[
                    "libcomp",
                    "edit",
                    id,
                    "--manufacturer",
                    "Yageo",
                    "--mpn",
                    &mpn,
                ],
            );
        }
    }
    ok(board, run, false, &["release", "propose", "supply"]);
    git(top, &["add", "-A"]);
    git(top, &["commit", "-q", "-m", "supply A"]);
}

/// A design's package holds its BOM, its boards' assembly files, its
/// schematic and its boards as children (plan 14.E).
#[test]
fn a_designs_package_holds_its_bom_assembly_schematic_and_board() {
    let dir = tempfile::tempdir().unwrap();
    let (top, board) = buck_board_project(dir.path());
    let run = dir.path().join("run");
    release_buck_board(&top, &board, &run);
    release_buck_design(&top, &board, &run);
    let mut s = ryueda::session::Session::open(&board).unwrap();
    let d = ryueda::id::Id::parse("supply", "part").unwrap();
    let this = ryueda::pdm::package::this_build();
    let built = ryueda::pdm::package::build(&mut s, &d, None, None, &this, false).unwrap();
    let paths: Vec<&str> = built.files.iter().map(|(p, _)| p.as_str()).collect();
    for want in ["bom/flat.csv", "bom/bom.json", "schematic/supply.pdf"] {
        assert!(paths.contains(&want), "{want}: {paths:?}");
    }
    let b = buck_board::BOARD;
    assert!(
        paths
            .iter()
            .any(|p| p.starts_with(&format!("assembly/{b}/")) && p.ends_with("-pos.csv")),
        "{paths:?}"
    );
    assert!(
        !paths
            .iter()
            .any(|p| p.starts_with("fab/") || p.contains(".gtl")),
        "the board's package holds its fab: {paths:?}"
    );
    let child = &built.manifest.children[0];
    assert_eq!(
        (
            child.part.as_str(),
            child.label.as_deref(),
            child.package.as_ref()
        ),
        (b, Some("A"), None)
    );
    let with = ryueda::pdm::package::build(&mut s, &d, None, None, &this, true).unwrap();
    let bid = ryueda::id::Id::parse(b, "part").unwrap();
    let board_pkg = ryueda::pdm::package::build(&mut s, &bid, None, None, &this, false).unwrap();
    assert_eq!(
        with.manifest.children[0].package.as_deref(),
        Some(board_pkg.manifest.hash().as_str())
    );
}

/// A rule its scope may not reach (#2214) is said by the board's package
/// and its design's, naming the board: their files may not follow it.
#[test]
fn packages_say_a_rule_their_files_may_not_follow() {
    let dir = tempfile::tempdir().unwrap();
    let (top, board) = buck_board_project(dir.path());
    let run = dir.path().join("run");
    let b = buck_board::BOARD;
    let room = ["board", "room", "add", b, "--id", "all"];
    let area = ["--rect", "-100,-100,200,200", "--parts"];
    let every = [r#"{"everything":true}"#];
    ok(&board, &run, false, &[&room[..], &area, &every].concat());
    let rule = ["board", "rules", "add", b, "masks", "--priority", "1"];
    let scope = ["--scope", r#"{"region":"all"}"#, "vias_max=99"];
    ok(&board, &run, false, &[&rule[..], &scope].concat());
    release_buck_board(&top, &board, &run);
    release_buck_design(&top, &board, &run);
    let mut s = ryueda::session::Session::open(&board).unwrap();
    let this = ryueda::pdm::package::this_build();
    for part in [b, "supply"] {
        let id = ryueda::id::Id::parse(part, "part").unwrap();
        let built = ryueda::pdm::package::build(&mut s, &id, None, None, &this, false).unwrap();
        let said: Vec<_> = built
            .manifest
            .warnings
            .iter()
            .filter(|w| w["code"] == "rule_scope_unreliable")
            .collect();
        assert_eq!(said.len(), 1, "{part}: {:?}", built.manifest.warnings);
        assert_eq!(said[0]["board"], b);
        assert_eq!(said[0]["rule"], "masks");
    }
}

/// A board's documents go into release packages by type (ryueda 20.E):
/// fabrication drawings into the board's `fab/`, assembly drawings into
/// its design's `assembly/<board>/`, custom ones into neither.
#[test]
fn a_boards_documents_go_into_its_fab_and_its_designs_assembly() {
    let dir = tempfile::tempdir().unwrap();
    let (top, board) = buck_board_project(dir.path());
    let run = dir.path().join("run");
    let b = buck_board::BOARD;
    for kind in ["fabrication", "assembly", "custom"] {
        ok(
            &board,
            &run,
            false,
            &["board", "document", "create", b, "--type", kind],
        );
    }
    release_buck_board(&top, &board, &run);
    release_buck_design(&top, &board, &run);
    let mut s = ryueda::session::Session::open(&board).unwrap();
    let this = ryueda::pdm::package::this_build();
    let paths = |s: &mut ryueda::session::Session, part: &str| -> Vec<(String, Vec<u8>)> {
        let id = ryueda::id::Id::parse(part, "part").unwrap();
        ryueda::pdm::package::build(s, &id, None, None, &this, false)
            .unwrap()
            .files
    };
    let board_files = paths(&mut s, b);
    let names: Vec<&str> = board_files.iter().map(|(p, _)| p.as_str()).collect();
    let fab = board_files
        .iter()
        .find(|(p, _)| p.starts_with("fab/") && p.ends_with("-fab.pdf"))
        .unwrap_or_else(|| panic!("{names:?}"));
    assert!(fab.1.starts_with(b"%PDF"), "{}", fab.0);
    assert!(
        !names
            .iter()
            .any(|n| n.ends_with("-asm.pdf") || n.ends_with("-doc.pdf")),
        "{names:?}"
    );
    let design_files = paths(&mut s, "supply");
    let names: Vec<&str> = design_files.iter().map(|(p, _)| p.as_str()).collect();
    let asm = design_files
        .iter()
        .find(|(p, _)| p.starts_with(&format!("assembly/{b}/")) && p.ends_with("-asm.pdf"))
        .unwrap_or_else(|| panic!("{names:?}"));
    assert!(asm.1.starts_with(b"%PDF"), "{}", asm.0);
    assert!(
        !names
            .iter()
            .any(|n| n.ends_with("-fab.pdf") || n.ends_with("-doc.pdf")),
        "{names:?}"
    );
}

/// `release package` writes a zip, or unpacks one into a folder, in
/// process and through the daemon (plan 14.E).
#[test]
fn release_package_writes_a_zip_and_a_folder() {
    for daemon in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let (top, board) = buck_board_project(dir.path());
        let run = dir.path().join("run");
        release_buck_board(&top, &board, &run);
        let b = buck_board::BOARD;
        let out = dir.path().join("pcb.zip");
        let v = ok(
            &board,
            &run,
            daemon,
            &["release", "package", b, "--out", out.to_str().unwrap()],
        );
        assert_eq!(v["label"], "A", "{v}");
        assert_eq!(v["built_with"]["ryueda"], env!("CARGO_PKG_VERSION"), "{v}");
        assert!(out.exists());
        let folder = dir.path().join("pcb");
        ok(
            &board,
            &run,
            daemon,
            &[
                "release",
                "package",
                b,
                "--out",
                &format!("{}/", folder.display()),
            ],
        );
        assert!(folder.join("fab/manifest.json").exists());
        assert!(folder.join("package.json").exists());
        // A folder inside the project is refused.
        let inside = board.join("pkg/");
        let out = format!("{}/", inside.display());
        let (code, e) = ryueda(
            &board,
            &run,
            daemon,
            &["release", "package", b, "--out", &out],
        );
        assert_ne!(code, 0, "{e}");
        assert_eq!(e["error"]["code"], "invalid_param", "{e}");
        assert!(!inside.exists());
        if daemon {
            ok(&board, &run, true, &["daemon", "stop"]);
        }
    }
}

/// `release package verify` judges a package offline: unattested until
/// the service signs it, rebuilt byte for byte with `--rebuild`, a
/// changed file refused, and another build's package not rebuilt here
/// (plan 14.E).
#[test]
fn release_package_verify_judges_a_package() {
    let dir = tempfile::tempdir().unwrap();
    let (top, board) = buck_board_project(dir.path());
    let run = dir.path().join("run");
    release_buck_board(&top, &board, &run);
    let b = buck_board::BOARD;
    let zip = dir.path().join("pcb.zip");
    let z = zip.to_str().unwrap();
    ok(&board, &run, false, &["release", "package", b, "--out", z]);
    let v = ok(&board, &run, false, &["release", "package", "verify", z]);
    assert_eq!(v["tag"]["status"], "missing", "{v}");
    assert_eq!(v["verdict"], "unattested", "{v}");
    assert_eq!(v["warnings"][0]["code"], "package_unattested", "{v}");
    assert!(v.get("rebuilt").is_none(), "{v}");
    let v = ok(
        &board,
        &run,
        false,
        &["release", "package", "verify", z, "--rebuild"],
    );
    assert_eq!(v["rebuilt"], true, "{v}");

    // One byte of fab/manifest.json changed: refused, naming the file.
    let bytes = std::fs::read(&zip).unwrap();
    let mut entries = ryupdm::package::zip::read(&bytes, u64::MAX, &[]).unwrap();
    let fab = entries
        .iter_mut()
        .find(|(p, _)| p == "fab/manifest.json")
        .expect("fab/manifest.json");
    fab.1[0] ^= 1;
    let refs: Vec<(&str, &[u8])> = entries
        .iter()
        .map(|(p, d)| (p.as_str(), d.as_slice()))
        .collect();
    let changed = dir.path().join("changed.zip");
    std::fs::write(&changed, ryupdm::package::zip::write(&refs).unwrap()).unwrap();
    let (code, e) = ryueda(
        &board,
        &run,
        false,
        &["release", "package", "verify", changed.to_str().unwrap()],
    );
    assert_ne!(code, 0, "{e}");
    assert_eq!(e["error"]["code"], "package_invalid", "{e}");
    assert_eq!(e["error"]["details"]["clause"], "file_changed", "{e}");
    assert!(
        e["error"]["message"]
            .as_str()
            .unwrap()
            .contains("fab/manifest.json"),
        "{e}"
    );

    // Built by another ryueda: verified, but not rebuilt here.
    let mut s = ryueda::session::Session::open(&board).unwrap();
    let id = ryueda::id::Id::parse(b, "part").unwrap();
    let other = ryupdm::package::BuiltWith {
        version: "0.0.1".into(),
        ..ryueda::pdm::package::this_build()
    };
    let built = ryueda::pdm::package::build(&mut s, &id, None, None, &other, false).unwrap();
    let older = dir.path().join("older.zip");
    std::fs::write(&older, built.zip().unwrap()).unwrap();
    let v = ok(
        &board,
        &run,
        false,
        &[
            "release",
            "package",
            "verify",
            older.to_str().unwrap(),
            "--rebuild",
        ],
    );
    assert_eq!(v["rebuilt"], false, "{v}");
    assert_eq!(v["built_with"]["ryueda"], "0.0.1", "{v}");
    let codes: Vec<&str> = v["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|w| w["code"].as_str())
        .collect();
    assert!(codes.contains(&"package_built_with_other"), "{v}");
}

/// `release list` says an official board release's package tag:
/// `missing` until the service signs one (plan 14.E).
#[test]
fn release_list_says_each_official_packages_tag() {
    let dir = tempfile::tempdir().unwrap();
    let (top, board) = buck_board_project(dir.path());
    let run = dir.path().join("run");
    release_buck_board(&top, &board, &run);
    let v = ok(&board, &run, false, &["release", "list", buck_board::BOARD]);
    let records = v["records"].as_array().unwrap();
    let official = records
        .iter()
        .find(|r| r["label"] == "A")
        .unwrap_or_else(|| panic!("{v}"));
    assert_eq!(official["package"]["tag"], "missing", "{v}");
}

/// The board's and the design's packages, each built twice in process
/// and twice through the daemon, are the same bytes; a working edit
/// after the release leaves them as they were, since they are built from
/// the official commit; and each rebuilds (plan 14.E).
#[test]
fn packages_built_twice_alike_from_the_official_commit() {
    let dir = tempfile::tempdir().unwrap();
    let (top, board) = buck_board_project(dir.path());
    let run = dir.path().join("run");
    release_buck_board(&top, &board, &run);
    release_buck_design(&top, &board, &run);
    let b = buck_board::BOARD;
    let mut n = 0;
    let mut build = |part: &str, daemon: bool| -> (PathBuf, Vec<u8>) {
        n += 1;
        let out = dir.path().join(format!("p{n}.zip"));
        ok(
            &board,
            &run,
            daemon,
            &["release", "package", part, "--out", out.to_str().unwrap()],
        );
        let bytes = std::fs::read(&out).unwrap();
        (out, bytes)
    };
    let mut zips = Vec::new();
    for part in [b, "supply"] {
        let all: Vec<(PathBuf, Vec<u8>)> = [false, false, true, true]
            .into_iter()
            .map(|daemon| build(part, daemon))
            .collect();
        for (_, z) in &all[1..] {
            assert!(*z == all[0].1, "{part}'s packages differ");
        }
        zips.push((part, all[0].clone()));
    }
    // TP3 moved in the working board: the packages don't move.
    ok(
        &board,
        &run,
        false,
        // 15.A: via 2gpn6wvatz in TP3/1 (drc_via_in_pad); the revision is the point
        &[
            "board",
            "place",
            b,
            "TP3",
            "--at",
            "3.5,2.5",
            "--allow-errors",
        ],
    );
    for (part, (_, z)) in &zips {
        for daemon in [false, true] {
            let (_, again) = build(part, daemon);
            assert!(again == *z, "{part}'s package followed the working files");
        }
    }
    for (part, (out, _)) in &zips {
        let v = ok(
            &board,
            &run,
            false,
            &[
                "release",
                "package",
                "verify",
                out.to_str().unwrap(),
                "--rebuild",
            ],
        );
        assert_eq!(v["rebuilt"], true, "{part}: {v}");
    }
    ok(&board, &run, true, &["daemon", "stop"]);
    let _ = top;
}
