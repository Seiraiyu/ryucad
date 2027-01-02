//! The CLI as an agent sees it: run the binary, parse stdout as JSON.
//!
//! Every scenario runs twice, in two identical projects: once in process
//! (`RYUPLM_NO_DAEMON=1`) and once through the project's daemon. Both must
//! give the same JSON and the same exit code.

use assert_cmd::Command;
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};

/// Replaces the project root with `<root>` in every string of `v`.
fn replace_root(v: &mut Value, forms: &[&str]) {
    match v {
        Value::String(s) => {
            for f in forms {
                *s = s.replace(f, "<root>");
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|x| replace_root(x, forms)),
        Value::Object(o) => o.values_mut().for_each(|x| replace_root(x, forms)),
        _ => {}
    }
}

/// `ryuplm` with the variables that keep a test's daemons and settings
/// its own.
fn ryuplm(run: &Path) -> Command {
    let mut cmd = Command::cargo_bin("ryuplm").unwrap();
    cmd.env("RYUPLM_RUNTIME_DIR", run)
        .env("RYUPLM_IDLE_TIMEOUT", "60")
        .env("RYUPLM_CONFIG_DIR", run.with_file_name("config"))
        .env("RYUPLM_ID_SEED", "cli")
        .env_remove("RYUPLM_NO_DAEMON")
        .env_remove("RYUPLM_PARTICIPANT");
    cmd
}

fn parse(out: std::process::Output, root: &Path) -> (i32, Value) {
    let text = String::from_utf8(out.stdout).unwrap();
    let mut json =
        serde_json::from_str(&text).unwrap_or_else(|e| panic!("stdout is not JSON ({e}): {text}"));
    let root = root.to_str().unwrap();
    let plain = root.strip_prefix(r"\\?\").unwrap_or(root);
    replace_root(&mut json, &[root, plain]);
    (out.status.code().unwrap(), json)
}

/// Two identical catalogue folders `p`: one served in process, one by a
/// daemon.
struct Pair {
    _dir: tempfile::TempDir,
    direct: PathBuf,
    daemon: PathBuf,
    run: PathBuf,
}

impl Pair {
    fn new() -> Pair {
        let dir = tempfile::tempdir().unwrap();
        let (direct, daemon) = (dir.path().join("direct"), dir.path().join("daemon"));
        for d in [&direct, &daemon] {
            fs::create_dir_all(d.join("p")).unwrap();
        }
        Pair {
            direct: direct.canonicalize().unwrap(),
            daemon: daemon.canonicalize().unwrap(),
            run: dir.path().join("run"),
            _dir: dir,
        }
    }

    /// A pair of catalogues: one made in process, its manifest (with its
    /// random project ID) copied to the other.
    fn project() -> Pair {
        let p = Pair::new();
        let (code, v) = p.run_in(&p.direct, &["init"]);
        assert_eq!(code, 0, "{v}");
        for f in ["ryuplm.json", ".gitattributes"] {
            fs::copy(p.direct.join("p").join(f), p.daemon.join("p").join(f)).unwrap();
        }
        p
    }

    fn run_in(&self, top: &Path, args: &[&str]) -> (i32, Value) {
        let mut cmd = ryuplm(&self.run);
        cmd.current_dir(top.join("p")).args(args);
        if top == self.direct {
            cmd.env("RYUPLM_NO_DAEMON", "1");
        }
        parse(cmd.output().unwrap(), top)
    }

    /// Runs `args` both ways and returns the common answer.
    fn both(&self, args: &[&str]) -> (i32, Value) {
        let a = self.run_in(&self.direct, args);
        let b = self.run_in(&self.daemon, args);
        assert_eq!(a, b, "{args:?}: in process vs daemon");
        a
    }

    fn ok(&self, args: &[&str]) -> Value {
        let (code, v) = self.both(args);
        assert_eq!((code, &v["ok"]), (0, &json!(true)), "{args:?}: {v}");
        assert_eq!(v["warnings"], json!([]), "{args:?}");
        v["result"].clone()
    }

    fn fails(&self, args: &[&str], code: &str, exit: i32) -> Value {
        let (c, v) = self.both(args);
        assert_eq!(
            (c, v["error"]["code"].as_str().unwrap()),
            (exit, code),
            "{args:?}: {v}"
        );
        v["error"].clone()
    }

    fn files(&self, top: &Path) -> Vec<String> {
        fn walk(dir: &Path, root: &Path, out: &mut Vec<String>) {
            for e in fs::read_dir(dir).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, root, out);
                } else {
                    let rel = p.strip_prefix(root).unwrap().to_string_lossy();
                    out.push(rel.replace('\\', "/"));
                }
            }
        }
        let mut out = Vec::new();
        walk(&top.join("p"), &top.join("p"), &mut out);
        out.sort();
        out
    }
}

impl Drop for Pair {
    fn drop(&mut self) {
        let _ = ryuplm(&self.run)
            .current_dir(self.daemon.join("p"))
            .args(["daemon", "stop"])
            .output();
    }
}

#[test]
fn version_names_ryuplm() {
    let out = Command::cargo_bin("ryuplm")
        .unwrap()
        .arg("version")
        .output()
        .unwrap();
    let (code, v) = parse(out, Path::new("/nowhere"));
    assert_eq!((code, &v["ok"]), (0, &json!(true)));
    for k in ["ryuplm", "commit", "target", "protocol"] {
        assert!(v["result"].get(k).is_some(), "{k}");
    }
    // The shape of the answers other tools read (design 938): asked once.
    assert_eq!(v["result"]["schema_outputs"], 1, "{v}");
    let bad = Command::cargo_bin("ryuplm")
        .unwrap()
        .arg("no-such-command")
        .output()
        .unwrap();
    let (code, v) = parse(bad, Path::new("/nowhere"));
    assert_eq!((code, &v["error"]["code"]), (2, &json!("usage")));
}

