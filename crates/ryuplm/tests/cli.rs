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
    assert_eq!(
        (two.0, &two.1["error"]["code"]),
        (2, &json!("usage")),
        "{}",
        two.1
    );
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
        ("settings.show", &["settings", "show"]),
        ("settings.edit", &["settings", "edit"]),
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
        ("session.hello", &["participants"]),
        ("participant.list", &["participants"]),
        ("subscribe", &["watch"]),
        ("daemon.status", &["daemon", "status"]),
        ("daemon.shutdown", &["daemon", "stop"]),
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
    assert_eq!(
        keys,
        ["daemon.poll_ms", "pdm.dependents", "review.url"],
        "{v}"
    );
    let (code, v) = config(&["set", "daemon.poll_ms", "5"]);
    assert_eq!(
        (code, &v["error"]["code"]),
        (1, &json!("invalid_setting")),
        "{v}"
    );
    let (code, v) = config(&["get", "ui.theme"]);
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