#[test]
fn items_from_the_cli() {
    let p = Pair::project();
    p.ok(&[
        "settings",
        "edit",
        "--scheme",
        "mech",
        "--pattern",
        "MECH-\\d{5}",
        "--next-template",
        "MECH-{seq:5}",
    ]);
    p.ok(&["settings", "edit", "--class", "machined"]);
    let a = p.ok(&[
        "item", "create", "--next", "--class", "machined", "--name", "Bracket",
    ]);
    assert_eq!(a["item"]["number"], "MECH-00001");
    let id = a["item"]["id"].as_str().unwrap().to_owned();
    let b = p.ok(&[
        "item",
        "create",
        "100-0042",
        "--name",
        "Legacy",
        "--aml",
        r#"[{"manufacturer":"Acme","mpn":"X","status":"nrnd"}]"#,
    ]);
    assert_eq!(b["item"]["aml"][0]["status"], "nrnd");
    p.ok(&[
        "settings",
        "edit",
        "--property",
        "finish",
        "--declaration",
        r#"{"type":"string"}"#,
    ]);
    p.ok(&[
        "item",
        "edit",
        &id,
        "--description",
        "6061",
        "--property",
        "finish=\"anodized\"",
    ]);
    let shown = p.ok(&["item", "show", "MECH-00001"]);
    assert_eq!(shown["item"]["description"], "6061");
    p.ok(&["item", "renumber", &id, "MECH-00100"]);
    let listed = p.ok(&["item", "list", "--number", "MECH-00001"]);
    assert_eq!(listed["items"][0]["id"], id);
    // The legacy number warns; check passes with the warning listed.
    let (code, v) = p.both(&["check"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["result"]["warnings"], 1);
    assert_eq!(v["result"]["faults"][0]["code"], "part_number_unschemed");
    p.fails(&["item", "create", "100-0042"], "part_number_duplicate", 1);
    p.fails(&["item", "show", "NOPE"], "item_not_found", 1);
    p.ok(&["item", "delete", "100-0042"]);
    // Both ways wrote the same files.
    assert_eq!(p.files(&p.direct), p.files(&p.daemon));
}

/// #2572: two items at one number (what #2553 left behind): every command given
/// the number refuses with both IDs and writes nothing, and an ID mends it.
#[test]
fn a_shared_number_is_refused_and_mended_by_id() {
    let p = numbered();
    p.ok(&["item", "create", "MECH-00001"]);
    let b = p.ok(&["item", "create", "MECH-00002"]);
    let (id, path) = (&b["item"]["id"], b["path"].as_str().unwrap());
    let id = id.as_str().unwrap();
    for top in [&p.direct, &p.daemon] {
        let f = top.join("p").join(path);
        let text = fs::read_to_string(&f).unwrap();
        fs::write(&f, text.replace("MECH-00002", "MECH-00001")).unwrap();
    }
    p.fails(&["check"], "check_failed", 1);
    let n = "MECH-00001";
    for args in [
        &["item", "show", n][..],
        &["item", "renumber", n, "--next"],
        &["item", "edit", n, "--name", "x"],
        &["item", "delete", n],
        &["bom", "show", n],
    ] {
        let e = p.fails(args, "ambiguous_ref", 1);
        let ids = e["details"]["candidates"].as_array().unwrap();
        assert_eq!(ids.len(), 2, "{e}");
        assert!(ids.contains(&json!(id)), "{e}");
    }
    p.fails(&["check"], "check_failed", 1);
    let mended = p.ok(&["item", "renumber", id, "--next"]);
    assert_eq!(mended["item"]["number"], "MECH-00002");
    assert_ne!(p.ok(&["item", "show", n])["item"]["id"], id);
    p.ok(&["check"]);
}

#[test]
fn ecos_from_the_cli() {
    let p = Pair::project();
    p.ok(&["item", "create", "A-1"]);
    p.ok(&["item", "create", "A-2"]);
    let e = p.ok(&[
        "eco",
        "create",
        "--title",
        "Thicker bracket",
        "--priority",
        "high",
        "--next",
    ]);
    assert_eq!(e["eco"]["number"], "ECO-00001");
    let id = e["eco"]["id"].as_str().unwrap().to_owned();
    p.fails(
        &["eco", "affect", "ECO-00001", "A-1"],
        "eco_disposition_missing",
        1,
    );
    p.ok(&[
        "eco",
        "affect",
        "ECO-00001",
        "A-1",
        "A-2",
        "--stock",
        "use_as_is",
        "--wip",
        "rework",
        "--field",
        "use_as_is",
        "--effectivity",
        "date:2026-12-01",
    ]);
    p.ok(&["eco", "closes", "ECO-00001", "#12"]);
    let s = p.ok(&["eco", "show", &id]);
    assert_eq!(s["affected"][0]["number"], "A-1");
    assert_eq!(s["eco"]["closes"], json!(["#12"]));
    assert_eq!(p.ok(&["eco", "list", "--item", "A-2"])["count"], 1);
    assert_eq!(p.ok(&["item", "show", "A-1"])["ecos"], json!([id]));
    let c = p.ok(&["eco", "check"]);
    assert_eq!(c["why"], "not in a Git repository");
    let (code, v) = p.both(&["check"]);
    assert_eq!(
        (code, &v["result"]["eco"]["why"]),
        (0, &json!("not in a Git repository"))
    );
    p.fails(&["eco", "show", "ECO-9"], "eco_not_found", 1);
    p.ok(&[
        "eco",
        "resolve",
        "ECO-00001",
        "--cancelled",
        "--text",
        "Superseded",
    ]);
    assert_eq!(p.ok(&["eco", "list", "--state", "cancelled"])["count"], 1);
    // Undone through the daemon; in process, where there is no log, the
    // resolution cleared by hand.
    let (code, _) = p.run_in(&p.daemon, &["undo"]);
    assert_eq!(code, 0);
    let (code, v) = p.run_in(&p.direct, &["eco", "resolve", "ECO-00001", "--clear"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(p.ok(&["eco", "list", "--state", "open"])["count"], 1);
    p.ok(&["eco", "remove", "ECO-00001"]);
    assert_eq!(p.files(&p.direct), p.files(&p.daemon));
}

#[test]
fn writes_are_logged_and_undone_through_the_daemon() {
    let p = Pair::project();
    let a = p.run_in(&p.daemon, &["item", "create", "A-1"]);
    assert_eq!(a.0, 0, "{}", a.1);
    let (_, h) = p.run_in(&p.daemon, &["history"]);
    assert_eq!(h["result"]["entries"][0]["method"], "item.create");
    let (code, _) = p.run_in(&p.daemon, &["undo"]);
    assert_eq!(code, 0);
    assert!(!p.daemon.join("p/items").exists());
    let (code, v) = p.run_in(&p.direct, &["undo"]);
    assert_eq!((code, &v["error"]["code"]), (1, &json!("no_live_session")));
}

/// Every protocol method, as `proto.rs` names them.
fn protocol_methods() -> Vec<String> {
    let src = include_str!("../src/proto.rs");
    let start = src.find("pub enum Request {").unwrap();
    let end = start + src[start..].find("\n}\n").unwrap();
    src[start..end]
        .lines()
        .filter_map(|l| l.strip_prefix("    #[serde(rename = \""))
        .map(|s| s[..s.find('"').unwrap()].to_owned())
        .collect()
}

#[test]
fn every_protocol_method_has_a_command() {
    let commands: &[(&str, &[&str])] = &[
        ("project.info", &["info"]),
        ("item.create", &["item", "create"]),
        (
            "document.add",
            &[
                "document", "add", "../x.pdf", "--number", "D-1", "--title", "X",
            ],
        ),
        ("document.show", &["document", "show", "D-1"]),
        ("document.list", &["document", "list"]),
        (
            "document.edit",
            &["document", "edit", "D-1", "--title", "Y"],
        ),
        ("document.renumber", &["document", "renumber", "D-1", "D-2"]),
        (
            "document.replace",
            &["document", "replace", "D-1", "../x.pdf"],
        ),
        ("document.remove", &["document", "remove", "D-1"]),
        (
            "document.get",
            &["document", "get", "D-1", "--out", "../y.pdf"],
        ),
        ("document.attach", &["document", "attach", "D-1", "A-1"]),
        ("document.detach", &["document", "detach", "D-1", "A-1"]),
        ("document.where_used", &["document", "where-used", "D-1"]),
        ("item.show", &["item", "show"]),
        ("item.list", &["item", "list"]),
        ("item.edit", &["item", "edit"]),
        ("item.renumber", &["item", "renumber"]),
        ("item.delete", &["item", "delete"]),
        ("item.link", &["item", "link"]),
        ("item.unlink", &["item", "unlink"]),
        ("bom.add", &["bom", "add"]),
        ("bom.edit", &["bom", "edit"]),
        ("bom.remove", &["bom", "remove"]),
        ("bom.get", &["bom", "show"]),
        ("bom.diff", &["bom", "diff"]),
        ("bom.where_used", &["where-used"]),
        ("reps.list", &["reps"]),
        ("index", &["index"]),
        ("import.guess", &["import", "guess"]),
        ("import.check", &["import", "check"]),
        ("import.run", &["import", "run"]),
        ("import.list", &["import", "list"]),
        // Read by the CLI before it asks the ledger (ryuplm 2.B).
        ("number.local", &["number", "next"]),
        // Sent by the commands that fetch or upload bytes (ryuplm 3.B).
        ("document.locate", &["document", "upload"]),
        ("document.move", &["document", "move"]),
        ("document.sync", &["document", "sync"]),
        ("settings.show", &["settings", "show"]),
        ("settings.edit", &["settings", "edit"]),
        ("compliance.declare", &["compliance", "declare"]),
        ("compliance.clear", &["compliance", "clear"]),
        ("cost.set", &["cost", "set"]),
        ("cost.clear", &["cost", "clear"]),
        ("compliance.show", &["compliance", "show"]),
        ("compliance.list", &["compliance", "list"]),
        ("compliance.diff", &["compliance", "diff"]),
        ("check", &["check"]),
        ("release.propose", &["release", "propose"]),
        ("release.obsolete", &["release", "obsolete"]),
        ("release.list", &["release", "list"]),
        ("release.check", &["release", "check"]),
        ("release.sync", &["release", "sync"]),
        ("diff", &["diff"]),
        ("resolve", &["resolve"]),
        ("activity.log", &["history"]),
        ("undo", &["undo"]),
        ("redo", &["redo"]),
        ("selection.get", &["selection"]),
        ("selection.set", &["select"]),
        ("highlight.set", &["highlight"]),
        ("highlight.clear", &["highlight"]),
        ("activity.set", &["status"]),
        ("view.get", &["view"]),
        ("view.set", &["view", "set"]),
        ("view.show", &["show"]),
        ("request.cancel", &["cancel"]),
        ("session.hello", &["participants"]),
        ("participant.list", &["participants"]),
        ("subscribe", &["watch"]),
        ("daemon.status", &["daemon", "status"]),
        ("daemon.shutdown", &["daemon", "stop"]),
        ("eco.create", &["eco", "create", "--title", "T", "--next"]),
        ("eco.edit", &["eco", "edit", "ECO-00001", "--title", "U"]),
        (
            "eco.affect",
            &[
                "eco",
                "affect",
                "ECO-00001",
                "A-1",
                "--stock",
                "scrap",
                "--wip",
                "scrap",
                "--field",
                "scrap",
                "--effectivity",
                "immediate",
            ],
        ),
        (
            "eco.row",
            &[
                "eco",
                "row",
                "ECO-00001",
                "A-1",
                "own:x",
                "--stock",
                "scrap",
                "--wip",
                "scrap",
                "--field",
                "scrap",
            ],
        ),
        ("eco.unaffect", &["eco", "unaffect", "ECO-00001", "A-1"]),
        ("eco.documents", &["eco", "attach", "ECO-00001", "D-1"]),
        ("eco.closes", &["eco", "closes", "ECO-00001", "#1"]),
        (
            "eco.resolve",
            &["eco", "resolve", "ECO-00001", "--cancelled", "--text", "x"],
        ),
        ("eco.remove", &["eco", "remove", "ECO-00001"]),
        ("eco.list", &["eco", "list"]),
        ("eco.show", &["eco", "show", "ECO-00001"]),
        ("eco.check", &["eco", "check"]),
        ("eco.impact", &["eco", "impact", "ECO-00001"]),
        ("item.history", &["item", "history", "A-1"]),
        (
            "change_request.read",
            &["request", "read", "ryuplm.json", "--body"],
        ),
        (
            "change_request.write",
            &["request", "write", "--item", "A-1"],
        ),
    ];
    let methods = protocol_methods();
    assert_eq!(methods.len(), commands.len(), "{methods:?}");
    for m in methods {
        let (_, args) = commands
            .iter()
            .find(|(n, _)| *n == m)
            .unwrap_or_else(|| panic!("{m} has no command"));
        let out = Command::cargo_bin("ryuplm")
            .unwrap()
            .args(*args)
            .arg("--help")
            .output()
            .unwrap();
        assert!(out.status.success(), "ryuplm {args:?} --help");
    }
}

#[test]
fn git_install_registers_the_driver_locally() {
    let p = Pair::project();
    let root = p.direct.join("p");
    std::process::Command::new("git")
        .current_dir(&root)
        .args(["init", "-q"])
        .status()
        .unwrap();
    let (code, v) = p.run_in(&p.direct, &["git", "install"]);
    assert_eq!(code, 0, "{v}");
    let cfg = &v["result"]["config"];
    assert!(
        cfg["merge.ryuplm.driver"]
            .as_str()
            .unwrap()
            .ends_with("git merge-driver %O %A %B %P"),
        "{cfg}"
    );
    assert!(
        cfg["diff.ryuplm.textconv"]
            .as_str()
            .unwrap()
            .ends_with("git textconv"),
        "{cfg}"
    );
}

/// #1447: `git install` from a linked worktree with a relative `-C`
/// (`-C plm`, as BitCrucible's agents run it) registers the drivers, for
/// the binary is in no checkout of that clone. gix found the worktree from
/// the relative folder with the work tree `""`, which every path starts
/// with, so the #920 guard skipped (ryu-git's `drivers::holding`).
#[test]
fn git_install_from_a_linked_worktree_with_a_relative_folder() {
    let d = tempfile::tempdir().unwrap();
    let top = d.path();
    let (main, wt) = (top.join("repos/acme/w"), top.join("worktrees/w1"));
    fs::create_dir_all(&main).unwrap();
    let git = |dir: &Path, args: &[&str]| {
        let out = std::process::Command::new("git")
            .args(["-c", "user.name=T", "-c", "user.email=t@example.com"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(dir)
            .env("HOME", top)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env_remove("GIT_CONFIG_GLOBAL")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    git(&main, &["init", "-q", "-b", "main"]);
    git(&main, &["commit", "-q", "--allow-empty", "-m", "x"]);
    git(&main, &["worktree", "add", "-q", wt.to_str().unwrap()]);
    fs::create_dir(wt.join("plm")).unwrap();
    let out = Command::cargo_bin("ryuplm")
        .unwrap()
        .args(["-C", "plm", "git", "install"])
        .current_dir(&wt)
        .env("HOME", top)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env_remove("GIT_CONFIG_GLOBAL")
        .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
        .env("RYUPLM_NO_DAEMON", "1")
        .env("RYUPLM_RUNTIME_DIR", top.join("run"))
        .env("RYUPLM_CONFIG_DIR", top.join("config"))
        .output()
        .unwrap();
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["result"]["skipped"], Value::Null, "{v}");
    assert!(
        v["result"]["config"]["merge.ryuplm.driver"].is_string(),
        "{v}"
    );
    let config = fs::read_to_string(main.join(".git/config")).unwrap();
    assert!(config.contains("[merge \"ryuplm\"]"), "{config}");
}

/// `errors` lists every code with its exit code, title and declared keys,
/// from the build itself: no catalogue, the same both ways (design 698).
#[test]
fn errors_lists_every_code_and_its_keys() {
    let dir = tempfile::tempdir().unwrap();
    let run = |no_daemon: bool, args: &[&str]| {
        let mut cmd = ryuplm(&dir.path().join("run"));
        cmd.current_dir(dir.path()).args(args);
        if no_daemon {
            cmd.env("RYUPLM_NO_DAEMON", "1");
        }
        parse(cmd.output().unwrap(), dir.path())
    };
    let (code, v) = run(false, &["errors"]);
    assert_eq!(run(true, &["errors"]), (code, v.clone()));
    assert_eq!(code, 0, "{v}");
    let codes = v["result"]["codes"].as_array().unwrap();
    let item = codes
        .iter()
        .find(|c| c["code"] == "item_not_found")
        .unwrap();
    assert_eq!(
        (&item["declared"], &item["keys"][0]["name"]),
        (&json!(true), &json!("item"))
    );
    let (code, bad) = run(false, &["errors", "nope"]);
    assert_eq!((code, &bad["error"]["code"]), (1, &json!("invalid_param")));
}

/// A ryucad project at `p/mech` in both catalogues of the pair: an
/// assembly `box` placing four `screw`s. Its project ID.
fn mech(p: &Pair) -> &'static str {
    const PID: &str = "33333333333333333333333333333333";
    for top in [&p.direct, &p.daemon] {
        let dir = top.join("p/mech");
        let put = |rel: &str, v: Value| {
            let f = dir.join(rel);
            fs::create_dir_all(f.parent().unwrap()).unwrap();
            fs::write(f, ryuplm::canonical::to_string(&v)).unwrap();
        };
        put(
            "ryucad.json",
            json!({"default_unit": "mm", "format": 2, "kind": "ryucad.project", "project": PID}),
        );
        put(
            "parts/screw/part.json",
            json!({"features": ["b"], "format": 1, "kind": "ryucad.part"}),
        );
        put(
            "parts/screw/features/b.json",
            json!({"format": 1, "kind": "ryucad.feature", "type": "box", "x": "1", "y": "1", "z": "1"}),
        );
        let ids: Vec<String> = (0..4).map(|k| format!("s{k}")).collect();
        put(
            "parts/box/part.json",
            json!({"features": ids, "format": 2, "kind": "ryucad.part", "part_kind": "assembly"}),
        );
        for id in &ids {
            put(
                &format!("parts/box/features/{id}.json"),
                json!({"format": 4, "kind": "ryucad.feature", "type": "instance", "part": "screw",
                       "rev": "working", "pose": {"origin_m": [0, 0, 0], "z": [0, 0, 1], "x": [1, 0, 0]}}),
            );
        }
    }
    PID
}

#[test]
#[cfg_attr(
    not(feature = "cad"),
    ignore = "needs ryucad's lines: the `cad` feature"
)]
fn links_boms_and_where_used_from_the_cli() {
    let p = Pair::project();
    let pid = mech(&p);
    for n in ["BOX-1", "SCREW-1", "GLUE-1"] {
        p.ok(&["item", "create", n]);
    }
    // By the project's folder, then by ID.
    let linked = p.ok(&["item", "link", "BOX-1", "ryucad", "mech", "box"]);
    assert_eq!(linked["item"]["links"][0]["project"], pid);
    p.ok(&["item", "link", "SCREW-1", "ryucad", pid, "screw"]);
    p.ok(&["bom", "add", "BOX-1", "GLUE-1", "0.5", "--unit", "kg"]);
    let twice = p.ok(&["bom", "add", "BOX-1", "SCREW-1", "4", "--find", "10"]);
    let line = twice["line"].as_str().unwrap().to_owned();
    let bom = p.ok(&["bom", "show", "BOX-1"]);
    let from: Vec<&str> = bom["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["from"].as_str().unwrap())
        .collect();
    assert_eq!(from, ["own", "own", "ryucad"], "{bom}");
    assert_eq!(bom["lines"][2]["number"], "SCREW-1");
    assert_eq!(bom["lines"][2]["quantity"], "4");
    assert_eq!(bom["findings"][0]["code"], "bom_line_twice");
    let check = p.ok(&["check"]);
    assert!(
        check["faults"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["code"] == "bom_line_twice"),
        "{check}"
    );
    // A loop, and a delete that would leave a line naming nothing, are refused.
    p.fails(&["bom", "add", "SCREW-1", "BOX-1", "1"], "bom_cycle", 1);
    p.fails(&["item", "delete", "GLUE-1"], "bom_item_missing", 1);
    // The line the CAD now models comes off, and the warning with it.
    p.ok(&["bom", "remove", "BOX-1", &line]);
    assert_eq!(p.ok(&["bom", "show", "BOX-1"])["findings"], json!([]));
    // A link no folder holds is a warning, never a failure.
    p.ok(&[
        "item",
        "link",
        "GLUE-1",
        "ryueda",
        "44444444444444444444444444444444",
        "main",
    ]);
    let check = p.ok(&["check"]);
    assert!(
        check["faults"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["code"] == "item_link_unresolved"),
        "{check}"
    );
    let used = p.ok(&["where-used", "SCREW-1", "--working", "--no-dependents"]);
    let via: Vec<&str> = used["working"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["via"].as_str().unwrap())
        .collect();
    assert_eq!(via, ["ryucad"], "{used}");
    p.ok(&["item", "unlink", "GLUE-1", "ryueda"]);
}

#[test]
fn imports_from_the_cli() {
    let p = Pair::project();
    p.ok(&["settings", "edit", "--class", "machined"]);
    let csv = "Item ID,Part No.,Descripton\n1,100-0001,Bracket\n2,100-0002,Screw\n";
    for top in [&p.direct, &p.daemon] {
        fs::write(top.join("p/items.csv"), csv).unwrap();
    }
    let g = p.ok(&["import", "guess", "items.csv", "--save", "erp"]);
    assert_eq!(g["saved"], "imports/erp.json");
    assert_eq!(g["mapping"]["key"], "Item ID");
    assert_eq!(g["mapping"]["fields"]["description"]["from"], "Descripton");
    p.fails(
        &["import", "guess", "items.csv", "--save", "erp"],
        "conflict",
        1,
    );
    let c = p.ok(&["import", "check", "erp", "items.csv"]);
    assert_eq!(c["rows"], 2);
    let dry = p.ok(&["import", "run", "erp", "items.csv", "--dry-run"]);
    assert_eq!(
        (dry["created"]["count"].clone(), dry["written"].clone()),
        (json!(2), json!(0))
    );
    let r = p.ok(&["import", "run", "erp", "items.csv"]);
    assert_eq!(r["written"], 2);
    let again = p.ok(&["import", "run", "erp", "items.csv"]);
    assert_eq!(
        (again["unchanged"].clone(), again["written"].clone()),
        (json!(2), json!(0))
    );
    let l = p.ok(&["import", "list"]);
    assert_eq!(l["imports"][0]["items"], 2);
    p.fails(&["import", "run", "nope", "items.csv"], "not_found", 1);
    p.fails(
        &["import", "run", "erp", "items.csv", "--prefer", "both"],
        "usage",
        2,
    );
    assert_eq!(p.files(&p.direct), p.files(&p.daemon));
    // A quantity column alone, and an MPN with no manufacturer: the
    // proposal says what to finish, and refuses to be saved unfinished.
    for top in [&p.direct, &p.daemon] {
        fs::write(top.join("p/bom.csv"), "MPN,Qty\nX-1,2\n").unwrap();
    }
    let g = p.ok(&["import", "guess", "bom.csv"]);
    assert_eq!(g["todo"].as_array().unwrap().len(), 2, "{g}");
    p.fails(
        &["import", "guess", "bom.csv", "--save", "bom"],
        "invalid_param",
        1,
    );
}

#[test]
fn documents_from_the_cli() {
    let p = Pair::project();
    for top in [&p.direct, &p.daemon] {
        fs::write(top.join("spec.pdf"), b"%PDF-1.7 one").unwrap();
        fs::write(top.join("spec v2.pdf"), b"%PDF-1.7 two!").unwrap();
    }
    p.ok(&[
        "settings",
        "edit",
        "--scheme",
        "doc",
        "--scheme-kind",
        "document",
        "--pattern",
        "DOC-\\d{4}",
        "--next-template",
        "DOC-{seq:4}",
    ]);
    let d = p.ok(&[
        "document",
        "add",
        "../spec.pdf",
        "--next",
        "--title",
        "Bracket spec",
        "--type",
        "specification",
    ]);
    assert_eq!(d["document"]["number"], "DOC-0001");
    let id = d["document"]["id"].as_str().unwrap().to_owned();
    let item = p.ok(&["item", "create", "100-200"])["item"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    p.ok(&["document", "attach", "DOC-0001", "100-200"]);
    assert_eq!(
        p.ok(&["document", "show", &id])["items"][0]["number"],
        "100-200"
    );
    assert_eq!(
        p.ok(&["document", "list", "--type", "specification"])["count"],
        1
    );
    let (code, v) = p.both(&["check"]);
    assert_eq!((code, &v["result"]["errors"]), (0, &json!(0)), "{v}");
    let got = p.ok(&["document", "get", "DOC-0001", "--out", "../got.pdf"]);
    assert_eq!(got["size"], 12);
    for top in [&p.direct, &p.daemon] {
        assert_eq!(fs::read(top.join("got.pdf")).unwrap(), b"%PDF-1.7 one");
    }
    // Bytes changed by hand fail check, both ways, until replaced.
    let bytes = format!("p/documents/{}/{id}/spec.pdf", &id[..2]);
    for top in [&p.direct, &p.daemon] {
        fs::write(top.join(&bytes), b"tampered").unwrap();
    }
    p.fails(&["check"], "check_failed", 1);
    p.ok(&["document", "replace", &id, "../spec v2.pdf"]);
    let (code, _) = p.both(&["check"]);
    assert_eq!(code, 0);
    p.fails(&["document", "remove", &id], "document_in_use", 1);
    p.ok(&["document", "detach", &id, &item]);
    p.ok(&["document", "remove", &id]);
    p.fails(&["document", "show", &id], "document_not_found", 1);
    assert_eq!(p.files(&p.direct), p.files(&p.daemon));
}

#[test]
fn a_replaced_document_is_undone_through_the_daemon() {
    let p = Pair::project();
    fs::write(p.daemon.join("a.pdf"), b"%PDF a").unwrap();
    fs::write(p.daemon.join("b.pdf"), b"%PDF b").unwrap();
    let (code, d) = p.run_in(
        &p.daemon,
        &[
            "document", "add", "../a.pdf", "--number", "D-1", "--title", "A",
        ],
    );
    assert_eq!(code, 0, "{d}");
    let id = d["result"]["document"]["id"].as_str().unwrap().to_owned();
    let (code, _) = p.run_in(&p.daemon, &["document", "replace", "D-1", "../b.pdf"]);
    assert_eq!(code, 0);
    let (code, _) = p.run_in(&p.daemon, &["undo"]);
    assert_eq!(code, 0);
    let back = p
        .daemon
        .join(format!("p/documents/{}/{id}/a.pdf", &id[..2]));
    assert_eq!(
        fs::read(back).unwrap(),
        b"%PDF a",
        "undo brings the old bytes back"
    );
    assert!(
        !p.daemon
            .join(format!("p/documents/{}/{id}/b.pdf", &id[..2]))
            .exists()
    );
}

#[test]
fn a_history_imports_and_shows_from_the_cli() {
    let p = Pair::project();
    let mapping = ryuplm::canonical::to_string(&json!({"format": 2, "kind": "ryuplm.import",
        "reader": {"type": "csv"}, "key": "PN", "fields": {"number": {"from": "PN"}},
        "history": {"revision": "Rev", "date": {"from": "Date", "date": ["DD/MM/YYYY"]}}}));
    let csv = "PN,Rev,Date\n100-0001,A,07/03/2019\n100-0001,B,02/11/2020\n";
    for top in [&p.direct, &p.daemon] {
        fs::create_dir_all(top.join("p/imports")).unwrap();
        fs::write(top.join("p/imports/hist.json"), &mapping).unwrap();
        fs::write(top.join("p/hist.csv"), csv).unwrap();
    }
    let c = p.ok(&["import", "check", "hist", "hist.csv"]);
    assert_eq!(c["rows"], 1, "one row per key: {c}");
    let r = p.ok(&["import", "run", "hist", "hist.csv"]);
    assert_eq!(r["created"]["count"], 1);
    // Item answers may carry the item's own warnings (its number matches
    // no scheme), so these two compare both ways without `ok`'s check.
    let shown = |args: &[&str]| {
        let (code, v) = p.both(args);
        assert_eq!(code, 0, "{args:?}: {v}");
        v["result"].clone()
    };
    let s = shown(&["item", "show", "100-0001"]);
    assert_eq!(
        s["legacy"][1],
        json!({"label": "B", "date": "2020-11-02", "values": {"number": "100-0001"},
               "import": "hist", "carried": true})
    );
    assert_eq!(s["state"]["next"], "C");
    let l = shown(&["release", "list", "100-0001"]);
    assert_eq!(l["legacy"], s["legacy"]);
    assert_eq!(p.files(&p.direct), p.files(&p.daemon));
}

#[test]
fn git_attributes_are_the_drivers_lines() {
    // Outside any catalogue: the service asks before it has a checkout.
    let dir = tempfile::tempdir().unwrap();
    let out = Command::cargo_bin("ryuplm")
        .unwrap()
        .current_dir(dir.path())
        .args(["git", "attributes"])
        .output()
        .unwrap();
    let (code, v) = parse(out, dir.path());
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["result"]["schema"], 1);
    assert_eq!(v["result"]["lines"], json!(ryuplm::drivers::LINES));
    assert!(
        v["result"]["lines"]
            .as_array()
            .unwrap()
            .iter()
            .any(|l| l == "items/*/*.json merge=ryuplm diff=ryuplm text eol=lf")
    );
}

/// `git` in `dir`, with an identity and no inherited repository.
fn git(dir: &Path, args: &[&str]) {
    let out = std::process::Command::new("git")
        .current_dir(dir)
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

#[test]
#[cfg_attr(
    not(feature = "cad"),
    ignore = "needs ryucad's lines: the `cad` feature"
)]
fn the_services_answers_from_the_cli() {
    let p = Pair::project();
    let pid = mech(&p);
    for n in ["BOX-1", "SCREW-1", "GLUE-1"] {
        p.ok(&["item", "create", n, "--name", n]);
    }
    p.ok(&["item", "link", "BOX-1", "ryucad", pid, "box"]);
    p.ok(&["item", "link", "SCREW-1", "ryucad", pid, "screw"]);
    let added = p.ok(&["bom", "add", "BOX-1", "GLUE-1", "0.5", "--unit", "kg"]);
    let line = added["line"].as_str().unwrap().to_owned();
    let box_id = p.ok(&["item", "show", "BOX-1"])["item"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    // Every answer the service reads says its schema.
    for args in [
        vec!["info"],
        vec!["item", "list"],
        vec!["item", "show", "BOX-1"],
        vec!["release", "list"],
        vec!["bom", "show", "BOX-1"],
        vec!["reps"],
        vec!["check"],
    ] {
        assert_eq!(p.ok(&args)["schema"], 1, "{args:?}");
    }
    // A window, both ways.
    let w = p.ok(&[
        "item", "list", "--sort", "number", "--offset", "1", "--limit", "1",
    ]);
    assert_eq!(
        (
            w["total"].clone(),
            w["count"].clone(),
            w["items"][0]["number"].clone()
        ),
        (json!(3), json!(1), json!("GLUE-1"))
    );
    assert_eq!(p.ok(&["item", "list", "--text", "screw"])["total"], 1);
    p.fails(&["item", "list", "--sort", "colour"], "invalid_param", 1);
    // What it reaches.
    let reps = p.ok(&["reps"]);
    assert_eq!(
        (
            reps["projects"][0]["project"].clone(),
            reps["projects"][0]["items"].clone()
        ),
        (json!(pid), json!(2))
    );
    // References.
    let r = p.ok(&[
        "resolve",
        &format!("item/{box_id}"),
        &format!("item/{box_id}/line/{line}"),
        "item/zzzzzzzzzzzzf",
    ]);
    let standing: Vec<&str> = r["refs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["standing"].as_str().unwrap())
        .collect();
    assert_eq!(standing, ["here", "here", "gone"]);
    p.fails(&["resolve", "sheet:1"], "invalid_param", 1);
    // The index: the same bytes in process and through the daemon.
    let mut texts = Vec::new();
    for top in [&p.direct, &p.daemon] {
        let (code, v) = p.run_in(top, &["index", "--out", "../index.jsonl"]);
        assert_eq!(code, 0, "{v}");
        assert_eq!(
            (v["result"]["items"].clone(), v["result"]["lines"].clone()),
            (json!(3), json!(2))
        );
        texts.push(fs::read_to_string(top.join("index.jsonl")).unwrap());
    }
    // `Pair::project` copies one manifest to both folders, so they match.
    assert_eq!(texts[0], texts[1]);
    let lines: Vec<Value> = texts[0]
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let boxed = lines.iter().find(|l| l["number"] == "BOX-1").unwrap();
    let from: Vec<&str> = boxed["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["from"].as_str().unwrap())
        .collect();
    assert_eq!(from, ["own", "ryucad"], "{boxed}");
    assert_eq!(boxed["links"][0]["resolved"], true);
    // check --against, in a repository of each folder's own. The two
    // commits differ (their times do), so each way is read by itself.
    for top in [&p.direct, &p.daemon] {
        let root = top.join("p");
        git(&root, &["init", "-q", "-b", "main"]);
        git(&root, &["add", "-A"]);
        git(&root, &["commit", "-q", "-m", "base"]);
    }
    p.ok(&["item", "create", "NEW-1"]);
    for top in [&p.direct, &p.daemon] {
        let (code, v) = p.run_in(top, &["check", "--against", "HEAD"]);
        assert_eq!(code, 0, "{v}");
        let a = &v["result"]["against"];
        assert_eq!(a["items"]["added"][0]["number"], "NEW-1");
        assert_eq!(a["rev"], "HEAD");
        assert_eq!(a["commit"].as_str().unwrap().len(), 40);
        let (code, v) = p.run_in(top, &["check", "--against", "no-such-rev"]);
        assert_eq!(
            (code, &v["error"]["code"]),
            (1, &json!("rev_not_found")),
            "{v}"
        );
    }
}

/// The live session from the CLI (design 938): an agent selects by
/// number and the session keeps the ID; highlights, status and a view;
/// a show with nobody attached shows no one; and none of it in process.
#[test]
fn live_requests_from_the_cli() {
    let p = Pair::project();
    let d = p.daemon.clone();
    assert_eq!(p.run_in(&d, &["item", "create", "A-1"]).0, 0);
    let (c, v) = p.run_in(&d, &["select", "item/A-1"]);
    assert_eq!(c, 0, "{v}");
    let picked = v["result"]["selection"][0].as_str().unwrap().to_owned();
    assert!(
        picked.starts_with("item/") && picked != "item/A-1",
        "{picked}"
    );
    let (_, who) = p.run_in(&d, &["participants"]);
    let agent = who["result"]["participants"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["name"] == "agent")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let (_, s) = p.run_in(&d, &["selection", "--of", &agent]);
    assert_eq!(s["result"]["objects"][0]["number"], "A-1");
    for args in [
        &["highlight", "item/A-1", "--style", "pending"][..],
        &["highlight", "--clear"],
        &["status", "renumbering", "--ref", "item/A-1"],
        &[
            "view", "set", "--item", "A-1", "--tab", "bom", "--sort", "number",
        ],
    ] {
        let (c, v) = p.run_in(&d, args);
        assert_eq!(c, 0, "{args:?}: {v}");
    }
    let (_, v) = p.run_in(&d, &["view", "--of", &agent]);
    assert_eq!(v["result"]["view"]["tab"], "bom");
    assert_eq!(v["result"]["view"]["list"]["sort"], "number");
    let (c, v) = p.run_in(&d, &["show", "item/A-1"]);
    assert_eq!((c, &v["result"]["shown"]), (0, &json!([])), "{v}");
    let (_, v) = p.run_in(&d, &["select", "item/NOPE"]);
    assert_eq!(v["error"]["code"], "item_not_found");
    let (_, v) = p.run_in(&d, &["highlight", "item/A-1", "--style", "loud"]);
    assert_eq!(v["error"]["code"], "usage");
    let (_, v) = p.run_in(&p.direct, &["select", "item/A-1"]);
    assert_eq!(v["error"]["code"], "no_live_session");
}

/// `ryuplm open` (design 938): RYUPLM_APP's program on the catalogue's
/// folder, detached; `app_not_installed` (exit 4) when there is none.
#[test]
fn open_starts_the_app_or_says_it_isnt_installed() {
    let p = Pair::project();
    let missing = p.run.with_file_name("no-such-app");
    let mut cmd = ryuplm(&p.run);
    cmd.current_dir(p.direct.join("p"))
        .env("RYUPLM_APP", &missing)
        .arg("open");
    let (code, v) = parse(cmd.output().unwrap(), &p.direct);
    assert_eq!(
        (code, v["error"]["code"].as_str()),
        (4, Some("app_not_installed")),
        "{v}"
    );
    #[cfg(unix)]
    {
        let said = p.run.with_file_name("app-said");
        let app = p.run.with_file_name("fake-app");
        ryu_doc::testing::write_program(
            &app,
            // Written aside and renamed in, so a reader never sees it empty:
            // `>` creates the file before echo fills it (#1227).
            &format!(
                "#!/bin/sh\necho \"$1\" > '{0}.tmp' && mv '{0}.tmp' '{0}'\n",
                said.display()
            ),
        );
        let mut cmd = ryuplm(&p.run);
        cmd.current_dir(p.direct.join("p"))
            .env("RYUPLM_APP", &app)
            .arg("open");
        let (code, v) = parse(cmd.output().unwrap(), &p.direct);
        assert_eq!((code, &v["result"]["opened"]), (0, &json!("new")), "{v}");
        let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
        // The shell creates the file before `echo` writes to it: wait for
        // the whole line, not just the file.
        let dir = loop {
            match fs::read_to_string(&said) {
                Ok(t) if t.ends_with('\n') => break t,
                _ => {
                    assert!(std::time::Instant::now() < end, "the app never ran");
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
            }
        };
        assert_eq!(Path::new(dir.trim()), p.direct.join("p"));
    }
}

#[test]
fn compliance_from_the_cli() {
    let p = Pair::project();
    for top in [&p.direct, &p.daemon] {
        fs::write(top.join("cert.pdf"), b"%PDF cert").unwrap();
    }
    p.ok(&[
        "settings",
        "edit",
        "--regulation",
        "rohs",
        "--title",
        "EU RoHS",
        "--required",
        "on",
        "--evidence",
        "on",
    ]);
    p.ok(&["item", "create", "KIT-1"]);
    p.ok(&["item", "create", "SCREW-1"]);
    p.ok(&["bom", "add", "KIT-1", "SCREW-1", "4"]);
    let doc = p.ok(&[
        "document",
        "add",
        "../cert.pdf",
        "--number",
        "CERT-1",
        "--title",
        "RoHS CoC",
        "--type",
        "certificate",
        "--valid-until",
        "2026-06-30",
    ]);
    let _ = doc;
    p.ok(&[
        "compliance",
        "declare",
        "SCREW-1",
        "rohs",
        "--status",
        "exempt",
        "--exemption",
        "7(a)",
        "--evidence",
        "CERT-1",
        "--as-of",
        "2026-01-10",
    ]);
    let show = p.ok(&["compliance", "show", "KIT-1", "--as-of", "2026-01-15"]);
    assert_eq!(show["regulations"][0]["effective"], "exempt");
    assert_eq!(show["regulations"][0]["exemptions"][0]["exemption"], "7(a)");
    let list = p.ok(&[
        "compliance",
        "list",
        "--regulation",
        "rohs",
        "--as-of",
        "2026-01-15",
    ]);
    assert_eq!(list["counts"]["rohs"]["exempt"], 2);
    // Expired by July: a warning, so check still passes.
    let (code, v) = p.both(&["check", "--as-of", "2026-07-01"]);
    assert_eq!(code, 0, "{v}");
    assert!(
        v["result"]["faults"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["code"] == "compliance_evidence_expired"),
        "{v}"
    );
    p.fails(
        &[
            "compliance",
            "declare",
            "SCREW-1",
            "prop65",
            "--status",
            "compliant",
        ],
        "compliance_regulation_unknown",
        1,
    );
    // Several items, the regulation last.
    let two = p.ok(&[
        "compliance",
        "declare",
        "KIT-1",
        "SCREW-1",
        "rohs",
        "--status",
        "not_applicable",
    ]);
    assert_eq!(two["items"].as_array().unwrap().len(), 2);
    p.ok(&["compliance", "clear", "KIT-1", "rohs"]);
    p.ok(&[
        "compliance",
        "declare",
        "SCREW-1",
        "rohs",
        "--status",
        "exempt",
        "--exemption",
        "7(a)",
        "--evidence",
        "CERT-1",
        "--as-of",
        "2026-01-10",
    ]);
    p.fails(
        &["settings", "edit", "--regulation", "rohs", "--remove"],
        "compliance_regulation_in_use",
        1,
    );
    p.ok(&["compliance", "clear", "SCREW-1", "rohs"]);
    // Undo needs the daemon: there only.
    let (code, v) = p.run_in(&p.daemon, &["undo"]);
    assert_eq!(code, 0, "{v}");
    let (_, v) = p.run_in(&p.daemon, &["item", "show", "SCREW-1"]);
    assert_eq!(
        v["result"]["compliance"]["rohs"]["effective"], "exempt",
        "{v}"
    );
}

#[test]
fn costs_from_the_cli() {
    let p = Pair::project();
    p.ok(&["item", "create", "KIT-1"]);
    p.ok(&["item", "create", "SUB-1"]);
    p.ok(&["item", "create", "SCREW-1"]);
    p.ok(&["bom", "add", "KIT-1", "SUB-1", "2"]);
    p.ok(&["bom", "add", "SUB-1", "SCREW-1", "3"]);
    // No currency anywhere: refused.
    p.fails(
        &["cost", "set", "SCREW-1", "--amount", "12.50"],
        "cost_currency_missing",
        1,
    );
    let s = p.ok(&["settings", "edit", "--currency", "USD"]);
    assert_eq!(s["catalogue"]["cost"]["currency"], "USD");
    let v = p.ok(&[
        "cost",
        "set",
        "SCREW-1",
        "--amount",
        "12.50",
        "--per",
        "100",
        "--as-of",
        "2026-11-01",
        "--source",
        "Quote Q-2291",
    ]);
    assert_eq!(
        v["items"][0]["unit_cost"],
        json!({"amount": "0.125", "currency": "USD"})
    );
    p.fails(
        &["cost", "set", "SCREW-1", "--amount", "1,000"],
        "invalid_param",
        1,
    );
    let shown = p.ok(&["item", "show", "SCREW-1"]);
    assert_eq!(shown["unit_cost"]["amount"], "0.125");
    let one = p.ok(&["bom", "show", "KIT-1", "--cost"]);
    assert_eq!(one["lines"][0]["no_cost"], "unrecorded");
    let rolled = p.ok(&["bom", "show", "KIT-1", "--rolled"]);
    assert_eq!(rolled["lines"][0]["extended"], "0.75");
    assert_eq!(rolled["sum"]["currencies"], json!({"USD": "0.75"}));
    assert_eq!(rolled["basis"], "recorded material");
    let list = p.ok(&["item", "list", "--sort", "cost"]);
    assert_eq!(list["items"][0]["number"], "SCREW-1");
    // Removing the currency while SCREW-1 relies on it: refused.
    p.fails(
        &["settings", "edit", "--currency", "none"],
        "cost_currency_missing",
        1,
    );
    // Several items, then clear one.
    let two = p.ok(&[
        "cost",
        "set",
        "KIT-1",
        "SUB-1",
        "--amount",
        "1",
        "--currency",
        "EUR",
    ]);
    assert_eq!(two["items"].as_array().unwrap().len(), 2);
    p.ok(&["cost", "clear", "KIT-1"]);
    // Undo needs the daemon: there only.
    let (code, v) = p.run_in(&p.daemon, &["undo"]);
    assert_eq!(code, 0, "{v}");
    let (_, v) = p.run_in(&p.daemon, &["item", "show", "KIT-1"]);
    assert_eq!(v["result"]["item"]["cost"]["amount"], "1", "{v}");
}

/// `daemon status`, as `ask` runs it, once the daemon isn't busy. Status
/// never waits: while anything holds the session, if only the goodbye of a
/// client that has just left, it answers `busy` and nothing of the
/// session. Anything else missing from it isn't waited for.
fn status_of(ask: impl Fn() -> (i32, Value)) -> Value {
    let start = std::time::Instant::now();
    loop {
        let (code, v) = ask();
        assert_eq!(code, 0, "{v}");
        if v["result"]["busy"] != true {
            return v;
        }
        assert!(start.elapsed().as_secs() < 10, "always busy: {v}");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// A daemon's session watches its catalogue (ryucad 34.A, #1018): after
/// a request, `daemon status` says so, and a write from outside is seen.
#[test]
fn a_daemon_watches_its_catalogue() {
    let p = Pair::project();
    let root = p.daemon.join("p");
    let (code, v) = p.run_in(&p.daemon, &["info"]);
    assert_eq!(code, 0, "{v}");
    let (code, v) = p.run_in(&p.daemon, &["info"]);
    assert_eq!(code, 0, "{v}");
    let v = status_of(|| {
        let out = ryuplm(&p.run)
            .current_dir(&root)
            .args(["daemon", "status"])
            .output()
            .unwrap();
        parse(out, &p.daemon)
    });
    let w = &v["result"]["session"]["watch"];
    assert_eq!(w["watching"], true, "{v}");
    assert_eq!(w["full_checks"], 1, "{v}");
}

#[test]
fn request_template_prints_and_writes_the_form() {
    let p = Pair::project();
    let v = p.ok(&["request", "template"]);
    assert_eq!(v["path"], ".github/ISSUE_TEMPLATE/change-request.yml");
    assert_eq!(v["label"], "change-request");
    assert!(
        v["text"]
            .as_str()
            .unwrap()
            .starts_with("name: Change request\n")
    );
    assert!(v.get("written").is_none());

    // The catalogue sits in <top>/p: the form goes at the repository's root.
    let top = &p.direct;
    assert!(
        std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(top)
            .status()
            .unwrap()
            .success()
    );
    let write = |more: &[&str]| {
        let mut args = vec!["request", "template", "--write"];
        args.extend_from_slice(more);
        p.run_in(top, &args)
    };
    let (code, v) = write(&[]);
    assert_eq!((code, &v["result"]["written"]), (0, &json!(true)), "{v}");
    let at = top.join(".github/ISSUE_TEMPLATE/change-request.yml");
    assert_eq!(
        fs::read_to_string(&at).unwrap(),
        v["result"]["text"].as_str().unwrap()
    );
    // Again: nothing to write.
    let (code, v) = write(&[]);
    assert_eq!((code, &v["result"]["written"]), (0, &json!(false)), "{v}");
    // A different file is kept, unless forced.
    fs::write(&at, "name: Ours\n").unwrap();
    let (code, v) = write(&[]);
    assert_eq!(
        (code, &v["error"]["code"]),
        (1, &json!("request_template_differs")),
        "{v}"
    );
    assert_eq!(fs::read_to_string(&at).unwrap(), "name: Ours\n");
    let (code, v) = write(&["--force"]);
    assert_eq!((code, &v["result"]["written"]), (0, &json!(true)), "{v}");
    // The same text with CRLF line ends is the same form.
    let crlf = fs::read_to_string(&at).unwrap().replace('\n', "\r\n");
    fs::write(&at, crlf).unwrap();
    let (code, v) = write(&[]);
    assert_eq!((code, &v["result"]["written"]), (0, &json!(false)), "{v}");
}

/// Runs `args` in `dir`, a folder with no catalogue, with `stdin`.
fn outside(dir: &Path, args: &[&str], stdin: &str) -> Value {
    let out = ryuplm(&dir.join("run"))
        .current_dir(dir)
        .env("RYUPLM_NO_DAEMON", "1")
        .args(args)
        .write_stdin(stdin)
        .output()
        .unwrap();
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn request_template_needs_no_catalogue_but_a_repository_to_write() {
    let dir = tempfile::tempdir().unwrap();
    // Not below this checkout's own repository: /tmp may be, on a worker.
    if dir.path().ancestors().any(|d| d.join(".git").exists()) {
        return;
    }
    let v = outside(dir.path(), &["request", "template"], "");
    assert_eq!(v["ok"], true, "{v}");
    let v = outside(dir.path(), &["request", "template", "--write"], "");
    assert_eq!(v["error"]["code"], "not_a_git_repo", "{v}");
}

#[test]
fn requests_are_written_and_read_from_the_cli() {
    let p = Pair::project();
    p.ok(&["item", "create", "A-1", "--name", "Bracket"]);
    p.ok(&["item", "create", "A-2"]);
    let w = p.ok(&[
        "request",
        "write",
        "--item",
        "A-1",
        "--item",
        "A-2",
        "--reason",
        "defect",
        "--priority",
        "high",
        "--description",
        "It cracks.",
    ]);
    assert_eq!(w["label"], "change-request");
    let body = w["body"].as_str().unwrap().to_owned();
    assert!(body.starts_with("### Items\n\nA-1\nA-2\n"), "{body}");
    p.fails(&["request", "write", "--item", "NOPE"], "item_not_found", 1);

    // --out writes the body as a file, the same in both.
    for top in [&p.direct, &p.daemon] {
        let (code, v) = p.run_in(
            top,
            &["request", "write", "--item", "A-1", "--out", "body.md"],
        );
        assert_eq!(code, 0, "{v}");
        assert_eq!(
            fs::read_to_string(top.join("p/body.md")).unwrap(),
            v["result"]["body"].as_str().unwrap()
        );
        fs::remove_file(top.join("p/body.md")).unwrap();
        fs::write(
            top.join("issue.json"),
            json!({"number": 7, "title": "Cracks", "body": body,
                   "labels": [{"name": "change-request"}]})
            .to_string(),
        )
        .unwrap();
        fs::write(top.join("bare.md"), &body).unwrap();
    }
    let r = p.ok(&["request", "read", "../issue.json"]);
    assert_eq!(
        (&r["closes"], &r["labelled"], &r["priority"], &r["reason"]),
        (&json!("#7"), &json!(true), &json!("high"), &json!("defect"))
    );
    assert_eq!(
        (&r["parts"][0]["number"], &r["parts"][0]["name"]),
        (&json!("A-1"), &json!("Bracket"))
    );
    let r = p.ok(&["request", "read", "../bare.md", "--body"]);
    assert_eq!(r["parts"].as_array().unwrap().len(), 2);
    assert_eq!(r["description"], "It cracks.");
    p.fails(&["request", "read", "../bare.md"], "invalid_param", 1);
}

#[test]
fn request_read_outside_a_catalogue_reads_without_resolving() {
    let dir = tempfile::tempdir().unwrap();
    let v = outside(
        dir.path(),
        &["request", "read", "--body"],
        "### Items\n\nA-1\n\n### Priority\n\nLow\n",
    );
    assert_eq!(v["ok"], true, "{v}");
    assert_eq!(v["result"]["parts"], json!([{"as_written": "A-1"}]));
    assert_eq!(v["result"]["priority"], "low");
    // An empty body answers: the service's probe.
    let v = outside(dir.path(), &["request", "read", "--body"], "");
    assert_eq!(v["result"]["parts"], json!([]), "{v}");
    // --in must name a catalogue.
    let v = outside(
        dir.path(),
        &["request", "read", "--body", "--in", "nowhere"],
        "",
    );
    assert_eq!(v["error"]["code"], "project_not_found", "{v}");
}

#[test]
fn an_eco_starts_from_a_request() {
    let p = Pair::project();
    p.ok(&["item", "create", "A-1"]);
    for top in [&p.direct, &p.daemon] {
        fs::write(
            top.join("issue.json"),
            json!({"number": 12, "title": "Bracket cracks",
                   "body": "### Items\n\nA-1\n\n### Reason\n\nDefect\n\n### Priority\n\nHigh\n"})
            .to_string(),
        )
        .unwrap();
        fs::write(top.join("words.txt"), "not json").unwrap();
    }
    let e = p.ok(&["eco", "create", "--next", "--request", "../issue.json"]);
    assert_eq!(
        (
            &e["eco"]["title"],
            &e["eco"]["priority"],
            &e["eco"]["closes"]
        ),
        (&json!("Bracket cracks"), &json!("high"), &json!(["#12"]))
    );
    assert_eq!(e["eco"]["reason"]["category"], "defect");
    assert_eq!(e["eco"].get("affected"), None, "no entries are copied");
    assert_eq!(
        (&e["request"]["closes"], &e["request"]["parts"][0]["number"]),
        (&json!("#12"), &json!("A-1"))
    );
    // Flags win over the request's.
    let e = p.ok(&[
        "eco",
        "create",
        "--next",
        "--request",
        "../issue.json",
        "--title",
        "Thicker bracket",
        "--priority",
        "low",
    ]);
    assert_eq!(
        (
            &e["eco"]["title"],
            &e["eco"]["priority"],
            &e["eco"]["closes"]
        ),
        (&json!("Thicker bracket"), &json!("low"), &json!(["#12"]))
    );
    // Undone as one change (undo is the daemon's).
    let (code, v) = p.run_in(&p.daemon, &["undo"]);
    assert_eq!(code, 0, "{v}");
    let (_, v) = p.run_in(&p.daemon, &["eco", "list"]);
    assert_eq!(v["result"]["count"], 1, "{v}");
    let (code, v) = p.run_in(&p.daemon, &["redo"]);
    assert_eq!(code, 0, "{v}");
    p.fails(
        &["eco", "create", "--next", "--request", "../words.txt"],
        "invalid_param",
        1,
    );
    // Without a request a title is still needed.
    p.fails(&["eco", "create", "--next"], "usage", 2);
}

/// `ryuplm ARGS --help` as one line of words, however clap wraps it.
fn help(args: &[&str]) -> String {
    let out = Command::cargo_bin("ryuplm")
        .unwrap()
        .args(args)
        .arg("--help")
        .output()
        .unwrap();
    assert!(out.status.success(), "ryuplm {args:?} --help");
    String::from_utf8(out.stdout)
        .unwrap()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// #1166: an item counted in metres with no amount is a warning in
/// `check`, before a release refuses it; setting the amount clears it.
#[test]
fn check_warns_of_an_amount_a_release_needs() {
    let p = Pair::project();
    let id = p.ok(&["item", "create", "W-1", "--unit", "m"])["item"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let c = p.ok(&["check"]);
    assert_eq!(
        (&c["errors"], &c["warnings"]),
        (&json!(0), &json!(1)),
        "{c}"
    );
    let f = &c["faults"][0];
    assert_eq!(
        (&f["code"], &f["severity"], &f["details"]["item"]),
        (&json!("bom_amount_missing"), &json!("warning"), &json!(id)),
        "{c}"
    );
    // An item counted each needs none.
    p.ok(&["item", "create", "S-1"]);
    p.ok(&["item", "edit", "W-1", "--property", "amount=600 mm"]);
    assert_eq!(p.ok(&["check"])["warnings"], 0);
}

/// #1193: JSON-valued flags read @FILE (relative to where ryuplm runs)
/// and stdin (`-`), so no shell's quoting matters. A file in UTF-8 with its BOM,
/// or in UTF-16LE (what Windows PowerShell 5.1's `>` writes), reads the
/// same.
#[test]
fn json_flags_take_a_file_or_stdin() {
    let p = Pair::project();
    let utf16 = |s: &str| -> Vec<u8> {
        let mut b = vec![0xFF, 0xFE];
        for u in s.encode_utf16() {
            b.extend(u.to_le_bytes());
        }
        b
    };
    let aml = r#"[{"manufacturer": "Mean Well", "mpn": "LRS-50-24", "status": "active", "preferred": true}]"#;
    for top in [&p.direct, &p.daemon] {
        fs::write(
            top.join("aml.json"),
            [&[0xEF, 0xBB, 0xBF][..], aml.as_bytes()].concat(),
        )
        .unwrap();
        fs::write(top.join("decl.json"), utf16(r#"{"type": "string"}"#)).unwrap();
        fs::write(top.join("finish.json"), "\"anodized black\"\n").unwrap();
    }
    p.ok(&[
        "settings",
        "edit",
        "--property",
        "finish",
        "--declaration",
        "@../decl.json",
    ]);
    let made = p.ok(&[
        "item",
        "create",
        "Q-1",
        "--aml",
        "@../aml.json",
        "--property",
        "finish=@../finish.json",
    ]);
    assert_eq!(
        made["item"]["aml"][0]["manufacturer"], "Mean Well",
        "{made}"
    );
    assert_eq!(
        made["item"]["properties"]["finish"], "anodized black",
        "{made}"
    );
    // From stdin, in process and through the daemon alike.
    let piped = |top: &Path, args: &[&str], input: &str| {
        let mut cmd = ryuplm(&p.run);
        cmd.current_dir(top.join("p"))
            .args(args)
            .write_stdin(input.to_owned());
        if top == p.direct {
            cmd.env("RYUPLM_NO_DAEMON", "1");
        }
        parse(cmd.output().unwrap(), top)
    };
    let one = r#"[{"manufacturer": "Diodes Incorporated", "mpn": "BAT54", "status": "nrnd"}]"#;
    let edit = ["item", "edit", "Q-1", "--aml", "-"];
    let a = piped(&p.direct, &edit, one);
    assert_eq!(a, piped(&p.daemon, &edit, one));
    assert_eq!(
        (a.0, &a.1["result"]["item"]["aml"][0]["manufacturer"]),
        (0, &json!("Diodes Incorporated")),
        "{}",
        a.1
    );
    // One flag a command reads stdin.
    let two = piped(
        &p.direct,
        &[
            "item",
            "edit",
            "Q-1",
            "--aml",
            "-",
            "--property",
            "finish=-",
        ],
        one,
    );
    // ryu-doc's shared reader (ryueda 15.C): a param fault naming its flag.
    assert_eq!(
        (two.0, &two.1["error"]["code"]),
        (1, &json!("invalid_param")),
        "{}",
        two.1
    );
    assert_eq!(two.1["error"]["details"]["flag"], "--aml", "{}", two.1);
    // A file that isn't there names itself.
    let e = p.fails(&["item", "edit", "Q-1", "--aml", "@../nope.json"], "io", 4);
    assert!(e["message"].as_str().unwrap().contains("nope.json"), "{e}");
    // The help says so.
    for (args, flag) in [
        (&["item", "create"][..], "--aml"),
        (&["settings", "edit"][..], "--declaration"),
    ] {
        let h = help(args);
        assert!(h.contains("@FILE") && h.contains("stdin"), "{flag}: {h}");
    }
}

/// #1311: --approvals reads @FILE and stdin too, as #1193's flags do, so
/// rules holding a space reach ryuplm from Windows PowerShell 5.1.
#[test]
fn approvals_take_a_file_or_stdin() {
    let p = Pair::project();
    let rules = r#"{"rules": [{"count": 1, "from": ["dana"], "parts": ["*"], "priority": ["critical"]}], "self": true}"#;
    for top in [&p.direct, &p.daemon] {
        let mut b = vec![0xFF, 0xFE];
        for u in rules.encode_utf16() {
            b.extend(u.to_le_bytes());
        }
        fs::write(top.join("rules.json"), b).unwrap();
    }
    let v = p.ok(&["settings", "edit", "--approvals", "@../rules.json"]);
    assert_eq!(v["ryupdm"]["approvals"]["self"], true, "{v}");
    p.ok(&["settings", "edit", "--no-approvals"]);
    let piped = |top: &Path| {
        let mut cmd = ryuplm(&p.run);
        cmd.current_dir(top.join("p"))
            .args(["settings", "edit", "--approvals", "-"])
            .write_stdin(rules.to_owned());
        if top == p.direct {
            cmd.env("RYUPLM_NO_DAEMON", "1");
        }
        parse(cmd.output().unwrap(), top)
    };
    let a = piped(&p.direct);
    assert_eq!(a, piped(&p.daemon));
    assert_eq!(
        (
            a.0,
            &a.1["result"]["ryupdm"]["approvals"]["rules"][0]["from"]
        ),
        (0, &json!(["dana"])),
        "{}",
        a.1
    );
    let h = help(&["settings", "edit"]);
    let at = h.find("--approvals <JSON>").unwrap();
    let said = &h[at..at + h[at..].find("--no-approvals").unwrap()];
    assert!(said.contains("@FILE") && said.contains("stdin"), "{said}");
}

/// #1316: the ECO help says which changes need an ECO and what makes one
/// implemented, so an agent working from --help needn't guess.
#[test]
fn the_eco_help_says_what_needs_one_and_when_it_is_implemented() {
    let eco = help(&["eco"]);
    for words in [
        "a BOM row",
        "a release record",
        "Costs",
        "--revising",
        "implemented once its file is on the release branch",
    ] {
        assert!(eco.contains(words), "eco --help lacks {words:?}: {eco}");
    }
    assert!(help(&["eco", "check"]).contains("--uncovered"));
    assert!(help(&["eco", "show"]).contains("implemented"));
    assert!(help(&["settings", "edit"]).contains("needs an ECO"));
}

/// #1327: compliance show, list and diff take the regulation positionally
/// too, as declare and clear do (or as --regulation, not both); declare's
/// help says a regulation is declared before it is used.
#[test]
fn compliance_takes_the_regulation_positionally_everywhere() {
    let p = Pair::project();
    p.ok(&[
        "settings",
        "edit",
        "--regulation",
        "rohs",
        "--title",
        "EU RoHS",
    ]);
    p.ok(&["item", "create", "A-1"]);
    p.ok(&[
        "compliance",
        "declare",
        "A-1",
        "rohs",
        "--status",
        "compliant",
    ]);
    let at = ["--as-of", "2026-12-01"];
    let a = p.ok(&[&["compliance", "show", "A-1", "rohs"][..], &at].concat());
    let b = p.ok(&[
        &["compliance", "show", "A-1", "--regulation", "rohs"][..],
        &at,
    ]
    .concat());
    assert_eq!(a, b);
    assert_eq!(a["regulations"].as_array().unwrap().len(), 1, "{a}");
    let l = p.ok(&[&["compliance", "list", "rohs"][..], &at].concat());
    assert_eq!(l["counts"]["rohs"]["compliant"], 1, "{l}");
    p.fails(
        &["compliance", "show", "A-1", "rohs", "--regulation", "rohs"],
        "usage",
        2,
    );
    assert!(help(&["compliance", "diff"]).contains("[REGULATION]"));
    let h = help(&["compliance", "declare"]);
    assert!(h.contains("settings edit --regulation"), "{h}");
}

/// #1165: undo never takes back an official release record (committed on
/// the release branch, tagged by sync); one deleted by hand fails
/// `release check` and `check`.
#[test]
fn an_official_release_record_is_never_undone() {
    let p = Pair::project();
    let root = p.daemon.join("p");
    git(&root, &["init", "-q", "-b", "main"]);
    let run = |args: &[&str]| {
        let (code, v) = p.run_in(&p.daemon, args);
        assert_eq!(code, 0, "{args:?}: {v}");
        v["result"].clone()
    };
    let id = run(&["item", "create", "P-1", "--name", "part"])["item"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-q", "-m", "items"]);
    // Committed on main, the record is official at once.
    run(&["release", "propose", "P-1"]);
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-q", "-m", "release"]);
    let synced = run(&["release", "sync"]);
    assert_eq!(synced["created"].as_array().unwrap().len(), 1, "{synced}");
    let path = format!("releases/{id}/A.json");
    let record = root.join(&path);
    let (code, v) = p.run_in(&p.daemon, &["undo"]);
    assert_eq!(
        (code, &v["error"]["code"]),
        (1, &json!("undo_released")),
        "{v}"
    );
    assert_eq!(v["error"]["details"]["files"], json!([path]), "{v}");
    assert!(record.is_file(), "the official record stays");
    assert_eq!(run(&["item", "show", "P-1"])["state"]["state"], "released");
    // The same from the repository's top, a folder below the catalogue and
    // one outside them, in process and through the daemon (#2270).
    let at = root.to_str().unwrap();
    let (above, below) = (root.parent().unwrap(), root.join("items"));
    for (from, dir) in [
        (root.as_path(), vec![]),
        (above, vec!["-C", at]),
        (below.as_path(), vec![]),
        (std::env::temp_dir().as_path(), vec!["-C", at]),
    ] {
        for direct in [false, true] {
            let say = |args: &[&str]| {
                let mut cmd = ryuplm(&p.run);
                cmd.current_dir(from).args(&dir).args(args);
                if direct {
                    cmd.env("RYUPLM_NO_DAEMON", "1");
                }
                parse(cmd.output().unwrap(), &p.daemon).1["result"].clone()
            };
            assert_eq!(say(&["release", "check"])["errors"], 0, "{from:?}");
            let v = say(&["item", "show", "P-1"]);
            assert_eq!(v["state"]["state"], "released", "{from:?}");
        }
    }
    // Deleted by hand, both checks fail.
    fs::remove_file(&record).unwrap();
    let (code, v) = p.run_in(&p.daemon, &["release", "check"]);
    assert_eq!(
        (code, &v["error"]["code"]),
        (1, &json!("check_failed")),
        "{v}"
    );
    let f = &v["error"]["details"]["findings"][0];
    assert_eq!(
        (
            f["code"].clone(),
            f["details"]["deleted"].clone(),
            f["details"]["working"].clone(),
            f["details"]["path"].clone()
        ),
        (
            json!("release_modified"),
            json!(true),
            json!(true),
            json!(path)
        ),
        "{v}"
    );
    let (code, v) = p.run_in(&p.daemon, &["check"]);
    assert_eq!(
        (code, &v["error"]["code"]),
        (1, &json!("check_failed")),
        "{v}"
    );
    assert_eq!(
        v["error"]["details"]["report"]["release"][0]["code"], "release_modified",
        "{v}"
    );
}

/// #1080: what the help says each flag takes.
#[test]
fn the_help_says_what_each_flag_takes() {
    let settings = help(&["settings", "edit"]);
    for want in [
        "regular expression",
        "{seq:N}",
        "MECH-{seq:5}",
        "--scheme-class",
    ] {
        assert!(settings.contains(want), "{want}: {settings}");
    }
    let edit = help(&["bom", "edit"]);
    assert!(edit.contains("not its find number"), "{edit}");
    let propose = help(&["release", "propose"]);
    assert!(propose.contains("BOM children"), "{propose}");
    let release = help(&["release"]);
    for want in ["release branch", "sync"] {
        assert!(release.contains(want), "{want}: {release}");
    }
    assert!(help(&["history"]).contains("oldest first"));
    let import = help(&["import", "run"]);
    assert!(import.contains("imports/<NAME>.json"), "{import}");
}

/// #1166: the AML's shape, amount and a mapping's class rules are in the
/// help an agent reads.
#[test]
fn the_help_gives_the_amls_shape_amount_and_class_rules() {
    for cmd in ["create", "edit"] {
        let h = help(&["item", cmd]);
        for want in [
            "\"manufacturer\"",
            "\"mpn\"",
            "\"status\"",
            "active, nrnd, obsolete or unknown",
            "\"preferred\": true",
            "alternates",
            "amount",
            "600 mm",
        ] {
            assert!(h.contains(want), "item {cmd}: {want}: {h}");
        }
    }
    let import = help(&["import"]);
    for want in ["\"when\"", "\"class\"", "first rule"] {
        assert!(import.contains(want), "{want}: {import}");
    }
}

/// #1082: `ryuplm config` reads and writes this machine's preferences, no
/// catalogue needed; pdm.dependents' folders are made absolute.
#[test]
fn config_gets_and_sets_a_preference() {
    let d = tempfile::tempdir().unwrap();
    let top = d.path().canonicalize().unwrap();
    fs::create_dir(top.join("boards")).unwrap();
    let run = top.join("run");
    let config = |args: &[&str]| {
        parse(
            ryuplm(&run)
                .current_dir(&top)
                .arg("config")
                .args(args)
                .output()
                .unwrap(),
            &top,
        )
    };
    let (code, v) = config(&["get", "pdm.dependents"]);
    assert_eq!(
        (code, &v["result"]["value"], &v["result"]["default"]),
        (0, &json!([]), &json!(true)),
        "{v}"
    );
    let (code, v) = config(&["set", "pdm.dependents", r#"["boards"]"#]);
    assert_eq!(code, 0, "{v}");
    let set = v["result"]["value"][0].as_str().unwrap().replace('\\', "/");
    assert_eq!(set, "<root>/boards", "{v}");
    let file = fs::read_to_string(top.join("config/preferences.json")).unwrap();
    assert!(file.contains("\"pdm.dependents\""), "{file}");
    let (_, v) = config(&["get"]);
    let keys: Vec<&str> = v["result"]["preferences"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["key"].as_str().unwrap())
        .collect();
    assert_eq!(keys, ryuplm::PREFERENCE_KEYS, "{v}");
    let (code, v) = config(&["set", "daemon.poll_ms", "5"]);
    assert_eq!(
        (code, &v["error"]["code"]),
        (1, &json!("invalid_setting")),
        "{v}"
    );
    let (code, v) = config(&["get", "no.such"]);
    assert_eq!(
        (code, &v["error"]["code"]),
        (1, &json!("unknown_setting")),
        "{v}"
    );
    // Set to its default, it is removed.
    assert_eq!(config(&["set", "pdm.dependents", "[]"]).0, 0);
    assert_eq!(
        config(&["get", "pdm.dependents"]).1["result"]["default"],
        true
    );
}

/// A catalogue whose items take the next number, in the pair's daemon
/// folder.
fn numbered() -> Pair {
    let p = Pair::project();
    let set = ["settings", "edit", "--scheme", "mech", "--pattern"];
    p.ok(&[
        &set[..],
        &[r"MECH-\d{5}", "--next-template", "MECH-{seq:5}"],
    ]
    .concat());
    p.ok(&["settings", "edit", "--class", "machined"]);
    p
}

/// `per` items created one after another on each of `writers` at once, the
/// command as `each` makes it; every number given out, in order.
fn numbers_given(p: &Pair, writers: usize, per: usize, each: &(dyn Fn(usize) -> Command + Sync)) {
    let made: Vec<Value> = std::thread::scope(|s| {
        let run = |w: usize| {
            let one = move |k: usize| {
                let name = format!("w{w}k{k}");
                let mut cmd = each(w);
                cmd.current_dir(p.daemon.join("p"));
                cmd.args([
                    "item", "create", "--next", "--class", "machined", "--name", &name,
                ]);
                parse(cmd.output().unwrap(), &p.daemon).1
            };
            (0..per).map(one).collect::<Vec<_>>()
        };
        let threads: Vec<_> = (0..writers).map(|w| s.spawn(move || run(w))).collect();
        threads
            .into_iter()
            .flat_map(|t| t.join().unwrap())
            .collect()
    });
    let given: std::collections::BTreeSet<String> = made
        .iter()
        .map(|v| {
            assert_eq!(v["ok"], true, "{v}");
            v["result"]["item"]["number"].as_str().unwrap().to_owned()
        })
        .collect();
    let want: Vec<String> = (1..=writers * per)
        .map(|n| format!("MECH-{n:05}"))
        .collect();
    assert_eq!(given.into_iter().collect::<Vec<_>>(), want);
    let (code, v) = p.run_in(&p.daemon, &["check"]);
    assert_eq!(code, 0, "{v}");
}

/// #2553: a process working without the daemon beside one that has it.
#[test]
fn no_part_number_is_given_out_twice() {
    let p = numbered();
    numbers_given(&p, 2, 25, &|w| {
        let mut cmd = ryuplm(&p.run);
        if w == 0 {
            cmd.env("RYUPLM_NO_DAEMON", "1");
        }
        cmd
    });
}

/// #2553: plain commands whose daemon can't start each work alone, which
/// gave 20 items 12 numbers. No socket's path may be this long; a pipe's
/// may, so not on Windows.
#[cfg(unix)]
#[test]
fn no_part_number_is_given_out_twice_without_a_daemon() {
    let p = numbered();
    let run = p.run.with_file_name("r".repeat(120));
    let at = std::time::Instant::now();
    numbers_given(&p, 4, 5, &|_| ryuplm(&run));
    // Each waited for its daemon, so each did try.
    assert!(at.elapsed() > std::time::Duration::from_secs(5));
}
