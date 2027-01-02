//! The CLI as an agent sees it: run the binary, parse stdout as JSON.
//!
//! Every scenario runs twice, in two identical projects: once in process
//! (`RYUCAD_NO_DAEMON=1`) and once through the project's daemon. Both must
//! give the same JSON and the same exit code.

mod fake_review;

use assert_cmd::Command;
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};

/// Replaces the project root with `<root>` in every string of `v`, trying
/// the forms in order.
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

/// Two identical projects, one served in process and one by a daemon.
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
        fs::create_dir(&direct).unwrap();
        fs::create_dir(&daemon).unwrap();
        Pair {
            direct: direct.canonicalize().unwrap(),
            daemon: daemon.canonicalize().unwrap(),
            run: dir.path().join("run"),
            _dir: dir,
        }
    }

    /// The command `run_in` runs, to spawn and read as it goes.
    fn spawned(&self, root: &Path, args: &[&str]) -> std::process::Child {
        self.piped(root, args).spawn().unwrap()
    }

    fn piped(&self, root: &Path, args: &[&str]) -> std::process::Command {
        let mut cmd = std::process::Command::new(assert_cmd::cargo::cargo_bin("ryucad"));
        // No repository above the test's folder is found (#1004).
        cmd.env("GIT_CEILING_DIRECTORIES", std::env::temp_dir());
        cmd.current_dir(root)
            .args(args)
            .env("RYUCAD_RUNTIME_DIR", &self.run)
            .env("RYUCAD_IDLE_TIMEOUT", "60")
            // Annotations' IDs and times alike both ways.
            .env("RYUCAD_ID_SEED", "cli")
            .env("RYUCAD_NOW", "2026-11-05T14:02:11Z")
            .env("RYUCAD_CONFIG_DIR", self.run.with_file_name("config"))
            // The agent skills folder too: doctor reads it.
            .env("CLAUDE_CONFIG_DIR", self.run.with_file_name("claude"))
            .env("RYUCAD_CACHE_DIR", root.with_extension("cache"))
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        if root == self.direct {
            cmd.env("RYUCAD_NO_DAEMON", "1");
        }
        cmd
    }

    fn run_in(&self, root: &Path, sub: &str, args: &[&str]) -> (i32, Value) {
        let mut cmd = Command::cargo_bin("ryucad").unwrap();
        // No repository above the test's folder is found (#1004).
        cmd.env("GIT_CEILING_DIRECTORIES", std::env::temp_dir());
        cmd.current_dir(root.join(sub))
            .args(args)
            .env("RYUCAD_RUNTIME_DIR", &self.run)
            .env("RYUCAD_IDLE_TIMEOUT", "60")
            // Annotations' IDs and times alike both ways.
            .env("RYUCAD_ID_SEED", "cli")
            .env("RYUCAD_NOW", "2026-11-05T14:02:11Z")
            .env("RYUCAD_CONFIG_DIR", self.run.with_file_name("config"))
            // The agent skills folder too: doctor reads it.
            .env("CLAUDE_CONFIG_DIR", self.run.with_file_name("claude"))
            // Each project its own disk cache, as two machines would have.
            .env("RYUCAD_CACHE_DIR", root.with_extension("cache"));
        if root == self.direct {
            cmd.env("RYUCAD_NO_DAEMON", "1");
        }
        let out = cmd.output().unwrap();
        let text = String::from_utf8(out.stdout).unwrap();
        let mut json = serde_json::from_str(&text)
            .unwrap_or_else(|e| panic!("stdout is not JSON ({e}): {text}"));
        // Replace inside the parsed strings: on Windows the raw text has
        // escaped backslashes. The root may appear verbatim (`\\?\C:\…`) or
        // in the ordinary form.
        let root = root.to_str().unwrap();
        let plain = root.strip_prefix(r"\\?\").unwrap_or(root);
        replace_root(&mut json, &[root, plain]);
        (out.status.code().unwrap(), json)
    }

    /// Runs `args` from `sub` (relative to the project) both ways and
    /// returns the common answer.
    fn both_from(&self, sub: &str, args: &[&str]) -> (i32, Value) {
        let a = self.run_in(&self.direct, sub, args);
        let b = self.run_in(&self.daemon, sub, args);
        assert_eq!(a, b, "{args:?}: in process vs daemon");
        a
    }

    fn ok(&self, args: &[&str]) -> Value {
        self.ok_from("", args)
    }

    /// [`Pair::ok`] for an edit that leaves `feature` of `part` failing for
    /// `why`: the answer warns of it, and of nothing else (#2254).
    fn ok_failing(&self, args: &[&str], part: &str, feature: &str, why: &str) -> Value {
        let (code, v) = self.both_from("", args);
        assert_eq!((code, &v["ok"]), (0, &Value::Bool(true)), "{args:?}: {v}");
        let w = v["warnings"].as_array().unwrap();
        assert_eq!(w.len(), 1, "{args:?}: {v}");
        let text = w[0].as_str().unwrap();
        let says = format!("part {part}: feature {feature} fails after this edit: ");
        assert!(text.starts_with(&says) && text.contains(why), "{text}");
        v["result"].clone()
    }

    fn ok_from(&self, sub: &str, args: &[&str]) -> Value {
        let (code, v) = self.both_from(sub, args);
        assert_eq!((code, &v["ok"]), (0, &Value::Bool(true)), "{args:?}: {v}");
        assert_eq!(v["warnings"], serde_json::json!([]), "{args:?}");
        v["result"].clone()
    }

    fn fails(&self, args: &[&str], error: &str, exit: i32) -> Value {
        let (code, v) = self.both_from("", args);
        assert_eq!(v["ok"], false, "{args:?}: {v}");
        assert_eq!(
            (code, v["error"]["code"].as_str().unwrap()),
            (exit, error),
            "{args:?}: {v}"
        );
        v["error"].clone()
    }

    /// Writes a file into both projects, as an agent or git would.
    fn write(&self, rel: &str, contents: &str) {
        fs::write(self.direct.join(rel), contents).unwrap();
        fs::write(self.daemon.join(rel), contents).unwrap();
    }
}

impl Drop for Pair {
    fn drop(&mut self) {
        // A panic here while a failed test unwinds would abort the whole
        // binary and lose the failure's message.
        if std::thread::panicking() {
            return;
        }
        let _ = self.run_in(&self.daemon, "", &["daemon", "stop"]);
    }
}

/// What a stdio session wrote: each line as JSON, with the bytes it
/// announces.
fn frames(mut b: &[u8]) -> Vec<(Value, Vec<u8>)> {
    let mut v = Vec::new();
    while !b.is_empty() {
        let end = b.iter().position(|&c| c == b'\n').expect("a line break");
        let line: Value = serde_json::from_slice(&b[..end]).unwrap();
        let n = line
            .pointer("/result/binary/length")
            .and_then(Value::as_u64)
            .unwrap_or(0) as usize;
        v.push((line, b[end + 1..end + 1 + n].to_vec()));
        b = &b[end + 1 + n..];
    }
    v
}

impl Pair {
    /// `ryucad session --stdio` from `sub` of `root`, its stdin, stdout
    /// and stderr piped, in process for `direct`.
    fn session(&self, root: &Path, sub: &str) -> std::process::Child {
        let mut cmd = std::process::Command::new(assert_cmd::cargo::cargo_bin("ryucad"));
        // No repository above the test's folder is found (#1004).
        cmd.env("GIT_CEILING_DIRECTORIES", std::env::temp_dir());
        cmd.current_dir(root.join(sub))
            .args(["session", "--stdio"])
            .env("RYUCAD_RUNTIME_DIR", &self.run)
            .env("RYUCAD_IDLE_TIMEOUT", "60")
            .env("RYUCAD_ID_SEED", "cli")
            .env("RYUCAD_NOW", "2026-11-05T14:02:11Z")
            .env("RYUCAD_CONFIG_DIR", self.run.with_file_name("config"))
            // The agent skills folder too: doctor reads it.
            .env("CLAUDE_CONFIG_DIR", self.run.with_file_name("claude"))
            .env("RYUCAD_CACHE_DIR", root.with_extension("cache"))
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        if root == self.direct {
            cmd.env("RYUCAD_NO_DAEMON", "1");
        }
        cmd.spawn().unwrap()
    }

    /// A whole stdio session: `lines` in, then EOF. Its exit code and
    /// what it wrote, with the root replaced by `<root>`.
    fn script(&self, root: &Path, sub: &str, lines: &[&str]) -> (i32, Vec<(Value, Vec<u8>)>) {
        use std::io::Write;
        let mut child = self.session(root, sub);
        {
            let mut stdin = child.stdin.take().unwrap();
            for l in lines {
                writeln!(stdin, "{l}").unwrap();
            }
        }
        let out = child.wait_with_output().unwrap();
        let mut got = frames(&out.stdout);
        let r = root.to_str().unwrap();
        let plain = r.strip_prefix(r"\\?\").unwrap_or(r);
        for (v, _) in &mut got {
            replace_root(v, &[r, plain]);
        }
        (out.status.code().unwrap(), got)
    }
}

#[test]
fn version_reports_every_component() {
    let p = Pair::new();
    let r = p.ok(&["version"]);
    assert_eq!(r["ryucad"], env!("CARGO_PKG_VERSION"));
    assert_eq!(r["ryukei"], env!("CARGO_PKG_VERSION"));
    assert_eq!(r["protocol"], 5);
    assert!(r["target"].as_str().unwrap().contains('-'));
    assert!(!r["commit"].as_str().unwrap().is_empty());
    assert_eq!(
        r["skills"]["count"],
        ryucad::skills::shipped().skills().len()
    );
    assert_eq!(r["skills"]["hash"], ryucad::skills::HASH);
}

#[test]
fn an_agent_session() {
    let p = Pair::new();
    assert_eq!(p.ok(&["init", "--unit", "mm"])["root"], "<root>");
    p.ok(&["part", "create", "bracket"]);
    let r = p.ok(&[
        "feature", "add", "bracket", "box", "--id", "plate", "--param", "x=100", "--param", "y=60",
        "--param", "z=5",
    ]);
    let rev = r["revision"].as_str().unwrap().to_owned();
    p.ok(&[
        "feature",
        "add",
        "bracket",
        "cylinder",
        "--param",
        "radius=12.5",
        "--param",
        "height=2 in",
        "--origin",
        "50,30,5mm",
        "--expect",
        &rev,
    ]);
    // From a subfolder, the project is found above.
    let list = p.ok_from("parts/bracket", &["feature", "list", "bracket"]);
    assert_eq!(list["features"][1]["id"], "cylinder-1");
    let r = p.ok(&["rebuild"]);
    assert_eq!(r["parts"][0]["failed"], 0);
    let inspect = p.ok(&["inspect", "bracket", "plate"]);
    let face = inspect["bodies"][0]["faces"][0]["name"]
        .as_str()
        .unwrap()
        .to_owned();
    // Editing keeps names.
    p.ok(&["feature", "edit", "bracket", "plate", "--param", "x=120"]);
    let again = p.ok(&["inspect", "bracket", "plate", "--entity", &face]);
    assert_eq!(again["kind"], "face");
    p.ok(&["feature", "move", "bracket", "cylinder-1", "--first"]);
    p.ok(&["feature", "delete", "bracket", "plate"]);
    assert_eq!(p.ok(&["check-format"])["clean"], true);
    let shown = p.ok(&["feature", "show", "bracket", "cylinder-1"]);
    assert_eq!(
        shown["params"]["height"],
        serde_json::json!({"value": "2 in", "m": 0.0508})
    );
    assert_eq!(shown["placement"]["origin"][2]["value"], "5 mm");
    assert_eq!(p.ok(&["part", "list"])["parts"][0]["features"], 1);
}

#[test]
fn a_centred_box_takes_one_command() {
    // #1641: a primitive placed by its centre, not only its corner.
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "p"]);
    p.ok(&[
        "feature",
        "add",
        "p",
        "box",
        "--id",
        "b",
        "--param",
        "x=10",
        "--param",
        "y=20",
        "--param",
        "z=4",
        "--align",
        "center,center,min",
    ]);
    let v = p.ok(&["inspect", "p", "b"]);
    assert_eq!(
        v["bodies"][0]["bounds"]["min_value"], "(-5 mm, -10 mm, 0 mm)",
        "{v}"
    );
    let file = || fs::read_to_string(p.direct.join("parts/p/features/b.json")).unwrap();
    assert!(file().contains("\"align\""), "{}", file());
    let shown = p.ok(&["feature", "show", "p", "b"]);
    assert_eq!(
        shown["align"],
        json!(["center", "center", "min"]),
        "{shown}"
    );
    // Edited back to the box's own corner: the field goes.
    p.ok(&["feature", "edit", "p", "b", "--align", "min,min,min"]);
    assert!(!file().contains("\"align\""), "{}", file());
    let v = p.ok(&["inspect", "p", "b"]);
    assert_eq!(
        v["bodies"][0]["bounds"]["min_value"], "(0 mm, 0 mm, 0 mm)",
        "{v}"
    );
    // A bad word names the field; a sketch takes no align.
    let e = p.fails(
        &[
            "feature",
            "add",
            "p",
            "box",
            "--id",
            "c",
            "--param",
            "x=1",
            "--param",
            "y=1",
            "--param",
            "z=1",
            "--align",
            "centre,min,min",
        ],
        "invalid_document",
        1,
    );
    assert_eq!(e["details"]["pointer"], "/align", "{e}");
    let e = p.fails(
        &[
            "feature",
            "add",
            "p",
            "sketch",
            "--id",
            "s",
            "--align",
            "min,min,min",
        ],
        "invalid_param",
        1,
    );
    assert!(e["message"].as_str().unwrap().contains("align"), "{e}");
}

/// Relative paths mean the folder the command runs as: `-C`'s, as
/// worktree revisions already did (#447), whichever process writes
/// the file (design 603, 31.A).
#[test]
fn relative_paths_mean_dash_cs_folder() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "p"]);
    p.ok(&[
        "feature", "add", "p", "box", "--id", "plate", "--param", "x=10", "--param", "y=20",
        "--param", "z=5",
    ]);
    fs::create_dir(p.direct.join("out")).unwrap();
    fs::create_dir(p.daemon.join("out")).unwrap();
    p.ok(&["-C", "out", "export", "p", "--out", "p.stl"]);
    for root in [&p.direct, &p.daemon] {
        assert!(root.join("out/p.stl").is_file(), "{}", root.display());
        assert!(!root.join("p.stl").exists(), "{}", root.display());
    }
}

/// #810: a script's one session answers every line in order, the same
/// both ways: a refusal per bad line, bytes after the answer that
/// announces them, a long request with its own token (design 603, 31.A).
#[test]
fn stdio_session() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    let lines = [
        r#"{"jsonrpc":"2.0","id":1,"method":"part.create","params":{"part":"p"}}"#,
        r#"{"jsonrpc":"2.0","id":2,"method":"feature.add","params":{"part":"p","type":"box","id":"plate","params":{"x":"10","y":"20","z":"5"}}}"#,
        "{nope",
        r#"{"jsonrpc":"2.0","id":"m","method":"mesh.get","params":{"part":"p","transfer":"binary"}}"#,
        r#"{"jsonrpc":"2.0","id":3,"method":"no.such"}"#,
        r#"{"jsonrpc":"2.0","id":4,"method":"rebuild","params":{"token":"mine"}}"#,
        r#"{"jsonrpc":"2.0","id":5,"method":"part.list"}"#,
    ];
    let (a_code, a) = p.script(&p.direct, "", &lines);
    let (b_code, b) = p.script(&p.daemon, "", &lines);
    assert_eq!((a_code, b_code), (0, 0));
    assert_eq!(a, b, "in process vs daemon");
    let ids: Vec<Value> = a.iter().map(|(v, _)| v["id"].clone()).collect();
    assert_eq!(
        ids,
        [
            json!(1),
            json!(2),
            Value::Null,
            json!("m"),
            json!(3),
            json!(4),
            json!(5)
        ]
    );
    assert_eq!(a[2].0["error"]["data"]["code"], "invalid_json");
    let n = a[3].0["result"]["binary"]["length"].as_u64().unwrap();
    assert!(n > 0 && a[3].1.len() as u64 == n);
    assert_eq!(a[4].0["error"]["data"]["code"], "usage");
    assert_eq!(a[5].0["result"]["parts"][0]["failed"], 0, "{}", a[5].0);
    assert_eq!(a[6].0["result"]["parts"][0]["part"], "p");
}

/// Through the daemon a session is one participant whose writes undo,
/// renamed by its own hello, and relative paths mean the script's folder,
/// not the daemon's.
#[test]
fn stdio_session_through_the_daemon() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "p"]);
    p.ok(&[
        "feature", "add", "p", "box", "--id", "plate", "--param", "x=10", "--param", "y=20",
        "--param", "z=5",
    ]);
    fs::create_dir(p.daemon.join("out")).unwrap();
    let (code, got) = p.script(
        &p.daemon,
        "out",
        &[
            r#"{"jsonrpc":"2.0","id":1,"method":"export","params":{"part":"p","out":"p.stl"}}"#,
            r#"{"jsonrpc":"2.0","id":2,"method":"session.hello","params":{"kind":"agent","name":"builder"}}"#,
            r#"{"jsonrpc":"2.0","id":3,"method":"feature.show","params":{"part":"p","id":"plate"}}"#,
            r#"{"jsonrpc":"2.0","id":4,"method":"feature.edit","params":{"part":"p","id":"plate","params":{"x":"12"}}}"#,
            r#"{"jsonrpc":"2.0","id":5,"method":"undo"}"#,
            r#"{"jsonrpc":"2.0","id":6,"method":"feature.show","params":{"part":"p","id":"plate"}}"#,
        ],
    );
    assert_eq!(code, 0);
    for (v, _) in &got {
        assert!(v.get("result").is_some(), "{v}");
    }
    assert!(p.daemon.join("out/p.stl").is_file());
    assert!(!p.daemon.join("p.stl").exists());
    // builder's own edit, undone by builder.
    assert_eq!(got[2].0["result"], got[5].0["result"]);
}

/// `ryucad batch` (design 603, plan 31.B): a file of ops, both ways, as
/// one change; a bare array, --dry-run; a refusal names its op and writes
/// nothing; through the daemon one `undo` takes the batch back; `-` reads
/// stdin.
#[test]
fn batch_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.write(
        "make.json",
        r#"{"ops": [
            {"method": "part.create", "params": {"part": "p"}},
            {"method": "feature.add", "params": {"part": "p", "type": "box", "id": "plate",
                                                 "params": {"x": "10", "y": "20", "z": "5"}}},
            {"method": "materials.set", "params": {"name": "steel", "density": "7850 kg/m^3"}}
        ]}"#,
    );
    let v = p.ok(&["batch", "make.json"]);
    assert_eq!(v["parts"]["p"]["status"], "created", "{v}");
    assert_eq!(v["ops"].as_array().unwrap().len(), 3);
    assert_eq!(v["ops"][1]["method"], "feature.add");
    assert_eq!(v["rebuild"]["parts"][0]["part"], "p");
    assert_eq!(v["rebuild"]["failed"], 0);
    let x = |p: &Pair, root: &Path| {
        p.run_in(root, "", &["feature", "show", "p", "plate"]).1["result"]["params"]["x"]["value"]
            .clone()
    };
    // A bare array of ops, run dry: answered, nothing written.
    p.write(
        "edit.json",
        r#"[{"method": "feature.edit", "params": {"part": "p", "id": "plate", "params": {"x": "12"}}}]"#,
    );
    let dry = p.ok(&["batch", "edit.json", "--dry-run"]);
    assert_eq!(dry["dry_run"], true, "{dry}");
    assert_eq!(dry["parts"]["p"]["status"], "updated");
    assert_eq!(x(&p, &p.direct), "10 mm");
    // A refusal names its op and writes nothing.
    p.write(
        "bad.json",
        r#"[{"method": "feature.edit", "params": {"part": "p", "id": "plate", "params": {"x": "12"}}},
            {"method": "feature.edit", "params": {"part": "p", "id": "nope", "params": {}}}]"#,
    );
    let e = p.fails(&["batch", "bad.json"], "not_found", 1);
    assert_eq!(e["details"]["op"], 1, "{e}");
    assert_eq!(x(&p, &p.direct), "10 mm");
    p.write("undo.json", r#"[{"method": "undo"}]"#);
    let e = p.fails(&["batch", "undo.json"], "invalid_param", 1);
    assert_eq!(e["details"]["pointer"], "/ops/0/method");
    p.write("junk.json", "{nope");
    p.fails(&["batch", "junk.json"], "usage", 2);
    // Written, then undone in one step through the daemon.
    p.ok(&["batch", "edit.json"]);
    assert_eq!(x(&p, &p.daemon), "12 mm");
    let (code, u) = p.run_in(&p.daemon, "", &["undo"]);
    assert_eq!(code, 0, "{u}");
    assert_eq!(x(&p, &p.daemon), "10 mm");
    // `-` reads the batch from stdin (in process: the two differ from here).
    let out = Command::cargo_bin("ryucad")
        .unwrap()
        .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
        .current_dir(&p.direct)
        .args(["batch", "-", "--no-rebuild"])
        .env("RYUCAD_NO_DAEMON", "1")
        .env("RYUCAD_RUNTIME_DIR", &p.run)
        .env("RYUCAD_CONFIG_DIR", p.run.with_file_name("config"))
        .env("RYUCAD_CACHE_DIR", p.direct.with_extension("cache"))
        .write_stdin(
            r#"[{"method": "feature.edit", "params": {"part": "p", "id": "plate", "params": {"x": "11"}}}]"#,
        )
        .output()
        .unwrap();
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["result"]["parts"]["p"]["status"], "updated", "{v}");
    assert!(v["result"].get("rebuild").is_none());
    assert_eq!(x(&p, &p.direct), "11 mm");
}

/// A batch through a stdio session, both ways: one line, one answer; a
/// second run of the same edit writes nothing.
#[test]
fn batch_through_a_stdio_session() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    let lines = [
        r#"{"jsonrpc":"2.0","id":1,"method":"batch","params":{"ops":[{"method":"part.create","params":{"part":"p"}},{"method":"feature.add","params":{"part":"p","type":"box","id":"plate","params":{"x":"10","y":"20","z":"5"}}}]}}"#,
        r#"{"jsonrpc":"2.0","id":2,"method":"batch","params":{"ops":[{"method":"feature.edit","params":{"part":"p","id":"plate","params":{"x":"10"}}}],"rebuild":false}}"#,
    ];
    let (a_code, a) = p.script(&p.direct, "", &lines);
    let (b_code, b) = p.script(&p.daemon, "", &lines);
    assert_eq!((a_code, b_code), (0, 0));
    assert_eq!(a, b, "in process vs daemon");
    assert_eq!(
        a[0].0["result"]["parts"]["p"]["status"], "created",
        "{}",
        a[0].0
    );
    assert_eq!(
        a[1].0["result"]["parts"]["p"]["status"], "unchanged",
        "{}",
        a[1].0
    );
    assert_eq!(a[1].0["result"]["written"], 0);
}

/// A daemon that stops between requests is started again for the next
/// (decision 3).
#[test]
fn stdio_session_outlives_its_daemon() {
    use std::io::{BufRead, BufReader, Write};
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    let mut child = p.session(&p.daemon, "");
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let mut ask = |line: &str| -> Value {
        writeln!(stdin, "{line}").unwrap();
        let mut answer = String::new();
        stdout.read_line(&mut answer).unwrap();
        serde_json::from_str(&answer).unwrap()
    };
    let list = r#"{"jsonrpc":"2.0","id":1,"method":"part.list"}"#;
    assert!(ask(list).get("result").is_some());
    let (_, stopped) = p.run_in(&p.daemon, "", &["daemon", "stop"]);
    assert_eq!(stopped["result"]["stopped"], true, "{stopped}");
    // The session saw it go, or finds out by sending: either way it answers.
    let next = ask(list);
    assert!(
        next.get("result").is_some() || next["error"]["data"]["code"] == "daemon",
        "{next}"
    );
    assert!(ask(list).get("result").is_some());
    drop(ask);
    drop(stdin);
    assert!(child.wait().unwrap().success());
}

/// Ctrl+C with nothing running ends the session at once, with a shell's
/// code for an interrupt.
#[cfg(unix)]
#[test]
fn stdio_session_ends_on_ctrl_c() {
    use std::io::{BufRead, BufReader, Write};
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    let mut child = p.session(&p.daemon, "");
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    writeln!(stdin, r#"{{"jsonrpc":"2.0","id":1,"method":"part.list"}}"#).unwrap();
    let mut answer = String::new();
    stdout.read_line(&mut answer).unwrap();
    let kill = std::process::Command::new("kill")
        .args(["-INT", &child.id().to_string()])
        .status()
        .unwrap();
    assert!(kill.success());
    assert_eq!(child.wait().unwrap().code(), Some(130));
}

/// Outside a project a session says why in one refusal and exits as the
/// CLI would.
#[test]
fn stdio_session_outside_a_project() {
    let p = Pair::new();
    let (code, got) = p.script(&p.direct, "", &[]);
    assert_eq!(code, 3);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].0["id"], Value::Null);
    assert_eq!(got[0].0["error"]["data"]["code"], "project_not_found");
}

#[test]
fn parameters_drive_features() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "p"]);
    let r = p.ok(&["param", "set", "p", "wall=3mm", "n=4"]);
    assert_eq!(r["parameters"][1]["value"], "3 mm");
    let rev = r["revision"].as_str().unwrap().to_owned();
    p.ok(&[
        "feature",
        "add",
        "p",
        "box",
        "--id",
        "b",
        "--param",
        "x=wall*n",
        "--param",
        "y=10",
        "--param",
        "z=wall",
        "--origin",
        "max(wall, 1 mm),0,-wall",
        "--expect",
        &rev,
    ]);
    let shown = p.ok(&["feature", "show", "p", "b"]);
    assert_eq!(
        shown["params"]["x"],
        serde_json::json!({"value": "wall * n", "m": 0.012, "expr": true})
    );
    assert_eq!(shown["placement"]["origin"][0]["value"], "max(wall, 1 mm)");
    let before = p.ok(&["rebuild"])["parts"][0]["hash"].clone();
    p.ok(&["param", "set", "p", "wall=4 mm"]);
    let after = p.ok(&["rebuild"]);
    assert_ne!(after["parts"][0]["hash"], before);
    assert_eq!(
        p.ok(&["feature", "show", "p", "b"])["params"]["x"]["m"],
        0.016
    );
    let list = p.ok(&["param", "list", "p"]);
    assert_eq!(
        list["parameters"][1]["used_by"]["features"],
        serde_json::json!(["b"])
    );
    assert_eq!(p.ok(&["check-format"])["clean"], true);
    p.fails(&["param", "set", "p", "wall=1 deg"], "unit_mismatch", 1);
    p.fails(&["param", "set", "p", "wall=wall"], "parameter_cycle", 1);
    p.fails(
        &["feature", "edit", "p", "b", "--param", "y=gap"],
        "unknown_parameter",
        1,
    );
    p.fails(&["param", "set", "p"], "usage", 2);
    p.fails(&["param", "delete", "p", "wall"], "has_dependents", 1);
    let r = p.ok(&["param", "rename", "p", "wall", "skin"]);
    assert_eq!(r["parameters"][1]["name"], "skin");
    let shown = p.ok(&["feature", "show", "p", "b"]);
    assert_eq!(shown["params"]["x"]["value"], "skin * n");
    p.ok(&["feature", "delete", "p", "b"]);
    p.ok(&["param", "delete", "p", "skin"]);
    p.ok(&["param", "delete", "p", "n"]);
    assert_eq!(
        p.ok(&["param", "list", "p"])["parameters"],
        serde_json::json!([])
    );
}

#[test]
fn project_parameters_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    let r = p.ok(&["param", "set", "--project", "wall=3mm", "gap=wall/2"]);
    assert_eq!(r["scope"], "project", "{r}");
    let rev = r["project_revision"].as_str().unwrap().to_owned();
    for part in ["p", "q"] {
        p.ok(&["part", "create", part]);
    }
    p.ok(&[
        "feature",
        "add",
        "p",
        "sphere",
        "--id",
        "ball",
        "--param",
        "radius=wall",
    ]);
    p.ok(&[
        "feature",
        "add",
        "q",
        "sphere",
        "--id",
        "ball",
        "--param",
        "radius=gap*2",
    ]);
    let list = p.ok(&["param", "list", "--project"]);
    assert_eq!(
        list["parameters"][1]["used_by"],
        serde_json::json!({"parts": ["p", "q"], "parameters": ["gap"]})
    );
    assert_eq!(
        p.ok(&["param", "list", "q"])["project_parameters"],
        serde_json::json!(["gap", "wall"])
    );
    p.ok(&["param", "set", "--project", "wall=4mm", "--expect", &rev]);
    p.fails(
        &["param", "set", "--project", "wall=5mm", "--expect", &rev],
        "conflict",
        1,
    );
    assert_eq!(
        p.ok(&["feature", "show", "q", "ball"])["params"]["radius"]["m"],
        0.004
    );
    p.fails(&["param", "set", "p", "wall=1mm"], "parameter_shadows", 1);
    p.fails(
        &["param", "delete", "--project", "gap"],
        "has_dependents",
        1,
    );
    p.fails(&["param", "list"], "usage", 2);
    let r = p.ok(&["param", "rename", "--project", "wall", "skin"]);
    assert_eq!(r["parameters"][1]["name"], "skin");
    assert_eq!(
        p.ok(&["feature", "show", "p", "ball"])["params"]["radius"]["value"],
        "skin"
    );
    p.ok(&["param", "set", "--project", "spare=1"]);
    p.ok(&["param", "delete", "--project", "spare"]);
    assert_eq!(p.ok(&["check"])["passed"], true);
}

#[test]
fn equations_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["param", "set", "--project", "wall=4mm"]);
    p.ok(&["part", "create", "p"]);
    p.ok(&["param", "set", "p", "r=wall/2"]);
    p.ok(&[
        "feature", "add", "p", "box", "--id", "b", "--param", "x=wall*3", "--param", "y=10",
        "--param", "z=r",
    ]);
    let v = p.ok(&["equations", "p"]);
    let rows: Vec<(&str, &str)> = v["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["what"].as_str().unwrap(), r["text"].as_str().unwrap()))
        .collect();
    assert_eq!(
        rows,
        [
            ("parameter", "4 mm"),
            ("parameter", "wall / 2"),
            ("field", "wall * 3"),
            ("field", "r")
        ]
    );
    let rev = v["revisions"]["parts"]["p"].as_str().unwrap().to_owned();
    let r = p.ok(&[
        "feature",
        "edit",
        "p",
        "b",
        "--expr",
        "/params/x=wall * 2",
        "--expect",
        &rev,
    ]);
    assert_eq!(r["feature"]["params"]["x"]["m"], 0.008, "{r}");
    p.fails(
        &["feature", "edit", "p", "b", "--expr", "/params/nope=1 mm"],
        "invalid_param",
        1,
    );
    // With --all, the plain sizes and the placement too.
    let all = p.ok(&["equations", "--all"]);
    assert_eq!(all["rows"].as_array().unwrap().len(), 8);
}

#[test]
fn text_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "p"]);
    p.ok(&["feature", "add", "p", "sketch", "--id", "s"]);
    p.write(
        "ops.json",
        r#"[{"op": "add", "type": "text", "text": "RYU", "height": "5 mm", "at": [10, 10],
             "align": "center"}]"#,
    );
    let r = p.ok(&["sketch", "edit", "p", "s", "@ops.json"]);
    assert_eq!(r["added"], json!(["p1", "t1"]), "{r}");
    let g = p.ok(&["sketch", "get", "p", "s"]);
    let b = &g["entities"]["t1"]["bounds"]["sketch"];
    // Centred on x = 10 mm, sitting on the baseline at y = 10 mm.
    let (x0, x1) = (b[0][0].as_f64().unwrap(), b[1][0].as_f64().unwrap());
    assert!(x0 < 0.01 && 0.01 < x1, "{g}");
    assert!((b[0][1].as_f64().unwrap() - 0.01).abs() < 1e-4, "{g}");
    assert_eq!(g["entities"]["t1"]["height"], 0.005);
    // Drawn as a closed polyline a contour (R two, Y and U one each), in
    // the model's frame; finer at a finer quality. No single polyline.
    let contours = |q: &str| -> Vec<Vec<Value>> {
        let g = p.ok(&["sketch", "get", "p", "s", "--quality", q]);
        assert!(g["entities"]["t1"].get("polyline").is_none(), "{g}");
        serde_json::from_value(g["entities"]["t1"]["polylines"].clone()).unwrap()
    };
    let normal = contours("normal");
    assert_eq!(normal.len(), 4);
    for c in &normal {
        assert_eq!(c.first(), c.last());
        assert!(c.iter().all(|q| q[2] == 0.0), "{c:?}");
    }
    let points = |cs: &[Vec<Value>]| cs.iter().map(Vec::len).sum::<usize>();
    assert!(points(&contours("coarse")) < points(&normal));
    // A font that isn't there is refused by its code.
    p.write(
        "bad.json",
        r#"[{"op": "set", "id": "t1", "font": "fonts/none.ttf"}]"#,
    );
    let e = p.fails(
        &["sketch", "edit", "p", "s", "@bad.json"],
        "font_missing",
        1,
    );
    assert!(
        e["details"]["bundled"].as_array().unwrap().len() >= 2,
        "{e}"
    );
    // A character the font lacks, added or set: refused by its code, its
    // details as declared (a debug build checks them as it answers).
    for (name, op) in [
        (
            "add.json",
            r#"[{"op": "add", "type": "text", "text": "☃", "height": "3 mm", "at": [5, 5]}]"#,
        ),
        ("set.json", r#"[{"op": "set", "id": "t1", "text": "R☃"}]"#),
    ] {
        p.write(name, op);
        let e = p.fails(
            &["sketch", "edit", "p", "s", &format!("@{name}")],
            "glyph_missing",
            1,
        );
        assert_eq!(e["details"]["chars"], json!(["\u{2603}"]), "{e}");
    }
}

#[test]
fn sketches_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "p"]);
    p.ok(&["param", "set", "p", "width=20 mm"]);
    let r = p.ok(&[
        "feature", "add", "p", "sketch", "--id", "s", "--plane", "zx",
    ]);
    assert_eq!(r["feature"]["plane"], "zx");
    let ops = r#"[
        {"op": "add", "type": "point", "at": [0, 0]},
        {"op": "add", "type": "point", "at": [19, 1]},
        {"op": "add", "type": "point", "at": [21, 9]},
        {"op": "add", "type": "point", "at": [1, 11]},
        {"op": "add", "type": "line", "start": "p1", "end": "p2"},
        {"op": "add", "type": "line", "start": "p2", "end": "p3"},
        {"op": "add", "type": "line", "start": "p3", "end": "p4"},
        {"op": "add", "type": "line", "start": "p4", "end": "p1"},
        {"op": "add", "type": "horizontal", "a": "l1"},
        {"op": "add", "type": "horizontal", "a": "l3"},
        {"op": "add", "type": "vertical", "a": "l2"},
        {"op": "add", "type": "vertical", "a": "l4"},
        {"op": "add", "type": "fix", "a": "p1"},
        {"op": "add", "type": "length", "a": "l1", "value": "width"}
    ]"#;
    p.write("ops.json", ops);
    let r = p.ok(&["sketch", "edit", "p", "s", "@ops.json"]);
    assert_eq!(r["report"]["state"], "under");
    assert_eq!(r["report"]["dof"], 1);
    let r = p.ok(&[
        "sketch",
        "edit",
        "p",
        "s",
        r#"[{"op": "add", "type": "distance", "a": "p1", "b": "l3", "value": "width / 2"}]"#,
    ]);
    assert_eq!(r["added"], serde_json::json!(["d2"]));
    assert_eq!(r["report"]["state"], "well");
    let g = p.ok(&["sketch", "get", "p", "s"]);
    assert_eq!(g["entities"]["p3"]["state"], "well");
    assert_eq!(g["constraints"]["d2"]["value"]["value"], "width / 2");
    // A proposal, solved but not written.
    let dry = p.ok(&[
        "sketch",
        "solve",
        "p",
        "s",
        r#"[{"op": "set", "id": "d2", "value": "width"}]"#,
    ]);
    assert_eq!(dry["changed"], true);
    assert_eq!(p.ok(&["sketch", "solve", "p", "s"])["changed"], false);
    let r = p.ok(&["rebuild", "p"]);
    assert_eq!(r["parts"][0]["features"][0]["sketch"]["state"], "well");
    // The parameter moves the sketch, written in the same change.
    let r = p.ok(&["param", "set", "p", "width=30 mm"]);
    assert_eq!(r["sketches"][0]["ok"], true);
    assert_eq!(p.ok(&["check-format"])["clean"], true);
    // Refused edits, by code.
    p.fails(
        &[
            "sketch",
            "edit",
            "p",
            "s",
            r#"[{"op": "add", "type": "parallel", "a": "l1", "b": "l3"}]"#,
        ],
        "sketch_overconstrained",
        1,
    );
    p.fails(
        &[
            "sketch",
            "edit",
            "p",
            "s",
            r#"[{"op": "add", "type": "length", "a": "l2", "value": "1 m"}]"#,
        ],
        "sketch_unsolved",
        1,
    );
    p.fails(&["sketch", "edit", "p", "s", "[nope"], "usage", 2);
    // Stale from outside: a warning in the envelope, and a repair.
    p.write(
        "parts/p/parameters.json",
        "{\n  \"format\": 1,\n  \"kind\": \"ryucad.parameters\",\n  \"parameters\": {\n    \"width\": \"25 mm\"\n  }\n}\n",
    );
    let (code, v) = p.both_from("", &["rebuild", "p"]);
    assert_eq!((code, &v["ok"]), (0, &serde_json::json!(true)), "{v}");
    assert_eq!(v["warnings"].as_array().unwrap().len(), 1);
    assert!(v["warnings"][0].as_str().unwrap().contains("sketch s"));
    let d = p.ok(&["doctor"]);
    let issue = &d["issues"][0];
    assert_eq!(issue["code"], "sketch_stale");
    let id = issue["repairs"][0]["id"].as_str().unwrap().to_owned();
    p.ok(&["doctor", "--repair", &id]);
    assert_eq!(p.ok(&["doctor"])["healthy"], true);
}

/// Picking by geometry from the CLI (#1636): `inspect --edges` and
/// `--faces`, and `query:` where a reference is taken, written as names.
#[test]
fn queries_pick_edges_and_faces_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "housing"]);
    p.ok(&[
        "feature",
        "add",
        "housing",
        "box",
        "--id",
        "flange",
        "--param",
        "x=80",
        "--param",
        "y=80",
        "--param",
        "z=10",
        "--origin=-40,-40,0",
    ]);
    p.ok(&[
        "feature",
        "add",
        "housing",
        "cylinder",
        "--id",
        "boss",
        "--radius",
        "25",
        "--param",
        "height=30",
        "--origin",
        "0,0,10",
        "--operation",
        "join",
        "--target",
        "flange",
    ]);
    let v = p.ok(&[
        "inspect",
        "housing",
        "--edges",
        "type=circle radius=25mm z=10mm",
    ]);
    assert_eq!(v["count"], 1, "{v}");
    let root = v["matches"][0]["reference"].as_str().unwrap().to_owned();
    assert_eq!(v["matches"][0]["centre_value"], "(0 mm, 0 mm, 10 mm)");
    let v = p.ok(&[
        "inspect",
        "housing",
        "--faces",
        "type=plane normal=+z z=max",
    ]);
    assert_eq!(v["count"], 1, "{v}");
    let f = p.ok(&[
        "feature",
        "add",
        "housing",
        "fillet",
        "--id",
        "root",
        "--radius",
        "3",
        "--edge",
        "query:type=circle radius=25mm z=10mm",
    ]);
    assert_eq!(
        f["feature"]["groups"][0]["edges"],
        serde_json::json!([root])
    );
    // One face where two match: refused with both, never guessed.
    let e = p.fails(
        &[
            "feature",
            "add",
            "housing",
            "sketch",
            "--face",
            "query:type=plane normal=+z",
        ],
        "reference_query_ambiguous",
        1,
    );
    assert_eq!(e["details"]["matches"].as_array().unwrap().len(), 2);
    p.fails(
        &["inspect", "housing", "--edges", "colour=red"],
        "query_invalid",
        1,
    );
    // `one` refuses a tie even where a list is taken (ryucad 54.A).
    let e = p.fails(
        &[
            "feature",
            "add",
            "housing",
            "fillet",
            "--radius",
            "2",
            "--edge",
            "query:parallel=z feature=flange one",
        ],
        "reference_query_ambiguous",
        1,
    );
    assert_eq!(e["details"]["matches"].as_array().unwrap().len(), 4);
    // Edited to a query: written as the names it matches.
    let e = p.ok(&[
        "feature",
        "edit",
        "housing",
        "root",
        "--edge",
        "query:type=circle radius=25mm z=max",
    ]);
    assert_eq!(
        e["feature"]["groups"][0]["edges"].as_array().unwrap().len(),
        1,
        "{e}"
    );
    // A sketch on the flange's +x side, at its centre (ryucad 54.B), not
    // the part origin projected, (40, 0, 0) mm.
    p.ok(&[
        "feature",
        "add",
        "housing",
        "sketch",
        "--id",
        "under",
        "--face",
        "query:type=plane normal=+x one",
        "--face-origin",
        "centre",
    ]);
    let g = p.ok(&["sketch", "get", "housing", "under"]);
    let o = &g["frame"]["origin"];
    for (k, want) in [0.04, 0.0, 0.005].into_iter().enumerate() {
        assert!((o[k].as_f64().unwrap() - want).abs() < 1e-12, "{g}");
    }
    let show = p.ok(&["feature", "show", "housing", "under"]);
    assert_eq!(show["origin"], "centre", "{show}");
}

#[test]
fn sketches_are_drawn_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "p"]);
    p.ok(&["feature", "add", "p", "sketch", "--id", "s"]);
    let ops = r#"[
        {"op": "add", "type": "point", "at": [0, 0]},
        {"op": "add", "type": "point", "at": [20, 0]},
        {"op": "add", "type": "point", "at": [10, 8]},
        {"op": "add", "type": "line", "start": "p1", "end": "p2"},
        {"op": "add", "type": "circle", "center": "p3", "r": 4},
        {"op": "add", "type": "length", "a": "l1", "value": "20 mm"},
        {"op": "add", "type": "radius", "a": "ci1", "value": "4 mm"}
    ]"#;
    p.ok(&["sketch", "edit", "p", "s", ops]);
    // Curves as polylines, finer or coarser, and dimensions' labels.
    let pieces = |q: &str| {
        let g = p.ok(&["sketch", "get", "p", "s", "--quality", q]);
        assert_eq!(g["quality"], q);
        g["entities"]["ci1"]["polyline"].as_array().unwrap().len()
    };
    assert!(pieces("coarse") < pieces("normal") && pieces("normal") < pieces("fine"));
    let g = p.ok(&["sketch", "get", "p", "s"]);
    assert_eq!(g["entities"]["l1"]["polyline"].as_array().unwrap().len(), 2);
    assert_eq!(g["constraints"]["d1"]["label"]["text"], "20 mm");
    // `sketch show` is `sketch get` (#1945), flags and all, and its help
    // says so.
    assert_eq!(p.ok(&["sketch", "show", "p", "s"]), g);
    assert_eq!(
        p.ok(&["sketch", "show", "p", "s", "--quality", "fine"]),
        p.ok(&["sketch", "get", "p", "s", "--quality", "fine"])
    );
    let help = std::process::Command::new(env!("CARGO_BIN_EXE_ryucad"))
        .args(["sketch", "--help"])
        .output()
        .unwrap();
    let help = String::from_utf8(help.stdout).unwrap();
    assert!(help.contains("[alias: show]"), "{help}");
    p.fails(
        &["sketch", "get", "p", "s", "--quality", "best"],
        "invalid_param",
        1,
    );
    // Renders draw sketches unless told not to, the same both ways.
    for (file, extra) in [("with.png", None), ("without.png", Some("--no-sketches"))] {
        let mut args = vec!["render", "--out", file, "--size", "120x90", "--view", "top"];
        args.extend(extra);
        p.ok(&args);
    }
    let with = pixels(&p.direct.join("with.png"));
    assert_eq!(with, pixels(&p.daemon.join("with.png")));
    let without = pixels(&p.direct.join("without.png"));
    assert_eq!(without, pixels(&p.daemon.join("without.png")));
    assert_ne!(with, without);
    // Without sketches, only the axis triad is off the background.
    let bg = [245, 246, 248];
    let drawn = |img: &(u32, u32, Vec<u8>)| img.2.chunks(4).filter(|c| c[..3] != bg).count();
    assert!(drawn(&with) > drawn(&without) + 100);
}

#[test]
fn sketches_become_bodies_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "p"]);
    p.ok(&["feature", "add", "p", "sketch", "--id", "s"]);
    p.ok(&[
        "sketch",
        "edit",
        "p",
        "s",
        r#"[{"op": "add", "type": "point", "at": [10, 0]},
            {"op": "add", "type": "point", "at": [20, 0]},
            {"op": "add", "type": "point", "at": [20, 8]},
            {"op": "add", "type": "point", "at": [10, 8]},
            {"op": "add", "type": "line", "start": "p1", "end": "p2"},
            {"op": "add", "type": "line", "start": "p2", "end": "p3"},
            {"op": "add", "type": "line", "start": "p3", "end": "p4"},
            {"op": "add", "type": "line", "start": "p4", "end": "p1"},
            {"op": "add", "type": "point", "at": [0, 0]},
            {"op": "add", "type": "point", "at": [0, 10]},
            {"op": "add", "type": "line", "start": "p5", "end": "p6", "construction": true}]"#,
    ]);
    let r = p.ok(&[
        "feature", "add", "p", "extrude", "--id", "e", "--sketch", "s", "--length", "3",
    ]);
    assert_eq!(r["feature"]["extent"]["type"], "blind");
    p.ok(&[
        "feature",
        "add",
        "p",
        "revolve",
        "--id",
        "r",
        "--sketch",
        "s",
        "--axis",
        "l5",
        "--angle",
        "90",
        "--symmetric",
    ]);
    let r = p.ok(&["rebuild", "p"]);
    let features = r["parts"][0]["features"].as_array().unwrap();
    assert_eq!(features.len(), 3);
    assert!(features[1]["hash"].is_string() && features[2]["hash"].is_string());
    let v = p.ok(&["inspect", "p", "e"]);
    assert_eq!(v["bodies"][0]["faces"][0]["origin"]["sketch"], "s");
    p.ok(&[
        "feature",
        "edit",
        "p",
        "e",
        "--extent",
        "symmetric",
        "--reverse",
    ]);
    p.ok(&[
        "feature",
        "edit",
        "p",
        "r",
        "--angle",
        "full",
        "--symmetric",
        "false",
    ]);
    let r = p.ok(&["render", "--out", "s.png", "--size", "160x120"]);
    assert_eq!(r["width"], 160);
    assert_eq!(
        pixels(&p.direct.join("s.png")),
        pixels(&p.daemon.join("s.png"))
    );
    // Refused, by code.
    p.fails(&["feature", "delete", "p", "s"], "has_dependents", 1);
    p.fails(
        &["feature", "move", "p", "e", "--first"],
        "reference_forward",
        1,
    );
    p.fails(
        &[
            "feature", "add", "p", "revolve", "--sketch", "s", "--axis", "p1", "--angle", "9",
        ],
        "reference_wrong_kind",
        1,
    );
    p.fails(
        &[
            "feature", "add", "p", "extrude", "--sketch", "s", "--length", "0",
        ],
        "invalid_extent",
        1,
    );
    p.ok(&[
        "feature", "add", "p", "extrude", "--id", "bad", "--sketch", "s", "--length", "1",
        "--loop", "l5",
    ]);
    let (code, v) = p.both_from("", &["rebuild", "p"]);
    assert_eq!(
        (code, v["error"]["code"].as_str()),
        (1, Some("rebuild_failed")),
        "{v}"
    );
    let bad = &v["error"]["details"]["parts"][0]["features"][3];
    assert_eq!(bad["error"]["code"], "profile_invalid");
    p.ok(&["feature", "delete", "p", "bad"]);
    // A sketch that fails takes its sweeps with it: by hand, l1 is given two
    // lengths at once.
    let path = p.direct.join("parts/p/features/s.json");
    let mut v: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    v["constraints"]["x1"] = serde_json::json!({"a": "l1", "type": "length", "value": "10 mm"});
    v["constraints"]["x2"] =
        serde_json::json!({"a": "p1", "b": "p2", "type": "distance", "value": "12 mm"});
    p.write(
        "parts/p/features/s.json",
        &serde_json::to_string_pretty(&v).unwrap(),
    );
    let (_, v) = p.both_from("", &["rebuild", "p"]);
    let e = &v["error"]["details"]["parts"][0]["features"][1];
    assert_eq!(e["error"]["code"], "dependency_failed", "{v}");
}

/// The name of the entity of `kind` in an `inspect` body that `pick`
/// chooses.
fn named(body: &Value, kind: &str, pick: impl Fn(&Value) -> bool) -> String {
    let e = body[kind].as_array().unwrap().iter().find(|e| pick(e));
    e.unwrap_or_else(|| panic!("no such entity in {kind}"))["name"]
        .as_str()
        .unwrap()
        .to_owned()
}

/// Whether `v` (three numbers) is `want`.
fn at(v: &Value, want: [f64; 3]) -> bool {
    (0..3).all(|k| (v[k].as_f64().unwrap() - want[k]).abs() < 1e-12)
}

#[test]
fn references_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "p"]);
    p.ok(&[
        "feature", "add", "p", "box", "--id", "b", "--param", "x=20", "--param", "y=10", "--param",
        "z=5",
    ]);
    let body = p.ok(&["inspect", "p", "b"])["bodies"][0].clone();
    let top = named(&body, "faces", |f| {
        let sign = if f["reversed"] == true { -1.0 } else { 1.0 };
        f["surface"]["frame"]["z"][2].as_f64().unwrap() * sign == 1.0
    });
    let corner = named(&body, "vertices", |v| at(&v["point"], [0.02, 0.01, 0.005]));
    let (o, x) = (
        named(&body, "vertices", |v| at(&v["point"], [0.0, 0.0, 0.0])),
        named(&body, "vertices", |v| at(&v["point"], [0.02, 0.0, 0.0])),
    );
    let along_x = named(&body, "edges", |e| {
        (e["start"] == o.as_str() && e["end"] == x.as_str())
            || (e["start"] == x.as_str() && e["end"] == o.as_str())
    });
    let r = |n: &str| format!("p/b/{n}");
    // A sketch on the top, with a corner projected into it, extruded.
    let v = p.ok(&[
        "feature",
        "add",
        "p",
        "sketch",
        "--id",
        "s",
        "--face",
        &r(&top),
    ]);
    assert_eq!(v["feature"]["face"], r(&top));
    let ops = format!(
        r#"[{{"op": "add", "type": "point", "at": [2, 2]}},
            {{"op": "add", "type": "point", "projected": "{}"}},
            {{"op": "add", "type": "point", "at": [2, 8]}},
            {{"op": "add", "type": "line", "start": "p1", "end": "p2"}},
            {{"op": "add", "type": "line", "start": "p2", "end": "p3"}},
            {{"op": "add", "type": "line", "start": "p3", "end": "p1"}}]"#,
        r(&corner)
    );
    p.ok(&["sketch", "edit", "p", "s", &ops]);
    p.ok(&[
        "feature", "add", "p", "extrude", "--id", "e", "--sketch", "s", "--length", "3",
    ]);
    // A second extrude up to the first's lid, a millimetre short.
    let lid = named(&p.ok(&["inspect", "p", "e"])["bodies"][0], "faces", |f| {
        f["origin"]["cap"] == "end"
    });
    p.ok(&["feature", "add", "p", "sketch", "--id", "t"]);
    p.ok(&[
        "sketch",
        "edit",
        "p",
        "t",
        r#"[{"op": "add", "type": "point", "at": [40, 0]},
            {"op": "add", "type": "circle", "center": "p1", "r": 2}]"#,
    ]);
    p.ok(&[
        "feature",
        "add",
        "p",
        "extrude",
        "--id",
        "f",
        "--sketch",
        "t",
        "--up-to",
        &format!("p/e/{lid}"),
        "--offset",
        "-1",
    ]);
    // A rectangle on zx, revolved about the box's bottom edge.
    p.ok(&[
        "feature", "add", "p", "sketch", "--id", "u", "--plane", "zx",
    ]);
    p.ok(&[
        "sketch",
        "edit",
        "p",
        "u",
        r#"[{"op": "add", "type": "point", "at": [-20, 2]},
            {"op": "add", "type": "point", "at": [-12, 2]},
            {"op": "add", "type": "point", "at": [-12, 8]},
            {"op": "add", "type": "line", "start": "p1", "end": "p2"},
            {"op": "add", "type": "line", "start": "p2", "end": "p3"},
            {"op": "add", "type": "line", "start": "p3", "end": "p1"}]"#,
    ]);
    p.ok(&[
        "feature",
        "add",
        "p",
        "revolve",
        "--id",
        "r",
        "--sketch",
        "u",
        "--axis",
        &r(&along_x),
        "--angle",
        "90",
    ]);
    let rb = p.ok(&["rebuild", "p"]);
    assert_eq!(rb["parts"][0]["failed"], 0, "{rb}");
    let list = p.ok(&["feature", "list", "p"]);
    assert_eq!(list["features"][1]["uses"], serde_json::json!(["b"]));
    assert_eq!(list["features"][4]["uses"], serde_json::json!(["t", "e"]));
    let f = &p.ok(&["inspect", "p", "f"])["bodies"][0]["bounds"]["max"][2];
    assert!((f.as_f64().unwrap() - 0.007).abs() < 1e-12, "{f}");
    // Widening the box moves the corner: s is written solved with it.
    let v = p.ok(&["feature", "edit", "p", "b", "--param", "x=25"]);
    assert_eq!(
        v["sketches"],
        serde_json::json!([{"feature": "s", "ok": true}])
    );
    let v = p.ok(&["sketch", "get", "p", "s"]);
    assert_eq!(v["stale"], false);
    // Refused, by code.
    p.fails(&["feature", "delete", "p", "b"], "has_dependents", 1);
    p.fails(
        &["feature", "move", "p", "b", "--after", "s"],
        "reference_forward",
        1,
    );
    p.fails(
        &["feature", "add", "p", "sketch", "--face", &r(&along_x)],
        "reference_wrong_kind",
        1,
    );
    p.fails(
        &[
            "feature",
            "add",
            "p",
            "sketch",
            "--face",
            "p/b/0123456789abcdef0123456789abcdef",
        ],
        "reference_unresolved",
        1,
    );
    p.fails(
        &["feature", "add", "p", "sketch", "--face-x", &r(&along_x)],
        "usage",
        2,
    );
    p.fails(
        &[
            "sketch",
            "edit",
            "p",
            "t",
            &format!(
                r#"[{{"op": "add", "type": "line", "projected": "{}"}}]"#,
                r(&top)
            ),
        ],
        "reference_wrong_kind",
        1,
    );
}

#[test]
fn external_edits_are_seen() {
    let p = Pair::new();
    p.ok(&["init"]);
    p.ok(&["part", "create", "p"]);
    p.ok(&[
        "feature", "add", "p", "sphere", "--id", "s", "--param", "radius=1",
    ]);
    p.ok(&["rebuild"]);
    let path = "parts/p/features/s.json";
    let text = fs::read_to_string(p.direct.join(path)).unwrap();
    p.write(path, &text.replace("\"1 mm\"", "\"2 mm\""));
    let shown = p.ok(&["feature", "show", "p", "s"]);
    assert_eq!(shown["params"]["radius"]["value"], "2 mm");
    // A new part made outside ryucad.
    fs::create_dir_all(p.direct.join("parts/q")).unwrap();
    fs::create_dir_all(p.daemon.join("parts/q")).unwrap();
    p.write(
        "parts/q/part.json",
        "{\"features\": [], \"format\": 1, \"kind\": \"ryucad.part\"}",
    );
    let parts = p.ok(&["part", "list"]);
    assert_eq!(parts["parts"][1]["part"], "q");
}

#[test]
fn every_error_code_has_its_exit_code() {
    let p = Pair::new();
    p.fails(&["part", "list"], "project_not_found", 3);
    p.ok(&["init"]);
    p.fails(&["init"], "project_exists", 1);
    p.fails(&["part", "create", "Bad"], "invalid_id", 1);
    p.ok(&["part", "create", "p"]);
    p.fails(&["part", "create", "p"], "duplicate_id", 1);
    p.fails(&["feature", "add", "p", "prism"], "unknown_feature_type", 1);
    p.fails(&["feature", "add", "p", "sphere"], "invalid_param", 1);
    p.fails(
        &[
            "feature",
            "add",
            "p",
            "sphere",
            "--param",
            "radius=1 parsec",
        ],
        "invalid_quantity",
        1,
    );
    p.fails(
        &[
            "feature", "add", "p", "sphere", "--param", "radius=1", "--z", "0,0,0",
        ],
        "invalid_placement",
        1,
    );
    p.fails(&["feature", "show", "p", "ghost"], "not_found", 1);
    let r = p.ok(&[
        "feature",
        "add",
        "p",
        "torus",
        "--id",
        "t",
        "--param",
        "major_radius=1",
        "--param",
        "minor_radius=1",
    ]);
    p.fails(&["rebuild", "p"], "rebuild_failed", 1);
    p.ok(&["feature", "edit", "p", "t", "--param", "major_radius=3"]);
    let stale = r["revision"].as_str().unwrap();
    p.fails(
        &["feature", "delete", "p", "t", "--expect", stale],
        "conflict",
        1,
    );
    p.fails(&["config", "set", "ui.colour", "x"], "unknown_setting", 1);
    p.fails(&["config", "set", "ui.theme", "neon"], "invalid_setting", 1);
    p.fails(&["config", "set", "ui.style", "neon"], "invalid_setting", 1);
    p.fails(&["feature", "bogus"], "usage", 2);
    // A group with no subcommand is a usage error too, in JSON, for agents.
    p.fails(&["config"], "usage", 2);
    p.fails(&["daemon"], "usage", 2);
    p.fails(
        &["feature", "add", "p", "sphere", "--after", "t", "--first"],
        "usage",
        2,
    );
    p.write("parts/p/features/t.json", "{");
    p.fails(&["feature", "show", "p", "t"], "invalid_json", 1);
    p.write("parts/p/features/t.json", "{}");
    p.fails(&["feature", "show", "p", "t"], "invalid_document", 1);
    p.write(
        "parts/p/features/t.json",
        r#"{"conflicts":{"/params/x":{"kind":"value"}},"format":1,"kind":"ryucad.feature","type":"box"}"#,
    );
    p.fails(&["feature", "show", "p", "t"], "merge_conflict", 1);
    // It still says what it is, for the tree.
    let rebuilt = p.fails(&["rebuild"], "rebuild_failed", 1);
    let listed = p.ok(&["feature", "list", "p"]);
    for all in [
        &rebuilt["details"]["parts"][0]["features"],
        &listed["features"],
    ] {
        let t = all
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["id"] == "t")
            .unwrap();
        assert_eq!(
            (t["ok"].as_bool(), t["type"].as_str()),
            (Some(false), Some("box")),
            "{t}"
        );
    }
    p.write(
        "ryucad.json",
        r#"{"default_unit":"mm","format":6,"kind":"ryucad.project"}"#,
    );
    p.fails(&["part", "list"], "format_too_new", 3);
}

#[test]
fn pretty_output_is_the_same_document() {
    let out = Command::cargo_bin("ryucad")
        .unwrap()
        .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
        .args(["version", "--pretty"])
        .output()
        .unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.lines().count() > 3);
    let compact = Command::cargo_bin("ryucad")
        .unwrap()
        .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
        .arg("version")
        .output()
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&text).unwrap(),
        serde_json::from_slice::<Value>(&compact.stdout).unwrap()
    );
}

#[test]
fn version_flags_are_the_version_command() {
    let run = |args: &[&str]| {
        let out = Command::cargo_bin("ryucad")
            .unwrap()
            .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}");
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };
    let v = run(&["version"]);
    assert_eq!(run(&["--version"]), v);
    assert_eq!(run(&["-V"]), v);
    assert_eq!(run(&["--version", "--pretty"]), v);
    // With anything else it is still a usage error, as before.
    let out = Command::cargo_bin("ryucad")
        .unwrap()
        .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
        .args(["part", "list", "--version"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn vectors_may_start_with_a_minus() {
    let p = Pair::new();
    p.ok(&["init"]);
    p.ok(&["part", "create", "p"]);
    let v = p.ok(&[
        "feature", "add", "p", "box", "--param", "x=1", "--param", "y=1", "--param", "z=1",
        "--origin", "-5,0,0", "--x", "-0,1,0", "--z", "0,0,1",
    ]);
    assert_eq!(
        v["feature"]["placement"]["origin"][0]["value"], "-5 mm",
        "{v}"
    );
    assert_eq!(
        v["feature"]["placement"]["x"],
        serde_json::json!([0, 1, 0]),
        "{v}"
    );
}

#[test]
fn sketch_edit_help_lists_every_type() {
    let out = Command::cargo_bin("ryucad")
        .unwrap()
        .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
        .args(["sketch", "edit", "--help"])
        .output()
        .unwrap();
    let help = String::from_utf8(out.stdout).unwrap();
    for t in ryucad::doc::sketch::ConstraintType::ALL {
        assert!(help.contains(t.as_str()), "{}: {help}", t.as_str());
    }
    for t in [
        "point",
        "line",
        "arc",
        "circle",
        "\"r\": Q",
        "text",
        "\"font\"",
        "\"valign\"",
        "\"line_spacing\"",
        "\"width\"",
    ] {
        assert!(help.contains(t), "{t}: {help}");
    }
}

#[test]
fn a_reader_closing_early_is_no_panic() {
    use std::process::Stdio;
    let mut child = std::process::Command::new(assert_cmd::cargo::cargo_bin("ryucad"))
        .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
        .args(["version", "--pretty"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // Closed before the process gets to write: `| head -c 0`.
    drop(child.stdout.take());
    let out = child.wait_with_output().unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!err.contains("panicked"), "{err}");
    assert!(out.status.success());
}

/// Every method in `proto::Request`, read from the variants' `rename`
/// attributes (indented once; fields are indented twice).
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

/// Parity: nothing an agent can't do. Every protocol method has a CLI
/// command, and each command exists.
#[test]
fn hole_derive_answers_with_no_model() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    let d = p.ok(&["hole", "derive", "--spec", "M6x1.0-6H THRU"]);
    assert_eq!(d["spec"], "M6x1.0-6H THRU");
    assert_eq!(d["sizes"]["drill"]["value"], "5 mm");
    assert_eq!(d["sizes"]["drill"]["source"], "rule");
    assert_eq!(
        d["fields"]["thread"],
        json!({"standard": "iso_metric", "size": "M6"})
    );
    assert_eq!(d["fields"].get("sketch"), None, "placeholders are left out");
    let minor = &d["sizes"]["thread"]["limits"]["minor"][1];
    assert_eq!(minor["value"], "5.153 mm", "{d}");
    let d = p.ok(&[
        "hole",
        "derive",
        "--spec",
        "M8 16 DEEP, DRILL 20 DEEP 118DEG",
        "--fields",
        r#"{"diameter": "6.9 mm"}"#,
    ]);
    assert_eq!(d["spec"], "M8x1.25-6H 16 DEEP, DRILL 6.9 20 DEEP 118DEG");
    assert_eq!(d["sizes"]["drill"]["source"], "override");
    let e = p.fails(
        &["hole", "derive", "--spec", "CBORE ISO4762 M30"],
        "invalid_param",
        1,
    );
    assert_eq!(e["details"]["reason"], "needs_project_table", "{e}");
    assert_eq!(e["details"]["why"], "paid_standard", "{e}");
    let msg = e["message"].as_str().unwrap();
    assert!(
        msg.contains("deliberate") && msg.contains("datasheet"),
        "{msg}"
    );
    // ISO 4762 M5 is common practice: no table needed.
    let d = p.ok(&["hole", "derive", "--spec", "CBORE ISO4762 M5"]);
    assert_eq!(
        d["sizes"]["counterbore"]["diameter"]["source"], "common_practice",
        "{d}"
    );
    let d = p.ok(&["hole", "derive", "--spec", "2-4.5 UNC-2B THRU"]);
    assert_eq!(d["spec"], "2-4.5 UNC-2B THRU", "{d}");
    assert_eq!(d["sizes"]["thread"]["designation"], "2-4.5 UNC-2B");
    assert_eq!(d["sizes"]["drill"]["value"], "1.7835 in");
    assert_eq!(d["sizes"]["drill"]["source"], "rule");
    assert_eq!(d["sizes"]["drill_standard"], false);
    let e = p.fails(&["hole", "derive", "--spec", "M6x"], "invalid_param", 1);
    assert_eq!(e["details"]["position"], 3);
}

#[test]
fn standards_say_what_they_hold_and_where_it_came_from() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    let all = p.ok(&["standards", "threads"]);
    let keys: Vec<&str> = all["standards"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["standard"].as_str().unwrap())
        .collect();
    assert_eq!(
        keys,
        [
            "iso_metric",
            "unc",
            "unf",
            "unef",
            "un",
            "npt",
            "nptf",
            "nps",
            "bspt",
            "bspp"
        ]
    );
    let m = p.ok(&["standards", "threads", "iso_metric"]);
    let m6 = m["sizes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["size"] == "M6")
        .unwrap();
    assert_eq!(m6["pitches"], json!(["1.0", "0.75"]));
    let m6 = p.ok(&["standards", "threads", "iso_metric", "M6"]);
    assert_eq!(m6["major"], json!({"value": "6 mm", "source": "fact"}));
    let h6 = m6["classes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["class"] == "6H")
        .unwrap();
    assert_eq!(
        h6["minor"][1],
        json!({"value": "5.153 mm", "source": "formula: ISO 965-1"}),
        "{m6}"
    );
    assert_eq!(
        m6["tap_drill"],
        json!({"value": "5 mm", "source": "rule", "drill": "5"})
    );
    let npt = p.ok(&["standards", "threads", "npt", "1/8"]);
    assert_eq!(
        npt["tpi"],
        json!({"value": "27", "source": "fact"}),
        "{npt}"
    );
    assert_eq!(
        npt["tap_drill"],
        Value::Null,
        "a pipe thread's tap drill is a project's"
    );
    let f = p.ok(&["standards", "fasteners"]);
    let row = f["standards"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["standard"] == "iso10642")
        .cloned()
        .unwrap();
    assert_eq!(row["source"], "common_practice", "{f}");
    assert_eq!(row["built_in"], true);
    let m3 = p.ok(&["standards", "fasteners", "iso4762", "M3"]);
    let r = &m3["sizes"][0];
    assert_eq!(r["source"], "common_practice", "{m3}");
    assert_eq!(r["values"]["clearance"]["normal"], "3.4 mm");
    assert_eq!(
        r["values"]["counterbore"],
        json!({"diameter": "6.5 mm", "depth": "3.4 mm"})
    );
    assert!(
        r["note"]
            .as_str()
            .unwrap()
            .starts_with("common practice value")
    );
    let e = p.fails(&["standards", "fasteners", "house_cap"], "not_found", 1);
    assert_eq!(e["details"]["file"], "hole_standards.json");
    p.fails(
        &["standards", "fasteners", "iso4762", "M30"],
        "not_found",
        1,
    );
    let d = p.ok(&["standards", "drills", "number"]);
    assert_eq!(
        d["drills"][6],
        json!({"name": "#7", "value": "0.201 in", "source": "fact"})
    );
    p.fails(
        &["standards", "threads", "iso_metric", "M6.3"],
        "not_found",
        1,
    );
}

#[test]
fn every_protocol_method_has_a_command() {
    let commands: &[(&str, &[&str])] = &[
        ("project.init", &["init"]),
        ("project.info", &["version"]),
        ("part.create", &["part", "create"]),
        ("part.delete", &["part", "delete"]),
        ("part.ensure", &["part", "ensure"]),
        ("part.list", &["part", "list"]),
        ("feature.add", &["feature", "add"]),
        ("feature.edit", &["feature", "edit"]),
        ("feature.delete", &["feature", "delete"]),
        ("feature.move", &["feature", "move"]),
        ("feature.list", &["feature", "list"]),
        ("feature.show", &["feature", "show"]),
        ("feature.types", &["feature", "types"]),
        ("insert.update", &["insert", "update"]),
        ("param.list", &["param", "list"]),
        ("param.set", &["param", "set"]),
        ("param.delete", &["param", "delete"]),
        ("param.rename", &["param", "rename"]),
        ("equations.list", &["equations"]),
        ("pdm.init", &["pdm", "init"]),
        ("pdm.new_id", &["pdm", "new-id"]),
        ("pdm.config", &["pdm", "config"]),
        ("pdm.configure", &["pdm", "configure"]),
        ("props.get", &["props", "show"]),
        ("props.set", &["props", "set"]),
        ("release.list", &["release", "list"]),
        ("bom.get", &["bom"]),
        ("bom.diff", &["bom", "diff"]),
        ("bom.where_used", &["where-used"]),
        ("bom.renumber", &["bom", "renumber"]),
        ("release.check", &["release", "check"]),
        ("release.sync", &["release", "sync"]),
        ("release.package", &["release", "package"]),
        ("release.package.verify", &["release", "package", "verify"]),
        ("manufacture.set", &["manufacture", "set"]),
        ("manufacture.package", &["manufacture", "package"]),
        ("release.propose", &["release", "propose"]),
        ("release.obsolete", &["release", "obsolete"]),
        ("sketch.edit", &["sketch", "edit"]),
        ("sketch.solve", &["sketch", "solve"]),
        ("sketch.get", &["sketch", "get"]),
        ("path.get", &["path", "get"]),
        ("sweep.get", &["sweep", "get"]),
        ("assembly.move", &["assembly", "move"]),
        ("assembly.tree", &["assembly", "tree"]),
        ("assembly.solve", &["assembly", "solve"]),
        ("assembly.sweep", &["assembly", "sweep"]),
        ("interference", &["interference"]),
        ("measure", &["measure"]),
        ("measure.hide", &["measure", "hide"]),
        ("measure.save", &["measures", "save"]),
        ("measure.list", &["measures", "list"]),
        ("measure.get", &["measures", "get"]),
        ("measure.edit", &["measures", "edit"]),
        ("measure.delete", &["measures", "delete"]),
        ("hole.derive", &["hole", "derive"]),
        ("components.place", &["components", "place"]),
        ("components.update", &["components", "update"]),
        ("components.families", &["components", "families"]),
        ("components.sync", &["components", "sync"]),
        ("components.sources", &["components", "sources"]),
        ("components.search", &["components", "search"]),
        ("components.show", &["components", "show"]),
        ("standards.list", &["standards"]),
        ("holes.list", &["holes"]),
        ("forms.list", &["forms"]),
        ("holes.check", &["holes"]),
        ("mfg.check", &["mfg", "check"]),
        ("mfg.profiles", &["mfg", "profiles"]),
        ("fasteners.list", &["fasteners"]),
        ("fasteners.check", &["fasteners", "check"]),
        ("fasteners.place", &["fasteners", "place"]),
        ("mass", &["mass"]),
        ("sheet.get", &["sheet"]),
        ("envelope", &["envelope"]),
        ("feature_faces.get", &["feature-faces"]),
        ("blends.get", &["blends"]),
        ("flat.get", &["flat"]),
        ("clearance", &["clearance"]),
        ("deps.add", &["deps", "add"]),
        ("deps.fetch", &["deps", "fetch"]),
        ("deps.list", &["deps", "list"]),
        ("deps.parts", &["deps", "parts"]),
        ("deps.update", &["deps", "update"]),
        ("deps.outdated", &["deps", "outdated"]),
        ("deps.uses", &["deps", "uses"]),
        ("deps.remove", &["deps", "remove"]),
        ("materials.list", &["materials", "list"]),
        ("materials.set", &["materials", "set"]),
        ("materials.delete", &["materials", "delete"]),
        ("view.list", &["view", "list"]),
        ("view.save", &["view", "save"]),
        ("view.delete", &["view", "delete"]),
        ("view.rename", &["view", "rename"]),
        ("appearance.get", &["appearance"]),
        ("appearance.set", &["colour"]),
        ("appearance.clear", &["colour"]),
        ("import", &["import"]),
        ("import.convert", &["import", "convert"]),
        ("import.report", &["import", "report"]),
        ("export", &["export"]),
        ("rebuild", &["rebuild"]),
        ("inspect", &["inspect"]),
        ("check_format", &["check-format"]),
        ("diff", &["diff"]),
        ("check", &["check"]),
        ("merge.status", &["merge", "status"]),
        ("merge.resolve", &["merge", "resolve"]),
        ("batch", &["batch"]),
        ("merge.preview", &["merge", "preview"]),
        ("worktree.list", &["worktree", "list"]),
        ("branch.list", &["branch", "list"]),
        ("branch.switch", &["switch"]),
        ("daemon.status", &["daemon", "status"]),
        ("daemon.shutdown", &["daemon", "stop"]),
        ("session.hello", &["participants"]),
        ("participant.list", &["participants"]),
        ("subscribe", &["watch"]),
        ("selection.get", &["selection"]),
        ("selection.set", &["select"]),
        ("camera.get", &["camera"]),
        ("camera.set", &["camera"]),
        ("compare.get", &["compare"]),
        ("compare.set", &["compare"]),
        ("view.focus", &["focus"]),
        ("view.follow", &["follow"]),
        ("visibility.set", &["hide"]),
        ("xray.set", &["xray"]),
        ("section.get", &["section"]),
        ("drawing.list", &["drawing", "list"]),
        ("drawing.create", &["drawing", "create"]),
        ("drawing.edit", &["drawing", "edit"]),
        ("drawing.delete", &["drawing", "delete"]),
        ("drawing.rename", &["drawing", "rename"]),
        ("drawing.get", &["drawing", "get"]),
        ("drawing.describe", &["drawing", "describe"]),
        ("drawing.render", &["drawing", "render"]),
        ("drawing.export", &["drawing", "export"]),
        ("drawing.layout", &["drawing", "layout"]),
        ("explode.list", &["explode", "list"]),
        ("motion.list", &["motion", "list"]),
        ("motion.save", &["motion", "save"]),
        ("motion.delete", &["motion", "delete"]),
        ("motion.show", &["motion", "show"]),
        ("motion.frames", &["motion", "frames"]),
        ("explode.save", &["explode", "save"]),
        ("explode.delete", &["explode", "delete"]),
        ("explode.show", &["explode", "show"]),
        ("participant.mode", &["mode"]),
        ("annotation.create", &["annotations", "add"]),
        ("annotation.propose", &["annotations", "propose"]),
        ("annotation.list", &["annotations", "list"]),
        ("annotation.show", &["annotations", "show"]),
        ("annotation.reply", &["annotations", "reply"]),
        ("annotation.claim", &["annotations", "claim"]),
        ("annotation.apply", &["annotations", "apply"]),
        ("annotation.resolve", &["annotations", "resolve"]),
        ("annotation.reject", &["annotations", "reject"]),
        ("annotation.reopen", &["annotations", "reopen"]),
        ("annotation.edit", &["annotations", "edit"]),
        ("annotation.delete", &["annotations", "delete"]),
        ("section.set", &["section"]),
        ("highlight.set", &["highlight"]),
        ("highlight.clear", &["highlight"]),
        ("activity.set", &["status"]),
        ("activity.log", &["activity"]),
        ("undo", &["undo"]),
        ("history.log", &["history"]),
        ("mesh.get", &["mesh"]),
        ("render", &["render"]),
        ("doctor", &["doctor"]),
        ("doctor.repair", &["doctor"]),
        ("cache.stats", &["cache", "stats"]),
        ("cache.clear", &["cache", "clear"]),
        ("cache.login", &["cache", "login"]),
        ("cache.logout", &["cache", "logout"]),
        ("cache.warm", &["cache", "warm"]),
        ("config.get", &["config", "get"]),
        ("config.set", &["config", "set"]),
        ("redo", &["redo"]),
        ("app.open", &["open"]),
        ("request.cancel", &["cancel"]),
        ("drawing.lint", &["drawing", "lint"]),
        ("drawing.lint.configure", &["drawing", "lint-configure"]),
    ];
    let methods = protocol_methods();
    assert!(methods.len() >= 26, "{methods:?}");
    for m in methods {
        let Some((_, args)) = commands.iter().find(|(name, _)| *name == m) else {
            panic!("protocol method {m} has no CLI command");
        };
        let out = Command::cargo_bin("ryucad")
            .unwrap()
            .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
            .args(*args)
            .arg("--help")
            .output()
            .unwrap();
        assert!(out.status.success(), "ryucad {args:?} --help");
    }
}

/// `feature types`: the registry read back, the same in process and
/// through the daemon; `feature add --help` names every type (design 541).
#[test]
fn a_gyroid_block_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init"]);
    p.ok(&["part", "create", "p"]);
    let tree = r#"{"node": "intersect", "of": [
        {"node": "sheet", "thickness": "1 mm", "of": {"node": "tpms", "kind": "gyroid", "cell": "8 mm"}},
        {"node": "box", "size": ["16 mm", "16 mm", "8 mm"]}]}"#;
    p.ok(&[
        "feature",
        "add",
        "p",
        "field",
        "--id",
        "infill",
        "--node",
        tree,
        "--resolution",
        "0.5mm",
    ]);
    let types = p.ok(&["feature", "types", "field"]);
    let t = &types["types"][0];
    assert_eq!(t["fields"], json!(["node", "resolution"]));
    let nodes: Vec<&str> = t["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["node"].as_str().unwrap())
        .collect();
    assert_eq!(nodes.len(), 15);
    assert!(nodes.contains(&"tpms") && nodes.contains(&"field") && nodes.contains(&"distance"));
    p.fails(
        &[
            "feature", "add", "p", "field", "--id", "bad", "--node", "[1]",
        ],
        "usage",
        2,
    );
    p.fails(
        &[
            "feature",
            "add",
            "p",
            "field",
            "--id",
            "g",
            "--resolution",
            "1mm",
            "--node",
            r#"{"node": "tpms", "kind": "gyroid", "cell": "8 mm"}"#,
        ],
        "field_unbounded",
        1,
    );
    p.ok(&["feature", "edit", "p", "infill", "--resolution", ""]);
}

#[test]
fn feature_types_lists_what_each_type_takes() {
    let p = Pair::new();
    p.ok(&["init"]);
    let all = p.ok(&["feature", "types"]);
    let types = all["types"].as_array().unwrap();
    assert_eq!(
        types[0],
        json!({"type": "box", "fields": ["params", "placement", "operation", "targets", "align"],
               "body": null, "founds": "when_new"})
    );
    let names: Vec<&str> = types.iter().map(|t| t["type"].as_str().unwrap()).collect();
    for t in ["hole", "shell", "move_face", "import"] {
        assert!(names.contains(&t), "{t}: {names:?}");
    }
    let shell = p.ok(&["feature", "types", "shell"]);
    assert_eq!(shell["types"].as_array().unwrap().len(), 1);
    assert_eq!(
        (&shell["types"][0]["body"], &shell["types"][0]["founds"]),
        (&json!("solid"), &json!("never"))
    );
    p.fails(&["feature", "types", "gear"], "unknown_feature_type", 1);
    let help = Command::cargo_bin("ryucad")
        .unwrap()
        .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
        .args(["feature", "add", "--help"])
        .output()
        .unwrap();
    let help = String::from_utf8(help.stdout).unwrap();
    for t in names {
        assert!(help.contains(t), "feature add --help names {t}");
    }
    assert!(help.contains("ryucad feature types"), "{help}");
}

#[test]
fn the_disk_cache_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init"]);
    let empty = p.ok(&["cache", "stats"]);
    assert_eq!(
        (&empty["enabled"], &empty["entries"]),
        (&json!(true), &json!(0))
    );
    assert_eq!(empty["max_bytes"], 10u64 << 30);
    p.ok(&["part", "create", "p"]);
    p.ok(&[
        "feature", "add", "p", "box", "--id", "b", "--param", "x=10", "--param", "y=20", "--param",
        "z=5",
    ]);
    p.ok(&["rebuild"]);
    p.ok(&["mesh", "p"]);
    let s = p.ok(&["cache", "stats"]);
    assert_eq!(s["kinds"]["features"]["entries"], 1, "{s}");
    assert_eq!(s["kinds"]["meshes"]["entries"], 1, "{s}");
    assert_eq!(s["kinds"]["tools"]["entries"], 0, "{s}");
    let c = p.ok(&["cache", "clear"]);
    assert_eq!(c["removed"]["entries"], 2, "{c}");
    assert_eq!(c["entries"], 0);
    // The bound is a preference; setting it trims.
    p.ok(&["config", "set", "cache.max_bytes", "67108864"]);
    assert_eq!(p.ok(&["cache", "stats"])["max_bytes"], 67108864);
    p.fails(
        &["config", "set", "cache.max_bytes", "10"],
        "invalid_setting",
        1,
    );
}

#[test]
fn unreadable_preferences_are_an_envelope_warning() {
    let p = Pair::new();
    p.ok(&["init"]);
    let config = p.run.with_file_name("config");
    fs::create_dir_all(&config).unwrap();
    fs::write(config.join("preferences.json"), "{ not json").unwrap();
    for args in [&["config", "get"][..], &["config", "get", "ui.theme"]] {
        let (code, v) = p.both_from("", args);
        assert_eq!(code, 0, "{v}");
        assert!(v["result"].get("warnings").is_none(), "{v}");
        assert!(
            v["warnings"][0].as_str().unwrap().contains("preferences"),
            "{v}"
        );
    }
}

#[test]
fn settings_and_preferences() {
    let p = Pair::new();
    p.ok(&["init"]);
    let v = p.ok(&["config", "get", "ui.theme"]);
    assert_eq!(
        (&v["value"], &v["default"]),
        (&Value::from("system"), &Value::from(true))
    );
    assert!(v.get("warnings").is_none(), "{v}");
    assert!(p.ok(&["config", "get"]).get("warnings").is_none());
    p.ok(&["config", "set", "ui.theme", "dark"]);
    p.ok(&["config", "set", "display.edges", "false"]);
    let v = p.ok(&["config", "get", "--user"]);
    let theme = v["settings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["key"] == "ui.theme")
        .unwrap()
        .clone();
    assert_eq!(theme["value"], "dark");
    assert_eq!(p.ok(&["config", "get", "display.edges"])["value"], false);
    // Set back to its default, it is the default again.
    p.ok(&["config", "set", "display.edges", "true"]);
    let v = p.ok(&["config", "get", "display.edges"]);
    assert_eq!(
        (&v["value"], &v["default"]),
        (&Value::from(true), &Value::from(true))
    );
    p.ok(&["config", "set", "display.edges", "false"]);
    // A project setting is a file change, guarded by the project revision.
    let rev = p.ok(&["config", "get", "default_unit"])["project_revision"].clone();
    p.fails(
        &["config", "set", "default_unit", "in", "--expect", "stale"],
        "conflict",
        1,
    );
    let v = p.ok(&[
        "config",
        "set",
        "default_unit",
        "in",
        "--expect",
        rev.as_str().unwrap(),
    ]);
    assert_eq!(v["value"], "in");
    assert_ne!(v["project_revision"], rev);
    p.fails(
        &["config", "set", "ui.theme", "dark", "--project"],
        "invalid_setting",
        1,
    );
    p.ok(&["part", "create", "q"]);
    let r = p.ok(&["feature", "add", "q", "sphere", "--param", "radius=1"]);
    assert_eq!(r["feature"]["params"]["radius"]["value"], "1 in");
}

/// #834: outside a project, user preferences are set and read; a project
/// or local setting says it needs a project, and nothing is written where
/// the command ran.
#[test]
fn user_preferences_need_no_project() {
    let p = Pair::new();
    let url = "https://cache.example.com";
    let v = p.ok(&["config", "set", "cache.remote", url]);
    assert_eq!(
        (&v["key"], &v["scope"], &v["value"]),
        (
            &Value::from("cache.remote"),
            &Value::from("user"),
            &Value::from(url)
        )
    );
    assert_eq!(p.ok(&["config", "get", "cache.remote"])["value"], url);
    let all = p.ok(&["config", "get", "--user"]);
    let settings = all["settings"].as_array().unwrap();
    assert!(settings.iter().all(|s| s["scope"] == "user"), "{all}");
    assert!(
        settings
            .iter()
            .any(|s| s["key"] == "cache.remote" && s["value"] == url),
        "{all}"
    );
    let tree = r#"{"format":1,"open":{"part:p":true}}"#;
    for (args, says) in [
        (
            &["config", "set", "default_unit", "in"][..],
            "default_unit is a project setting and needs a project: ",
        ),
        (
            &["config", "set", "ui.tree", tree, "--local"],
            "ui.tree is a local setting and needs a project: ",
        ),
        (
            &["config", "get", "default_unit"],
            "default_unit is a project setting and needs a project: ",
        ),
        (
            &["config", "get", "--local"],
            "local settings need a project: ",
        ),
        (
            &["config", "get"],
            "project and local settings need a project",
        ),
    ] {
        let e = p.fails(args, "project_not_found", 3);
        let message = e["message"].as_str().unwrap();
        assert!(message.starts_with(says), "{args:?}: {e}");
    }
    let e = p.fails(
        &["config", "set", "default_unit", "in"],
        "project_not_found",
        3,
    );
    assert_eq!(
        (&e["details"]["key"], &e["details"]["scope"]),
        (&Value::from("default_unit"), &Value::from("project"))
    );
    // A user key asked for in another scope is refused as in a project.
    p.fails(
        &["config", "set", "cache.remote", url, "--project"],
        "invalid_setting",
        1,
    );
    // Nothing was written where the commands ran.
    for root in [&p.direct, &p.daemon] {
        assert_eq!(fs::read_dir(root).unwrap().count(), 0, "{}", root.display());
    }
    // A project made afterwards reads the same preference.
    p.ok(&["init"]);
    assert_eq!(p.ok(&["config", "get", "cache.remote"])["value"], url);
}

#[test]
fn local_preferences_belong_to_one_project() {
    let p = Pair::new();
    p.ok(&["init"]);
    let tree = r#"{"format":1,"open":{"part:p":true}}"#;
    let v = p.ok(&["config", "set", "ui.tree", tree, "--local"]);
    assert_eq!(
        (&v["scope"], &v["value"]["open"]["part:p"]),
        (&Value::from("local"), &Value::from(true))
    );
    assert_eq!(p.ok(&["config", "get", "ui.tree"])["default"], false);
    let keys: Vec<Value> = p.ok(&["config", "get", "--local"])["settings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["key"].clone())
        .collect();
    assert_eq!(keys, [Value::from("ui.tree")]);
    // Nothing of it in the project.
    for root in [&p.direct, &p.daemon] {
        let manifest = fs::read_to_string(root.join("ryucad.json")).unwrap();
        assert!(!manifest.contains("ui.tree"), "{manifest}");
    }
    p.fails(
        &["config", "set", "ui.theme", "dark", "--local"],
        "invalid_setting",
        1,
    );
    p.fails(&["config", "set", "ui.tree", "[]"], "invalid_setting", 1);
    p.fails(&["config", "get", "--local", "--user"], "usage", 2);
}

/// #1275: an agent turns about an edge, a world axis, or clears it. In a
/// session only: with no daemon there is no camera, as `camera --view`'s
/// test says.
#[test]
fn camera_rotate_about_sets_and_clears() {
    let p = Pair::new();
    p.ok(&["init"]);
    p.ok(&["part", "create", "p"]);
    p.ok(&[
        "feature", "add", "p", "box", "--id", "b", "--param", "x=10", "--param", "y=10", "--param",
        "z=10",
    ]);
    let edge = p.ok(&["inspect", "p", "b"])["bodies"][0]["edges"][0]["name"]
        .as_str()
        .unwrap()
        .to_owned();
    let run = |args: &[&str]| p.run_in(&p.daemon, "", args);
    let (code, v) = run(&["camera", "rotate-about", &format!("p/b/{edge}")]);
    assert_eq!(code, 0, "{v}");
    assert!(v["result"]["orbit_about"]["axis"].is_array(), "{v}");
    let (code, v) = run(&["camera", "rotate-about", "--axis", "z", "--at", "0,0,5mm"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(
        v["result"]["orbit_about"]["axis"],
        serde_json::json!([0.0, 0.0, 1.0])
    );
    assert_eq!(v["result"]["orbit_about"]["point_m"][2], 0.005);
    let (code, v) = run(&["camera", "rotate-about", "--clear"]);
    assert_eq!(
        (code, &v["result"]["orbit_about"]),
        (0, &Value::Null),
        "{v}"
    );
    let (code, v) = run(&["camera", "rotate-about", "p/b"]);
    assert_eq!(
        (code, &v["error"]["code"]),
        (1, &Value::from("invalid_param")),
        "{v}"
    );
    p.fails(&["camera", "rotate-about"], "usage", 2);
    p.fails(&["camera", "rotate-about", "--axis", "z"], "usage", 2);
}

#[test]
fn history_outside_and_inside_git() {
    let p = Pair::new();
    p.ok(&["init"]);
    // The warning is the envelope's, like every other command's.
    let (code, v) = p.both_from("", &["history"]);
    assert_eq!(code, 0);
    assert_eq!(v["result"]["repository"], false);
    assert!(v["result"].get("warnings").is_none(), "{v}");
    assert!(
        v["warnings"][0]
            .as_str()
            .unwrap()
            .contains("is not in a Git repository"),
        "{v}"
    );
    p.fails(&["history", "nope"], "not_found", 1);
}

#[test]
fn meshes_are_the_same_both_ways() {
    let p = Pair::new();
    p.ok(&["init"]);
    p.ok(&["part", "create", "p"]);
    p.ok(&[
        "feature",
        "add",
        "p",
        "torus",
        "--param",
        "major_radius=10",
        "--param",
        "minor_radius=2",
    ]);
    p.ok(&[
        "feature", "add", "p", "box", "--id", "b", "--param", "x=1", "--param", "y=2", "--param",
        "z=3",
    ]);
    let m = p.ok(&["mesh", "p", "--quality", "coarse"]);
    assert_eq!(m["bodies"].as_array().unwrap().len(), 2);
    assert_eq!(m["bodies"][1]["faces"].as_array().unwrap().len(), 6);
    p.fails(&["mesh", "p", "--quality", "ultra"], "invalid_param", 1);
    // As bytes, through the daemon and in process alike.
    let r = p.ok(&["mesh", "p", "--quality", "coarse", "--out", "m.bin"]);
    assert_eq!(r["binary"]["encoding"], "ryucad.mesh.1");
    assert_eq!(r["out"], "m.bin");
    let a = fs::read(p.direct.join("m.bin")).unwrap();
    assert_eq!(a, fs::read(p.daemon.join("m.bin")).unwrap());
    assert_eq!(r["binary"]["length"], a.len());
    let wire = ryucad::mesh::decode(&a).unwrap();
    assert_eq!(wire[1].feature, "b");
    let tris = wire[1].mesh.as_ref().unwrap().triangles.len();
    assert_eq!(tris, m["bodies"][1]["triangles"].as_array().unwrap().len());
    // Compact, the same meshes in fewer bytes.
    let r = p.ok(&[
        "mesh",
        "p",
        "--quality",
        "coarse",
        "--out",
        "m2.bin",
        "--compact",
    ]);
    assert_eq!(r["binary"]["encoding"], "ryucad.mesh.2");
    let b = fs::read(p.direct.join("m2.bin")).unwrap();
    assert_eq!(b, fs::read(p.daemon.join("m2.bin")).unwrap());
    assert!(b.len() < a.len());
    let compact = ryucad::mesh::decode(&b).unwrap();
    assert_eq!(
        compact[1].mesh.as_ref().unwrap().triangles,
        wire[1].mesh.as_ref().unwrap().triangles
    );
    p.fails(&["mesh", "p", "--compact"], "usage", 2);
}

/// The pixels of a PNG file.
fn pixels(path: &Path) -> (u32, u32, Vec<u8>) {
    let dec = png::Decoder::new(std::io::BufReader::new(fs::File::open(path).unwrap()));
    let mut r = dec.read_info().unwrap();
    let mut buf = vec![0; r.output_buffer_size().unwrap()];
    let info = r.next_frame(&mut buf).unwrap();
    buf.truncate(info.buffer_size());
    (info.width, info.height, buf)
}

#[test]
fn renders_are_the_same_both_ways() {
    let p = Pair::new();
    p.ok(&["init"]);
    p.ok(&["part", "create", "p"]);
    p.ok(&[
        "feature",
        "add",
        "p",
        "cylinder",
        "--id",
        "c",
        "--param",
        "radius=5",
        "--param",
        "height=10",
    ]);
    let face = {
        let v = p.ok(&["inspect", "p", "c"]);
        format!(
            "p/c/{}",
            v["bodies"][0]["faces"][0]["name"].as_str().unwrap()
        )
    };
    let r = p.ok(&[
        "render",
        "--out",
        "a.png",
        "--size",
        "160x120",
        "--highlight",
        &face,
        "--labels",
    ]);
    assert_eq!(r["binary"]["encoding"], "image/png");
    assert_eq!(
        (r["width"].as_u64(), r["height"].as_u64()),
        (Some(160), Some(120))
    );
    let a = pixels(&p.direct.join("a.png"));
    assert_eq!(a, pixels(&p.daemon.join("a.png")));
    assert_eq!((a.0, a.1), (160, 120));
    // The highlight shows: there is note-blue in the image.
    assert!(a.2.chunks(4).any(|px| px[2] > 200 && px[0] < 140));
    let r = p.ok(&[
        "render",
        "p",
        "--out",
        "top.png",
        "--view",
        "top",
        "--no-edges",
    ]);
    assert_eq!(r["camera"]["up"], serde_json::json!([0.0, 1.0, 0.0]));
    // In X-ray, whole or by name: the same picture, not the plain one.
    let mut seen = Vec::new();
    for (out, args) in [
        ("plain.png", &[][..]),
        ("xray.png", &["--xray"][..]),
        ("through.png", &["--see-through", "p/c"][..]),
    ] {
        let mut all = vec!["render", "p", "--size", "160x120", "--out", out];
        all.extend(args);
        p.ok(&all);
        seen.push(pixels(&p.direct.join(out)));
        assert_eq!(seen.last(), Some(&pixels(&p.daemon.join(out))), "{out}");
    }
    assert_ne!(seen[0], seen[1]);
    assert_eq!(seen[1], seen[2]);
    p.fails(
        &["render", "--out", "x.png", "--see-through", "p/nope"],
        "not_found",
        1,
    );
    p.fails(
        &["render", "--out", "x.png", "--size", "5000x10"],
        "render_too_large",
        1,
    );
    p.fails(
        &["render", "--out", "x.png", "--view", "sideways"],
        "view_not_found",
        1,
    );
}

#[test]
fn a_project_that_lost_its_manifest_is_damaged() {
    let p = Pair::new();
    p.ok(&["init"]);
    p.ok(&["part", "create", "p"]);
    fs::remove_file(p.direct.join("ryucad.json")).unwrap();
    fs::remove_file(p.daemon.join("ryucad.json")).unwrap();
    let e = p.fails(&["part", "list"], "project_damaged", 3);
    assert_eq!(e["details"]["repair"], "ryucad doctor");
    let r = p.ok(&["doctor"]);
    assert_eq!(r["issues"][0]["code"], "missing_manifest");
}

#[test]
fn doctor_on_a_healthy_project() {
    let p = Pair::new();
    p.ok(&["init"]);
    p.ok(&["part", "create", "p"]);
    p.ok(&[
        "feature", "add", "p", "sphere", "--id", "s", "--param", "radius=1",
    ]);
    assert_eq!(p.ok(&["doctor"])["healthy"], true);
    p.write("parts/p/features/t.json", "{");
    let r = p.ok(&["doctor"]);
    let codes: Vec<&str> = r["issues"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["code"].as_str().unwrap())
        .collect();
    assert_eq!(codes, ["invalid_json", "orphan_feature"]);
}

#[test]
fn doctor_repairs_a_damaged_project() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "in"]);
    p.ok(&["part", "create", "p"]);
    p.ok(&[
        "feature", "add", "p", "sphere", "--id", "s", "--param", "radius=1",
    ]);
    fs::remove_file(p.direct.join("ryucad.json")).unwrap();
    fs::remove_file(p.daemon.join("ryucad.json")).unwrap();
    let r = p.ok(&["doctor"]);
    let id = r["issues"][0]["repairs"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(id.starts_with("missing_manifest:recreate:ryucad.json@"));
    let out = p.ok(&["doctor", "--repair", &id, "--param", "unit=in"]);
    assert_eq!(out["report"]["healthy"], true);
    // The project works again, through the daemon too.
    let v = p.ok(&["feature", "show", "p", "s"]);
    assert_eq!(v["params"]["radius"]["value"], "1 in");
    p.fails(&["doctor", "--repair", &id], "repair_conflict", 1);
}

/// Runs git in `dir` with a fixed identity and time, so the same commits
/// in two repositories have the same IDs, and its output.
fn git(dir: &Path, args: &[&str]) -> String {
    let out = ryupdm::git_env::isolated()
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=t@example.com",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .env("GIT_AUTHOR_DATE", "2026-10-21T12:00:00Z")
        .env("GIT_COMMITTER_DATE", "2026-10-21T12:00:00Z")
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn git_diff_reads_values_through_textconv() {
    let p = Pair::new();
    p.ok(&["init"]);
    p.ok(&["part", "create", "p"]);
    p.ok(&[
        "feature", "add", "p", "box", "--id", "b", "--param", "x=10", "--param", "y=20", "--param",
        "z=5",
    ]);
    let root = &p.direct;
    let file = root.join("parts/p/features/b.json");
    let out = Command::cargo_bin("ryucad")
        .unwrap()
        .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
        .args(["git", "textconv"])
        .arg(&file)
        .output()
        .unwrap();
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(
        text.starts_with("ryucad.feature box (format 1)\n"),
        "{text}"
    );
    assert!(text.contains("\nparams.x = 10 mm\n"), "{text}");
    // Registered by hand here; `git install` does it for real.
    fs::write(root.join(".gitattributes"), "*.json diff=ryucad\n").unwrap();
    git(root, &["init", "-q", "-b", "main"]);
    git(root, &["add", "."]);
    git(root, &["commit", "-q", "-m", "a box"]);
    p.ok(&["feature", "edit", "p", "b", "--param", "x=12"]);
    // Git runs it through a shell: forward slashes, even on Windows.
    let bin = assert_cmd::cargo::cargo_bin("ryucad");
    let bin = bin.to_str().unwrap().replace('\\', "/");
    let driver = format!("diff.ryucad.textconv='{bin}' git textconv");
    let diff = git(root, &["-c", &driver, "diff", "--no-color", "-U0"]);
    assert!(
        diff.contains("\n-params.x = 10 mm\n+params.x = 12 mm\n"),
        "{diff}"
    );
    // A file that isn't there is an error, in JSON.
    let out = Command::cargo_bin("ryucad")
        .unwrap()
        .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
        .args(["git", "textconv", "nowhere.json"])
        .current_dir(root)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(4));
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["error"]["code"], "io");
}

#[test]
fn the_merge_driver_merges_three_files() {
    let dir = tempfile::tempdir().unwrap();
    let file = |name: &str, radius: &str| {
        let v = serde_json::json!({
            "format": 1, "kind": "ryucad.feature", "type": "sphere",
            "params": {"radius": radius},
            "placement": {"origin": ["0 mm", "0 mm", "0 mm"], "x": [1, 0, 0], "z": [0, 0, 1]},
        });
        let path = dir.path().join(name);
        fs::write(&path, ryucad::doc::canonical::to_string(&v)).unwrap();
        path
    };
    let driver = |base: &Path, ours: &Path, theirs: &Path| -> (i32, String) {
        let out = Command::cargo_bin("ryucad")
            .unwrap()
            .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
            .args(["git", "merge-driver"])
            .args([base, ours, theirs])
            .arg("parts/p/features/s.json")
            .output()
            .unwrap();
        assert!(out.stdout.is_empty());
        (
            out.status.code().unwrap(),
            fs::read_to_string(ours).unwrap(),
        )
    };
    let base = file("base", "1 mm");
    // Theirs changed it, ours didn't: theirs, and exit 0.
    let (code, text) = driver(&base, &file("ours", "1 mm"), &file("theirs", "2 mm"));
    assert_eq!(code, 0);
    assert!(text.contains("\"radius\": \"2 mm\""), "{text}");
    // Both changed it: ours in place, the record, exit 1.
    let (code, text) = driver(&base, &file("ours", "3 mm"), &file("theirs", "2 mm"));
    assert_eq!(code, 1);
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["params"]["radius"], "3 mm");
    assert_eq!(v["conflicts"]["/params/radius"]["theirs"], "2 mm");
    // What isn't a ryucad file merges as lines, and always exits 1, so Git
    // leaves it for someone to look at.
    let theirs = dir.path().join("plain");
    fs::write(&theirs, "not json\n").unwrap();
    let (code, text) = driver(&base, &file("ours", "1 mm"), &theirs);
    assert_eq!((code, text.as_str()), (1, "not json\n"));
    let (code, text) = driver(&base, &file("ours", "3 mm"), &theirs);
    assert_eq!(code, 1);
    assert!(text.starts_with("<<<<<<< ours\n"), "{text}");
    // A file that isn't there: exit 4, a message for Git to show.
    let out = Command::cargo_bin("ryucad")
        .unwrap()
        .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
        .args(["git", "merge-driver", "nowhere", "nor", "here"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(4));
    assert!(String::from_utf8_lossy(&out.stderr).starts_with("ryucad: merging nor"));
}

#[test]
fn git_install_registers_the_drivers_and_the_hook() {
    // Git's own config is the test's: a home of its own, no system file.
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let root = dir.path().join("project");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&root).unwrap();
    let run_in = |at: &Path, args: &[&str]| -> (i32, Value) {
        let out = Command::cargo_bin("ryucad")
            .unwrap()
            .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
            .args(args)
            .current_dir(at)
            .env("HOME", &home)
            .env("XDG_CONFIG_HOME", home.join(".config"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env_remove("GIT_CONFIG_GLOBAL")
            .env("RYUCAD_NO_DAEMON", "1")
            .env("RYUCAD_CONFIG_DIR", dir.path().join("config"))
            .env("RYUCAD_CACHE_DIR", dir.path().join("cache"))
            .output()
            .unwrap();
        let v: Value = serde_json::from_slice(&out.stdout).unwrap();
        (out.status.code().unwrap(), v)
    };
    let run = |args: &[&str]| run_in(&root, args);
    let codes = |v: &Value| -> Vec<String> {
        v["result"]["issues"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["code"].as_str().unwrap().to_owned())
            .collect()
    };
    let (code, v) = run(&["init"]);
    assert_eq!(code, 0, "{v}");
    assert!(v["result"].get("git").is_none(), "{v}");
    let attributes = fs::read_to_string(root.join(".gitattributes")).unwrap();
    assert!(
        attributes.contains("\nparts/**/*.json merge=ryucad diff=ryucad text eol=lf\n"),
        "{attributes}"
    );
    // Not a repository: nothing to register in, and nothing to report.
    let (code, v) = run(&["git", "install"]);
    assert_eq!(
        (code, v["error"]["code"].as_str()),
        (1, Some("not_a_git_repo"))
    );
    git(&root, &["init", "-q", "-b", "main"]);
    let (_, v) = run(&["doctor"]);
    assert_eq!(
        codes(&v),
        [
            "git_drivers_missing",
            "git_hook_missing",
            "git_hook_missing"
        ]
    );
    // The drivers in the user's config; the clone's own setup is per clone.
    let (code, v) = run(&["git", "install", "--global"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["result"]["scope"], "global");
    let config = &v["result"]["config"];
    assert!(
        config["diff.ryucad.textconv"]
            .as_str()
            .unwrap()
            .ends_with("' git textconv")
    );
    assert!(
        config["merge.ryucad.driver"]
            .as_str()
            .unwrap()
            .ends_with("' git merge-driver %O %A %B %P")
    );
    let global = fs::read_to_string(home.join(".gitconfig")).unwrap();
    assert!(global.contains("[diff \"ryucad\"]"), "{global}");
    assert!(global.contains("[merge \"ryucad\"]"), "{global}");
    // merge.renames stays the clone's: every other repository reads the
    // global config too.
    let (_, v) = run(&["doctor"]);
    assert_eq!(
        codes(&v),
        [
            "git_drivers_missing",
            "git_hook_missing",
            "git_hook_missing"
        ]
    );
    let message = v["result"]["issues"][0]["message"].as_str().unwrap();
    assert!(
        message.starts_with("merge.renames isn't false"),
        "{message}"
    );
    assert!(!global.contains("renames"), "{global}");
    // In the repository's own config: the drivers, renames off and the
    // hooks.
    fs::remove_file(home.join(".gitconfig")).unwrap();
    let (code, v) = run(&["git", "install"]);
    assert_eq!(
        (code, v["result"]["scope"].as_str()),
        (0, Some("local")),
        "{v}"
    );
    for h in ["pre-merge-commit", "pre-commit"] {
        assert_eq!(v["result"]["hooks"][h]["status"], "installed", "{h}");
    }
    let local = fs::read_to_string(root.join(".git/config")).unwrap();
    assert!(
        local.contains("textconv") && local.contains("merge-driver"),
        "{local}"
    );
    assert!(local.contains("renames = false"), "{local}");
    let hook = root.join(".git/hooks/pre-merge-commit");
    let script = fs::read_to_string(&hook).unwrap();
    assert_eq!(
        fs::read_to_string(root.join(".git/hooks/pre-commit")).unwrap(),
        script
    );
    assert!(script.ends_with("' merge status --hook\n"), "{script}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&hook).unwrap().permissions().mode() & 0o111,
            0o111
        );
    }
    let (_, v) = run(&["doctor"]);
    assert_eq!(v["result"]["healthy"], true, "{v}");
    // Someone else's hook is left alone, with the line to add.
    fs::write(&hook, "#!/bin/sh\necho mine\n").unwrap();
    let (code, v) = run(&["git", "install"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(
        v["result"]["hooks"]["pre-merge-commit"]["status"],
        "foreign"
    );
    assert_eq!(v["result"]["hooks"]["pre-commit"]["status"], "installed");
    assert!(
        v["result"]["hooks"]["pre-merge-commit"]["line"]
            .as_str()
            .unwrap()
            .ends_with("' merge status --hook || exit 1")
    );
    assert_eq!(fs::read_to_string(&hook).unwrap(), "#!/bin/sh\necho mine\n");
    let (_, v) = run(&["doctor"]);
    assert_eq!(codes(&v), ["git_hook_foreign"]);
    // A project made inside a repository sets the clone up as it starts.
    let other = dir.path().join("other");
    fs::create_dir_all(&other).unwrap();
    git(&other, &["init", "-q", "-b", "main"]);
    let (code, v) = run_in(&other, &["init"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(
        v["result"]["git"]["hooks"]["pre-commit"]["status"],
        "installed"
    );
    let (_, v) = run_in(&other, &["doctor"]);
    assert_eq!(v["result"]["healthy"], true, "{v}");
}

impl Pair {
    /// Runs git in both projects.
    fn git(&self, args: &[&str]) {
        git(&self.direct, args);
        git(&self.daemon, args);
    }
}

#[test]
fn diff_and_check_through_the_cli() {
    let p = Pair::new();
    p.ok(&["init"]);
    p.ok(&["part", "create", "p"]);
    p.ok(&[
        "feature", "add", "p", "box", "--id", "b", "--param", "x=10", "--param", "y=20", "--param",
        "z=5",
    ]);
    p.ok(&[
        "feature", "add", "p", "sphere", "--id", "c", "--param", "radius=1",
    ]);
    p.git(&["init", "-q", "-b", "main"]);
    // Registered in each repository, so the user's own config doesn't count.
    let installed = p.ok(&["git", "install"]);
    assert_eq!(installed["hooks"]["pre-commit"]["status"], "installed");
    p.git(&["add", "."]);
    p.git(&["commit", "-q", "-m", "start"]);
    let head = git(&p.direct, &["rev-parse", "HEAD"]).trim().to_owned();
    assert_eq!(p.ok(&["diff"])["parts"], serde_json::json!({}));
    p.ok(&["feature", "edit", "p", "b", "--param", "x=12"]);
    let d = p.ok(&["diff"]);
    assert_eq!(d["from"]["commit"], head.as_str());
    assert_eq!(
        d["parts"]["p"]["features"]["b"]["changes"][0],
        serde_json::json!({"at": "/params/x", "from": "10 mm", "to": "12 mm"})
    );
    let m = p.ok(&["diff", "--model", "--part", "p"]);
    let b = &m["parts"]["p"]["features"]["b"]["model"];
    assert_eq!(b["body"]["faces"]["changed"].as_array().unwrap().len(), 5);
    // The committed revision rebuilds, inspects and meshes as it was.
    let r = p.ok(&["rebuild", "--rev", "HEAD"]);
    assert_eq!(r["commit"], head.as_str());
    assert_eq!(r["parts"][0]["features"][0]["hash"], b["from"]["hash"]);
    let i = p.ok(&["inspect", "p", "b", "--rev", "HEAD"]);
    assert_eq!(i["bodies"][0]["bounds"]["max"][0], 0.01);
    let mesh = p.ok(&["mesh", "p", "c", "--rev", "HEAD", "--quality", "coarse"]);
    assert_eq!(mesh["commit"], head.as_str());
    // Check, and against a revision.
    let c = p.ok(&["check"]);
    assert_eq!(c["passed"], true, "{c}");
    let c = p.ok(&["check", "--against", "HEAD"]);
    assert_eq!(
        c["against"]["parts"]["p"]["features"]["b"]["status"],
        "changed"
    );
    p.ok(&[
        "feature",
        "add",
        "p",
        "torus",
        "--id",
        "t",
        "--param",
        "major_radius=1",
        "--param",
        "minor_radius=1",
    ]);
    let e = p.fails(&["check"], "check_failed", 1);
    assert_eq!(e["details"]["findings"][0]["code"], "feature_failed");
    assert_eq!(e["details"]["findings"][0]["feature"], "t");
    p.fails(&["diff", "--from", "nowhere"], "rev_not_found", 1);
    p.fails(&["rebuild", "--rev", "HEAD~5"], "rev_not_found", 1);
    p.fails(&["check", "--against", "nowhere"], "rev_not_found", 1);
}

/// #672: a parameter nothing reads is a warning `check` passes with, and
/// `diff` says a change to it reaches nothing, both ways.
/// #1293: a cut started 3 µm inside the plate's top leaves a skin that
/// `check` reports, naming the faces and the features that made them;
/// `check.thin_wall` moves the line and 0 turns it off.
#[test]
fn a_skin_microns_thick_is_found_by_check() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "p"]);
    let repro =
        serde_json::json!({"ops": [{"method": "part.ensure", "params": {"part": "p", "features": [
            {"id": "base", "type": "box", "params": {"x": "20 mm", "y": "20 mm", "z": "6 mm"}},
            {"id": "sk", "type": "sketch",
             "placement": {"origin": ["0 mm", "0 mm", "5.997 mm"], "x": [1, 0, 0], "z": [0, 0, 1]},
             "ops": [{"op": "add", "type": "point", "id": "c", "at": ["10 mm", "10 mm"]},
                     {"op": "add", "type": "circle", "id": "ci", "center": "c", "r": "3 mm"}]},
            {"id": "cut", "type": "extrude", "sketch": "sk",
             "extent": {"type": "blind", "length": "7 mm"}, "reverse": true, "operation": "cut"}
        ]}}]})
        .to_string();
    for root in [&p.direct, &p.daemon] {
        fs::write(root.join("repro.json"), &repro).unwrap();
    }
    p.ok(&["batch", "repro.json"]);
    let close = |c: &Value| -> Vec<Value> {
        c["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["code"] == "faces_too_close")
            .cloned()
            .collect()
    };
    let c = p.ok(&["check"]);
    assert_eq!(c["passed"], true, "{c}");
    let found = close(&c);
    assert_eq!(found.len(), 1, "{c}");
    assert_eq!(found[0]["kind"], "wall");
    // A threshold under the skin's 3 µm finds nothing; 0 is off.
    p.ok(&["config", "set", "check.thin_wall", "2 um"]);
    assert!(close(&p.ok(&["check"])).is_empty());
    p.ok(&["config", "set", "check.thin_wall", "0"]);
    assert!(close(&p.ok(&["check"])).is_empty());
    p.fails(
        &["config", "set", "check.thin_wall", "3 deg"],
        "invalid_setting",
        1,
    );
}

/// #1437's review: a bare number for `check.thin_wall` is in the
/// project's unit, through `config set` itself. 5 in a metre project is
/// 5 m, past the 10 mm cap; 20 in a micrometre project is 20 µm.
#[test]
fn a_bare_thin_wall_is_in_the_projects_unit() {
    let metres = Pair::new();
    metres.ok(&["init", "--unit", "m"]);
    let v = metres.fails(
        &["config", "set", "check.thin_wall", "5"],
        "invalid_setting",
        1,
    );
    assert_eq!(v["details"]["unit"], "m", "{v}");
    let microns = Pair::new();
    microns.ok(&["init", "--unit", "um"]);
    microns.ok(&["config", "set", "check.thin_wall", "20"]);
    let g = microns.ok(&["config", "get", "check.thin_wall"]);
    assert_eq!(
        (&g["value"], &g["default"]),
        (&serde_json::json!("20"), &serde_json::json!(false)),
        "{g}"
    );
}

/// #816: a cut inside a bore changes nothing. It builds with a
/// `feature_no_effect` warning, the join after it applies, `check`
/// passes with the warning, and the volume is the control's.
#[test]
fn a_cut_that_changes_nothing_warns_and_the_part_builds_on() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "demo"]);
    p.ok(&[
        "feature",
        "add",
        "demo",
        "cylinder",
        "--id",
        "base",
        "--param",
        "radius=20",
        "--param",
        "height=10",
    ]);
    let cut = |id: &'static str, r: &'static str| -> Vec<&'static str> {
        vec![
            "feature",
            "add",
            "demo",
            "cylinder",
            "--id",
            id,
            "--param",
            r,
            "--param",
            "height=14",
            "--origin",
            "0,0,-2",
            "--operation",
            "cut",
            "--target",
            "base",
        ]
    };
    p.ok(&cut("bore", "radius=6"));
    // Refused alone (#1944); written when said so.
    p.fails(&cut("redundant", "radius=5"), "operation_no_effect", 1);
    let mut said = cut("redundant", "radius=5");
    said.push("--allow-no-effect");
    let (code, v) = p.both_from("", &said);
    assert_eq!((code, &v["ok"]), (0, &Value::Bool(true)), "{v}");
    assert!(v.to_string().contains("feature_no_effect"), "{v}");
    p.ok(&[
        "feature",
        "add",
        "demo",
        "cylinder",
        "--id",
        "boss",
        "--param",
        "radius=4",
        "--param",
        "height=6",
        "--origin",
        "12,0,8",
        "--operation",
        "join",
        "--target",
        "base",
    ]);
    let c = p.ok(&["check"]);
    assert_eq!(c["passed"], true, "{c}");
    let found: Vec<&Value> = c["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["code"] == "feature_no_effect")
        .collect();
    assert_eq!(found.len(), 1, "{c}");
    assert_eq!(found[0]["feature"], "redundant", "{c}");
    // The files on disk rebuild ok, the warning in the report (#1944).
    let (code, rb) = p.both_from("", &["rebuild"]);
    assert_eq!((code, &rb["ok"]), (0, &Value::Bool(true)), "{rb}");
    assert!(rb.to_string().contains("feature_no_effect"), "{rb}");
    // The control's volume: the base less the bore, plus the boss's
    // 4 mm above the base's top (its other 2 mm lie in the base).
    let mass = p.ok(&["measure", "demo/base"]);
    let volume = mass["volume"]["m3"].as_f64().unwrap();
    let want =
        core::f64::consts::PI * (20.0 * 20.0 * 10.0 - 6.0 * 6.0 * 10.0 + 4.0 * 4.0 * 4.0) * 1e-9;
    assert!(
        (volume - want).abs() < 1e-6 * want,
        "{volume} != {want}: {mass}"
    );
}

#[test]
fn unused_parameters_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "heatsink"]);
    p.ok(&[
        "param",
        "set",
        "heatsink",
        "fin_n=9",
        "fin_h=30 mm",
        "fin_t=1.6 mm",
        "span=72 mm",
        "fin_k=fin_t * 2",
    ]);
    // The fin never reads `fin_t`.
    p.ok(&[
        "feature",
        "add",
        "heatsink",
        "box",
        "--id",
        "fin",
        "--param",
        "x=span",
        "--param",
        "y=fin_h",
        "--param",
        "z=span / (fin_n - 1)",
    ]);
    let c = p.ok(&["check"]);
    assert_eq!(c["passed"], true, "{c}");
    let unused: Vec<&Value> = c["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["code"] == "parameter_unused")
        .collect();
    assert_eq!(unused.len(), 1, "{c}");
    assert_eq!(
        (&unused[0]["severity"], &unused[0]["part"]),
        (&json!("warning"), &json!("heatsink"))
    );
    assert_eq!(
        unused[0]["parameters"],
        json!([{"name": "fin_k", "read_by": []}, {"name": "fin_t", "read_by": ["fin_k"]}])
    );
    let listed = p.ok(&["param", "list", "heatsink"]);
    let marked: Vec<&str> = listed["parameters"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["unused"] == true)
        .map(|r| r["name"].as_str().unwrap())
        .collect();
    assert_eq!(marked, ["fin_k", "fin_t"]);
    let doctor = p.ok(&["doctor"]);
    assert_eq!(doctor["healthy"], false, "{doctor}");
    // Committed, then `fin_t` changed on a branch: the change reaches
    // nothing.
    p.git(&["init", "-q", "-b", "main"]);
    p.ok(&["git", "install"]);
    p.git(&["add", "."]);
    p.git(&["commit", "-q", "-m", "start"]);
    p.git(&["switch", "-q", "-c", "fan-v2"]);
    p.ok(&["param", "set", "heatsink", "fin_t=1.2 mm"]);
    p.git(&["commit", "-q", "-am", "thinner fins"]);
    let d = p.ok(&["diff", "--from", "main", "--to", "fan-v2"]);
    assert_eq!(
        d["parts"]["heatsink"]["parameters"]["changed"],
        json!([{"name": "fin_t", "from": "1.6 mm", "to": "1.2 mm",
                "read_by": {"from": [], "to": []}, "unused": true}])
    );
    // A change the fin reads says so.
    p.ok(&["param", "set", "heatsink", "span=80 mm"]);
    let d = p.ok(&["diff"]);
    assert_eq!(
        d["parts"]["heatsink"]["parameters"]["changed"],
        json!([{"name": "span", "from": "72 mm", "to": "80 mm",
                "read_by": {"from": ["fin"], "to": ["fin"]}}])
    );
}

#[test]
fn merges_through_the_cli() {
    let p = Pair::new();
    p.ok(&["init"]);
    p.ok(&["part", "create", "p"]);
    p.ok(&[
        "feature", "add", "p", "box", "--id", "b", "--param", "x=10", "--param", "y=20", "--param",
        "z=5",
    ]);
    p.git(&["init", "-q", "-b", "main"]);
    p.ok(&["git", "install"]);
    p.git(&["add", "."]);
    p.git(&["commit", "-q", "-m", "start"]);
    p.fails(&["merge", "status"], "not_merging", 1);
    p.git(&["checkout", "-q", "-b", "theirs"]);
    p.ok(&["feature", "edit", "p", "b", "--param", "x=15"]);
    p.git(&["commit", "-q", "-am", "theirs"]);
    p.git(&["checkout", "-q", "main"]);
    p.ok(&["feature", "edit", "p", "b", "--param", "x=12"]);
    p.git(&["commit", "-q", "-am", "ours"]);
    for root in [&p.direct, &p.daemon] {
        let out = ryupdm::git_env::isolated()
            .args(["-c", "user.name=Test", "-c", "user.email=t@example.com"])
            .args(["merge", "--no-edit", "theirs"])
            .current_dir(root)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1));
    }
    let id = "parts/p/features/b.json#/params/x";
    let v = p.ok(&["merge", "status"]);
    assert_eq!(v["step"], "merge");
    assert_eq!(v["conflicts"][0]["id"], id);
    assert_eq!(v["conflicts"][0]["theirs"], "15 mm");
    p.fails(&["feature", "show", "p", "b"], "merge_conflict", 1);
    p.fails(&["merge", "resolve", id], "usage", 2);
    p.fails(
        &["merge", "resolve", "nowhere#", "--ours"],
        "conflict_not_found",
        1,
    );
    p.fails(
        &["merge", "resolve", id, "--theirs", "--expect", "0000"],
        "conflict",
        1,
    );
    let r = p.ok(&["merge", "resolve", id, "--value", "13 mm"]);
    assert_eq!(r["status"]["clean"], true);
    assert_eq!(r["status"]["unstaged"][0], "parts/p/features/b.json");
    let b = p.ok(&["feature", "show", "p", "b"]);
    assert_eq!(b["params"]["x"]["value"], "13 mm");
    // The daemon logged it: undo brings the conflict back.
    let (code, v) = p.run_in(&p.daemon, "", &["undo"]);
    assert_eq!(code, 0, "{v}");
    let (_, v) = p.run_in(&p.daemon, "", &["merge", "status"]);
    assert_eq!(v["result"]["conflicts"][0]["id"], id);
}

#[test]
fn manufacture_set_from_the_cli_and_undone() {
    let p = Pair::new();
    p.ok(&["init"]);
    p.ok(&["part", "create", "p"]);
    let v = p.ok(&[
        "manufacture",
        "set",
        "p",
        "--process",
        "cnc",
        "--material",
        "Aluminum 6061-T6",
        "--finish",
        "anodized",
    ]);
    assert_eq!(
        v["manufacture"],
        json!({"finish": "anodized", "material": "Aluminum 6061-T6", "process": "cnc"})
    );
    p.fails(
        &["manufacture", "set", "p", "--process", "laser"],
        "invalid_param",
        1,
    );
    let v = p.ok(&["manufacture", "set", "p", "--finish", ""]);
    assert_eq!(v["manufacture"]["finish"], Value::Null);
    // The daemon logged it: one undo takes the last write back.
    let (code, u) = p.run_in(&p.daemon, "", &["undo"]);
    assert_eq!(code, 0, "{u}");
    let text = fs::read_to_string(p.daemon.join("parts/p/manufacture.json")).unwrap();
    assert!(text.contains("\"finish\": \"anodized\""), "{text}");
    // A method undoes as any field does.
    let (code, v) = p.run_in(
        &p.daemon,
        "",
        &["manufacture", "set", "p", "--method", "turned"],
    );
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["result"]["manufacture"]["method"], "turned");
    let (code, u) = p.run_in(&p.daemon, "", &["undo"]);
    assert_eq!(code, 0, "{u}");
    let back = fs::read_to_string(p.daemon.join("parts/p/manufacture.json")).unwrap();
    assert_eq!(back, text);
}

#[test]
fn manufacture_package_from_the_cli_is_the_same_bytes_both_ways() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    // One project ID both ways, so revisions and the summaries agree.
    p.write(
        "ryucad.json",
        "{\n  \"default_unit\": \"mm\",\n  \"format\": 2,\n  \"kind\": \"ryucad.project\",\n  \"project\": \"0123456789abcdef0123456789abcdef\"\n}\n",
    );
    p.ok(&["part", "create", "housing"]);
    p.ok(&[
        "feature", "add", "housing", "box", "--id", "b", "--param", "x=30", "--param", "y=30",
        "--param", "z=20",
    ]);
    p.ok(&["props", "set", "housing", "number=300-0001"]);
    p.ok(&[
        "manufacture",
        "set",
        "housing",
        "--material",
        "PLA",
        "--colour",
        "white",
    ]);
    let v = p.ok(&[
        "manufacture",
        "package",
        "housing",
        "--for",
        "jlc3dp",
        "--quantity",
        "5",
    ]);
    assert_eq!(v["file_name"], "300-0001-working-jlc3dp.zip");
    assert_eq!(v["warnings"][0]["code"], "manufacture_unreleased");
    let zip = fs::read(p.direct.join("300-0001-working-jlc3dp.zip")).unwrap();
    assert_eq!(
        zip,
        fs::read(p.daemon.join("300-0001-working-jlc3dp.zip")).unwrap()
    );
    // --out, again the same bytes.
    p.ok(&[
        "manufacture",
        "package",
        "housing",
        "--for",
        "jlc3dp",
        "--quantity",
        "5",
        "--out",
        "h.zip",
    ]);
    assert_eq!(fs::read(p.daemon.join("h.zip")).unwrap(), zip);
    p.fails(
        &[
            "manufacture",
            "package",
            "housing",
            "--for",
            "jlc3dp",
            "--process",
            "cnc",
        ],
        "invalid_param",
        1,
    );
    // A plate with a boss is no sheet at all; the housing, a flat sheet to
    // the recognizer, would be taken as one (Task 11's narrowed D10).
    p.ok(&["part", "create", "bossed"]);
    p.ok(&[
        "feature", "add", "bossed", "box", "--id", "blk", "--param", "x=40", "--param", "y=30",
        "--param", "z=2",
    ]);
    p.ok(&[
        "feature",
        "add",
        "bossed",
        "cylinder",
        "--id",
        "boss",
        "--param",
        "radius=3",
        "--param",
        "height=10",
        "--origin",
        "20,15,0",
        "--operation",
        "join",
        "--target",
        "blk",
    ]);
    p.fails(
        &[
            "manufacture",
            "package",
            "bossed",
            "--for",
            "jlccnc",
            "--process",
            "sheet_metal",
        ],
        "manufacture_not_sheet",
        1,
    );
}

#[test]
fn pdm_settings_and_properties_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init"]);
    p.ok(&["part", "create", "a"]);
    p.ok(&["part", "create", "b"]);
    let c = p.ok(&["pdm", "config"]);
    assert_eq!(
        (&c["configured"], &c["revisions"]),
        (&json!(false), &json!("letters"))
    );
    // Both projects get one ID, so the two ways answer alike; pdm init
    // keeps an ID a project has.
    let id = "0123456789abcdef0123456789abcdef";
    p.write(
        "ryucad.json",
        &format!(
            "{{\n  \"default_unit\": \"mm\",\n  \"format\": 2,\n  \"kind\": \"ryucad.project\",\n  \"project\": \"{id}\"\n}}\n"
        ),
    );
    let c = p.ok(&["pdm", "init"]);
    assert_eq!(
        (&c["configured"], &c["project"]),
        (&json!(true), &json!(id))
    );
    let c = p.ok(&[
        "pdm",
        "configure",
        "--pattern",
        r"\d{3}-\d{4}",
        "--property",
        r#"finish={"type":"enum","values":["bare","red"]}"#,
        "--property",
        r#"count={"type":"integer","revising":false}"#,
        "--expect",
        c["project_revision"].as_str().unwrap(),
    ]);
    assert_eq!(c["properties"]["count"]["revising"], false);
    let c = p.ok(&["pdm", "configure", "--bump", "pr"]);
    assert_eq!(c["dependencies"], json!({"bump": "pr"}));
    let c = p.ok(&["pdm", "configure", "--bump", "none"]);
    assert_eq!(c["dependencies"], json!({"bump": "none"}));
    let v = p.ok(&[
        "props",
        "set",
        "a",
        "number=100-0001",
        "count=3",
        "finish=bare",
    ]);
    let count = v["properties"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["name"] == "count")
        .unwrap();
    assert_eq!(count["value"], 3);
    let shown = p.ok(&["props", "show", "a"]);
    assert_eq!(shown, v);
    p.fails(
        &["props", "set", "b", "number=100-0001"],
        "part_number_duplicate",
        1,
    );
    p.fails(&["props", "set", "b", "colour=red"], "property_unknown", 1);
    p.fails(&["props", "set", "b", "finish=blue"], "property_invalid", 1);
    p.fails(&["props", "set", "b", "number=1"], "part_number_invalid", 1);
    p.fails(&["props", "set", "b"], "usage", 2);
    p.fails(
        &["pdm", "configure", "--property", "x={not json"],
        "usage",
        2,
    );
    p.fails(
        &["pdm", "configure", "--remove-property", "count"],
        "property_unknown",
        1,
    );
    p.fails(
        &["props", "set", "a", "count=4", "--expect", "0000"],
        "conflict",
        1,
    );
    p.ok(&["props", "set", "a", "count="]);
    assert_eq!(p.ok(&["check"])["passed"], true);
    // The daemon logged the last write: undo puts count back.
    let (code, v) = p.run_in(&p.daemon, "", &["undo"]);
    assert_eq!(code, 0, "{v}");
    let (_, v) = p.run_in(&p.daemon, "", &["props", "show", "a"]);
    assert!(
        v["result"]["properties"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["name"] == "count" && x["value"] == 3),
        "{v}"
    );
    // A released part's ID can't come back.
    fs::create_dir_all(p.direct.join("releases/old")).unwrap();
    fs::create_dir_all(p.daemon.join("releases/old")).unwrap();
    p.write("releases/old/A.json", "{}");
    p.fails(&["part", "create", "old"], "part_id_retired", 1);
    p.fails(
        &["pdm", "configure", "--revisions", "numeric"],
        "revision_scheme_locked",
        1,
    );
}

#[test]
fn solids_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "p"]);
    let unit = ["--param", "x=10", "--param", "y=10", "--param", "z=10"];
    let mut base = vec!["feature", "add", "p", "box", "--id", "a"];
    base.extend(unit);
    p.ok(&base);
    // A drilled hole through all of a, sketched on its bottom.
    p.ok(&["feature", "add", "p", "sketch", "--id", "s"]);
    let ops = r#"[
        {"op": "add", "type": "point", "at": [5, 5]},
        {"op": "add", "type": "fix", "a": "p1"},
        {"op": "add", "type": "circle", "center": "p1", "r": 2},
        {"op": "add", "type": "radius", "a": "ci1", "value": "2 mm"}
    ]"#;
    p.ok(&["sketch", "edit", "p", "s", ops]);
    let hole = p.ok(&[
        "feature",
        "add",
        "p",
        "extrude",
        "--id",
        "h",
        "--sketch",
        "s",
        "--operation",
        "cut",
        "--extent",
        "through_all",
    ]);
    assert_eq!(hole["feature"]["targets"], serde_json::json!(["a"]));
    assert_eq!(
        hole["feature"]["extent"],
        serde_json::json!({"type": "through_all"})
    );
    // A second solid, joined to the first by a boolean.
    let mut second = vec![
        "feature", "add", "p", "box", "--id", "b", "--origin", "10,0,0",
    ];
    second.extend(unit);
    p.ok(&second);
    p.fails(
        &[
            "feature",
            "add",
            "p",
            "box",
            "--id",
            "j",
            "--operation",
            "join",
            "--param",
            "x=1",
            "--param",
            "y=1",
            "--param",
            "z=1",
        ],
        "invalid_param",
        1,
    );
    let u = p.ok(&[
        "feature", "add", "p", "boolean", "--id", "u", "--op", "unite", "--target", "a", "--tool",
        "b",
    ]);
    assert_eq!(u["feature"]["target"], "a");
    assert_eq!(u["feature"]["tools"], serde_json::json!(["b"]));
    p.ok(&["rebuild", "p"]);
    // b is the boolean's now.
    let e = p.fails(
        &[
            "feature",
            "add",
            "p",
            "box",
            "--id",
            "late",
            "--operation",
            "cut",
            "--target",
            "b",
            "--param",
            "x=1",
            "--param",
            "y=1",
            "--param",
            "z=1",
        ],
        "body_consumed",
        1,
    );
    assert_eq!(e["details"]["consumed_by"], "u");
    // Through all both ways from the sketch.
    p.ok(&["feature", "edit", "p", "h", "--both"]);
    let show = p.ok(&["feature", "show", "p", "h"]);
    assert_eq!(
        show["extent"],
        serde_json::json!({"type": "through_all", "both": true})
    );
    p.ok(&["rebuild", "p"]);
}

#[test]
fn blends_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "p"]);
    p.ok(&[
        "feature", "add", "p", "box", "--id", "b", "--param", "x=20", "--param", "y=10", "--param",
        "z=5",
    ]);
    let body = p.ok(&["inspect", "p", "b"])["bodies"][0].clone();
    let vertex = |want| named(&body, "vertices", |v| at(&v["point"], want));
    let edge = |a: [f64; 3], b: [f64; 3]| {
        let (a, b) = (vertex(a), vertex(b));
        let n = named(&body, "edges", |e| {
            (e["start"] == a.as_str() && e["end"] == b.as_str())
                || (e["start"] == b.as_str() && e["end"] == a.as_str())
        });
        format!("p/b/{n}")
    };
    let up = edge([0.02, 0.01, 0.0], [0.02, 0.01, 0.005]);
    let front = edge([0.0, 0.0, 0.005], [0.02, 0.0, 0.005]);
    let top = named(&body, "faces", |f| {
        let sign = if f["reversed"] == true { -1.0 } else { 1.0 };
        f["surface"]["frame"]["z"][2].as_f64().unwrap() * sign == 1.0
    });
    let top = format!("p/b/{top}");
    let f = p.ok(&[
        "feature", "add", "p", "fillet", "--id", "f", "--radius", "1", "--edge", &up,
    ]);
    assert_eq!(f["feature"]["groups"][0]["edges"], serde_json::json!([up]));
    p.ok(&[
        "feature",
        "edit",
        "p",
        "f",
        "--radius",
        "2 mm",
        "--propagate",
        "false",
    ]);
    let show = p.ok(&["feature", "show", "p", "f"]);
    assert_eq!(show["groups"][0]["radius"]["value"], "2 mm");
    assert_eq!(show["propagate"], false);
    let c = p.ok(&[
        "feature",
        "add",
        "p",
        "chamfer",
        "--id",
        "c",
        "--form",
        "distances",
        "--d1",
        "0.5",
        "--d2",
        "1",
        "--face",
        &top,
        "--edge",
        &front,
    ]);
    assert_eq!(c["feature"]["groups"][0]["face"], top);
    p.ok(&["rebuild", "p"]);
    // Several sizes in one fillet, clear of the others.
    let bottom = edge([0.0, 0.0, 0.0], [0.02, 0.0, 0.0]);
    let back = edge([0.0, 0.01, 0.0], [0.0, 0.01, 0.005]);
    let groups = format!(
        r#"[{{"radius": "0.4 mm", "edges": ["{bottom}"]}}, {{"radius": "0.5 mm", "edges": ["{back}"]}}]"#
    );
    let g = p.ok(&[
        "feature", "add", "p", "fillet", "--id", "g", "--after", "b", "--groups", &groups,
    ]);
    assert_eq!(g["feature"]["groups"][1]["radius"]["value"], "0.5 mm");
    p.ok(&["rebuild", "p"]);
    p.fails(
        &["feature", "edit", "p", "g", "--radius", "2"],
        "invalid_param",
        1,
    );
    p.fails(
        &["feature", "add", "p", "fillet", "--groups", "{}"],
        "usage",
        2,
    );
    // The corner edge is the fillet's now.
    let e = p.fails(
        &["feature", "add", "p", "chamfer", "--d", "1", "--edge", &up],
        "reference_unresolved",
        1,
    );
    assert_eq!(e["details"]["removed_by"], "f");
    p.fails(&["feature", "delete", "p", "b"], "has_dependents", 1);
}

#[test]
fn packages_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init"]);
    p.ok(&["part", "create", "bracket"]);
    p.ok(&[
        "feature", "add", "bracket", "box", "--id", "b", "--param", "x=40", "--param", "y=20",
        "--param", "z=5",
    ]);
    // One ID for both projects, so the two ways write the same packages.
    p.write(
        "ryucad.json",
        "{\n  \"default_unit\": \"mm\",\n  \"format\": 2,\n  \"kind\": \"ryucad.project\",\n  \"project\": \"0123456789abcdef0123456789abcdef\"\n}\n",
    );
    p.ok(&["props", "set", "bracket", "number=100-0042"]);
    p.ok(&["drawing", "create", "bracket", "d", "--views", "standard"]);
    p.fails(
        &["pdm", "configure", "--package-formats", "step,stl"],
        "packages_format_unknown",
        1,
    );
    p.ok(&[
        "pdm",
        "configure",
        "--package-formats",
        "step,pdf,dxf,render",
    ]);
    p.git(&["init", "-q", "-b", "main"]);
    p.git(&["add", "."]);
    p.git(&["commit", "-q", "-m", "start"]);
    p.fails(&["release", "package", "bracket"], "label_not_found", 1);
    p.ok(&["release", "propose", "bracket"]);
    p.fails(
        &["release", "package", "bracket", "--label", "A"],
        "label_not_official",
        1,
    );
    p.git(&["add", "."]);
    p.git(&["commit", "-q", "-m", "release A"]);
    let v = p.ok(&["release", "package", "bracket", "--out", "a.zip"]);
    let paths: Vec<&str> = v["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["path"].as_str().unwrap())
        .collect();
    assert_eq!(
        paths,
        [
            "drawings/d-s1.dxf",
            "drawings/d.pdf",
            "record.json",
            "render/iso.png",
            "step/100-0042-A.step"
        ]
    );
    assert_eq!(v["file_name"], "100-0042-A.zip");
    // The same package both ways, byte for byte, and again.
    let zip = fs::read(p.direct.join("a.zip")).unwrap();
    assert_eq!(zip, fs::read(p.daemon.join("a.zip")).unwrap());
    p.ok(&["release", "package", "bracket"]);
    assert_eq!(zip, fs::read(p.daemon.join("100-0042-A.zip")).unwrap());
    let v = p.ok(&["release", "package", "verify", "a.zip", "--rebuild"]);
    assert_eq!(
        (&v["verdict"], &v["rebuilt"], &v["tag"]["status"]),
        (&json!("unattested"), &json!(true), &json!("missing"))
    );
    let listed = p.ok(&["release", "list", "bracket"]);
    assert_eq!(listed["records"][0]["package"], json!({"tag": "missing"}));
    // A byte changed in a file is named.
    let (m, mut files) = ryupdm::package::verify::files(&zip).unwrap();
    files[0].1.push(b'\n');
    let bad = ryupdm::package::archive(&m, &files).unwrap();
    fs::write(p.direct.join("bad.zip"), &bad).unwrap();
    fs::write(p.daemon.join("bad.zip"), &bad).unwrap();
    let e = p.fails(
        &["release", "package", "verify", "bad.zip"],
        "package_invalid",
        1,
    );
    assert_eq!(e["details"]["clause"], "file_changed");
    // As a folder, outside the project; never inside it.
    let e = p.fails(
        &["release", "package", "bracket", "--out", "folder/"],
        "invalid_param",
        1,
    );
    assert_eq!(e["details"]["param"], "out");
    assert!(!p.daemon.join("folder").exists());
    let out = tempfile::tempdir().unwrap();
    let folder = format!("{}/", out.path().join("folder").display());
    p.ok(&["release", "package", "bracket", "--out", &folder]);
    assert!(out.path().join("folder/step/100-0042-A.step").is_file());
}

#[test]
fn releases_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init"]);
    p.ok(&["part", "create", "p"]);
    p.ok(&[
        "feature", "add", "p", "box", "--id", "b", "--param", "x=10", "--param", "y=20", "--param",
        "z=5",
    ]);
    // One ID for both projects, so the two ways write the same records.
    p.write(
        "ryucad.json",
        "{\n  \"default_unit\": \"mm\",\n  \"format\": 2,\n  \"kind\": \"ryucad.project\",\n  \"project\": \"0123456789abcdef0123456789abcdef\"\n}\n",
    );
    p.ok(&["props", "set", "p", "number=100"]);
    p.fails(&["release", "propose", "p"], "not_a_git_repo", 1);
    p.git(&["init", "-q", "-b", "main"]);
    p.ok(&["git", "install"]);
    p.git(&["add", "."]);
    p.git(&["commit", "-q", "-m", "start"]);
    let v = p.ok(&["release", "list"]);
    assert_eq!(
        (&v["branch"]["name"], &v["parts"][0]["text"]),
        (&json!("main"), &json!("in work"))
    );
    let v = p.ok(&["release", "propose", "p", "--note", "first"]);
    assert_eq!(
        (&v["path"], &v["record"]["note"]),
        (&json!("releases/p/A.json"), &json!("first"))
    );
    p.fails(&["release", "propose", "p"], "release_pending", 1);
    let dry = p.ok(&["release", "propose", "p", "--dry-run"]);
    assert_eq!(
        (&dry["ready"], &dry["problems"][0]["code"]),
        (&json!(false), &json!("release_pending"))
    );
    p.fails(&["release", "obsolete", "p", "A"], "release_pending", 1);
    assert_eq!(p.ok(&["release", "check"])["findings"], json!([]));
    p.git(&["add", "."]);
    p.git(&["commit", "-q", "-m", "release p A"]);
    p.fails(&["release", "propose", "p"], "nothing_to_release", 1);
    let v = p.ok(&["release", "list", "p"]);
    assert_eq!(
        (
            &v["records"][0]["status"],
            &v["records"][0]["tag"]["status"]
        ),
        (&json!("official"), &json!("missing"))
    );
    let v = p.ok(&["release", "check"]);
    assert_eq!(v["findings"][0]["code"], "release_tag_missing");
    let v = p.ok(&["release", "sync"]);
    assert_eq!(v["created"][0]["tag"], "ryupdm/p/A");
    let v = p.ok(&["release", "check", "--results"]);
    assert_eq!((&v["schema"], &v["findings"]), (&json!(1), &json!([])));
    assert_eq!(p.ok(&["props", "show", "p"])["state"]["text"], "released A");
    // The same from a folder below, and from one outside the project (#2270).
    for root in [&p.direct, &p.daemon] {
        let at = root.to_str().unwrap();
        for (from, dir) in [("parts", vec![]), ("..", vec!["-C", at])] {
            let say = |args: &[&str]| {
                let args: Vec<&str> = dir.iter().chain(args).copied().collect();
                p.run_in(root, from, &args).1["result"].clone()
            };
            assert_eq!(say(&["release", "check"])["findings"], json!([]), "{from}");
            assert_eq!(say(&["props", "show", "p"])["state"]["text"], "released A");
        }
    }
    // An edit is work towards B; a stale proposal fails the checks.
    p.ok(&["feature", "edit", "p", "b", "--param", "x=12"]);
    assert_eq!(p.ok(&["props", "show", "p"])["state"]["text"], "A modified");
    p.ok(&["release", "propose", "p"]);
    p.ok(&["feature", "edit", "p", "b", "--param", "x=13"]);
    let e = p.fails(&["release", "check"], "check_failed", 1);
    assert_eq!(e["details"]["findings"][0]["code"], "release_stale");
    let e = p.fails(&["check"], "check_failed", 1);
    assert!(
        e["details"]["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["code"] == "release_stale" && f["source"] == "release")
    );
    fs::remove_file(p.direct.join("releases/p/B.json")).unwrap();
    fs::remove_file(p.daemon.join("releases/p/B.json")).unwrap();
    p.fails(&["release", "obsolete", "p", "B"], "invalid_param", 1);
    let v = p.ok(&["release", "obsolete", "p", "A", "--note", "replaced by q"]);
    assert_eq!(v["path"], "releases/p/A.obsolete.json");
    // The daemon logged it: undo takes the record away, redo puts it back.
    let (code, v) = p.run_in(&p.daemon, "", &["undo"]);
    assert_eq!(code, 0, "{v}");
    assert!(!p.daemon.join("releases/p/A.obsolete.json").exists());
    let (code, v) = p.run_in(&p.daemon, "", &["redo"]);
    assert_eq!(code, 0, "{v}");
    assert!(p.daemon.join("releases/p/A.obsolete.json").exists());
}

#[test]
fn approvals_from_the_cli() {
    use ryupdm::attest::*;
    let p = Pair::new();
    p.ok(&["init"]);
    p.ok(&["part", "create", "p"]);
    p.ok(&[
        "feature", "add", "p", "box", "--id", "b", "--param", "x=10", "--param", "y=20", "--param",
        "z=5",
    ]);
    p.write(
        "ryucad.json",
        "{\n  \"default_unit\": \"mm\",\n  \"format\": 2,\n  \"kind\": \"ryucad.project\",\n  \"project\": \"0123456789abcdef0123456789abcdef\"\n}\n",
    );
    p.ok(&["props", "set", "p", "number=100"]);
    p.git(&["init", "-q", "-b", "main"]);
    p.ok(&["git", "install"]);
    let approvals = json!({"keys": {test_key_id(): hex(&public_key(&TEST_SEED))},
                           "rules": [{"count": 1, "from": ["alice"], "parts": ["*"]}]});
    let text = approvals.to_string();
    p.fails(
        &[
            "pdm",
            "configure",
            "--approvals",
            r#"{"rules":[{"count":2,"from":["alice"],"parts":["*"]}]}"#,
        ],
        "approval_rule_invalid",
        1,
    );
    let v = p.ok(&["pdm", "configure", "--approvals", &text]);
    assert_eq!(v["approvals"], approvals);
    // Logged: undo takes the rules out, redo puts them back.
    let (code, _) = p.run_in(&p.daemon, "", &["undo"]);
    assert_eq!(code, 0);
    assert!(
        !fs::read_to_string(p.daemon.join("ryupdm.json"))
            .unwrap_or_default()
            .contains("approvals")
    );
    let (code, _) = p.run_in(&p.daemon, "", &["redo"]);
    assert_eq!(code, 0);
    p.git(&["add", "."]);
    p.git(&["commit", "-q", "-m", "start, with rules"]);
    let v = p.ok(&["release", "propose", "p"]);
    assert_eq!(v["approval"]["rules"][0]["from"], json!(["alice"]));
    p.git(&["add", "."]);
    p.git(&["commit", "-q", "-m", "release p A"]);
    let v = p.ok(&["release", "check"]);
    assert_eq!(v["findings"][0]["code"], "release_attestation_missing");
    let v = p.ok(&["release", "sync"]);
    assert_eq!(v["left_to_service"][0]["tag"], "ryupdm/p/A");
    // The service's tag, the same in both projects (their commits match).
    let list = p.ok(&["release", "list", "p"]);
    let official = list["records"][0]["commit"].as_str().unwrap().to_owned();
    let bytes = fs::read(p.direct.join("releases/p/A.json")).unwrap();
    let a = Attestation {
        approvals: vec![Approval {
            at: "2026-11-02T09:14:03Z".into(),
            commit: official.clone(),
            github: User {
                id: 1,
                login: "alice".into(),
            },
            review: 1,
            via: vec![],
            by_self: false,
        }],
        commit: official.clone(),
        label: "A".into(),
        missing: vec![],
        outcome: Outcome::Approved,
        part: ryucad::doc::id::Id::parse("p", "part").unwrap(),
        project: ryucad::doc::id::ProjectId::parse("0123456789abcdef0123456789abcdef").unwrap(),
        proposed_by: User {
            id: 2,
            login: "dana".into(),
        },
        pull: Some(Pull {
            number: 1,
            repo: "acme/widgets".into(),
        }),
        record: blake3::hash(&bytes).to_hex().to_string(),
        record_kind: ryupdm::attest::RecordKind::Release,
        rules: vec![ryupdm::approvals::Rule {
            priority: vec![],
            parts: vec!["*".into()],
            count: 1,
            from: vec!["alice".into()],
        }],
        rules_at: list["records"][0]["approval"]["rules_at"]
            .as_str()
            .unwrap()
            .to_owned(),
        signed_at: "2026-11-02T09:20:11Z".into(),
    };
    p.write(".git/ATTEST_MSG", &sign(&a, &TEST_SEED));
    p.git(&[
        "tag",
        "-a",
        "--cleanup=verbatim",
        "-F",
        ".git/ATTEST_MSG",
        "ryupdm/p/A",
        &official,
    ]);
    let v = p.ok(&["release", "list", "p"]);
    assert_eq!(
        v["records"][0]["approval"]["approvers"][0]["login"],
        "alice"
    );
    assert_eq!(p.ok(&["release", "check"])["findings"], json!([]));
    p.ok(&["check"]);
    // The test key revoked at the tip: A stays official, its approvals lose
    // their proof, and that is a warning, which `check` doesn't fail on.
    let revoked = json!({"keys": {test_key_id(): {"key": hex(&public_key(&TEST_SEED)),
                                                   "revoked": "2026-11-10"}},
                         "rules": [{"count": 1, "from": ["alice"], "parts": ["*"]}]});
    p.ok(&["pdm", "configure", "--approvals", &revoked.to_string()]);
    p.git(&["add", "."]);
    p.git(&["commit", "-q", "-m", "revoke the test key"]);
    let v = p.ok(&["release", "list", "p"]);
    let a = &v["records"][0]["approval"];
    assert_eq!(
        (&a["status"], &a["key"], &a["revoked"]),
        (
            &json!("revoked"),
            &json!(test_key_id()),
            &json!("2026-11-10")
        )
    );
    let v = p.ok(&["release", "check"]);
    assert_eq!(
        (&v["findings"][0]["code"], &v["findings"][0]["severity"]),
        (&json!("release_attestation_revoked"), &json!("warning"))
    );
    p.ok(&["check"]);
}

#[test]
fn pdm_in_diff_and_through_textconv() {
    let p = Pair::new();
    p.ok(&["init"]);
    p.ok(&["part", "create", "p"]);
    p.ok(&[
        "feature", "add", "p", "box", "--id", "b", "--param", "x=10", "--param", "y=20", "--param",
        "z=5",
    ]);
    p.write(
        "ryucad.json",
        "{\n  \"default_unit\": \"mm\",\n  \"format\": 2,\n  \"kind\": \"ryucad.project\",\n  \"project\": \"0123456789abcdef0123456789abcdef\"\n}\n",
    );
    p.ok(&["props", "set", "p", "number=100"]);
    p.git(&["init", "-q", "-b", "main"]);
    p.git(&["add", "."]);
    p.git(&["commit", "-q", "-m", "start"]);
    p.ok(&["release", "propose", "p"]);
    p.ok(&["props", "set", "p", "name=Pin"]);
    let v = p.ok(&["diff"]);
    assert_eq!(
        v["parts"]["p"]["pdm"],
        json!({"properties": {"name": {"revising": false, "to": "Pin"}},
               "records": {"added": [{"label": "A", "kind": "release"}],
                           "removed": [], "changed": []},
               "state": {"from": "in work", "to": "in work, A proposed"}})
    );
    // Git's own diff reads the record and the properties by value.
    let root = &p.direct;
    git(root, &["add", "."]);
    let bin = assert_cmd::cargo::cargo_bin("ryucad");
    let bin = bin.to_str().unwrap().replace('\\', "/");
    let driver = format!("diff.ryucad.textconv='{bin}' git textconv");
    fs::write(root.join(".gitattributes"), "*.json diff=ryucad\n").unwrap();
    let diff = git(
        root,
        &["-c", &driver, "diff", "--cached", "--no-color", "-U0"],
    );
    assert!(diff.contains("\n+name = Pin\n"), "{diff}");
    assert!(diff.contains("\n+ryupdm.release (format 1)\n"), "{diff}");
    assert!(diff.contains("\n+released_by = "), "{diff}");
    assert!(diff.contains("\n+\n+results.b = "), "{diff}");
}

#[test]
fn renders_a_committed_revision() {
    let p = Pair::new();
    p.ok(&["init"]);
    p.ok(&["part", "create", "p"]);
    p.ok(&[
        "feature", "add", "p", "box", "--id", "b", "--param", "x=10", "--param", "y=10", "--param",
        "z=10",
    ]);
    p.git(&["init", "-q", "-b", "main"]);
    p.git(&["add", "."]);
    p.git(&["commit", "-q", "-m", "start"]);
    let head = git(&p.direct, &["rev-parse", "HEAD"]).trim().to_owned();
    let before = p.ok(&["render", "--out", "head.png", "--size", "160x120"]);
    p.ok(&["feature", "edit", "p", "b", "--param", "x=30"]);
    let r = p.ok(&[
        "render", "--out", "rev.png", "--size", "160x120", "--rev", "HEAD",
    ]);
    assert_eq!(r["commit"], head.as_str());
    assert_eq!(r["camera"], before["camera"]);
    assert_eq!(
        pixels(&p.direct.join("rev.png")),
        pixels(&p.direct.join("head.png"))
    );
    assert_eq!(
        pixels(&p.direct.join("rev.png")),
        pixels(&p.daemon.join("rev.png"))
    );
    // Framed together, both renders share one camera, whatever changed.
    let a = p.ok(&[
        "render", "--out", "a.png", "--rev", "HEAD", "--frame", "working",
    ]);
    let b = p.ok(&["render", "--out", "b.png", "--frame", "HEAD"]);
    assert_eq!(a["camera"], b["camera"]);
    assert_ne!(a["camera"], before["camera"]);
    p.fails(
        &["render", "--out", "x.png", "--frame", "nowhere"],
        "rev_not_found",
        1,
    );
    let c = p.ok(&[
        "render",
        "--out",
        "c.png",
        "--size",
        "160x120",
        "--compare",
        "HEAD",
    ]);
    assert_eq!(
        c["compare"],
        serde_json::json!({"rev": "HEAD", "commit": head})
    );
    let (_, _, px) = pixels(&p.direct.join("c.png"));
    // The box's changed faces in the compare's orange.
    assert!(
        px.chunks(4).any(|q| q[0] > 200 && q[1] > 120 && q[2] < 90),
        "changed orange"
    );
    assert_eq!(
        pixels(&p.direct.join("c.png")),
        pixels(&p.daemon.join("c.png"))
    );
    // Against itself, nothing differs: the render is the plain one.
    let same = p.ok(&[
        "render",
        "--out",
        "s.png",
        "--size",
        "160x120",
        "--compare",
        "working",
    ]);
    let plain = p.ok(&["render", "--out", "w.png", "--size", "160x120"]);
    assert_eq!(same["camera"], plain["camera"]);
    assert_eq!(
        pixels(&p.direct.join("s.png")),
        pixels(&p.direct.join("w.png"))
    );
    // A solid only the working files have is new as a whole; a solid only
    // the revision has is a red ghost.
    p.ok(&[
        "feature", "add", "p", "sphere", "--id", "s", "--param", "radius=4", "--origin", "40,0,0",
    ]);
    let n = p.ok(&[
        "render",
        "--out",
        "n.png",
        "--size",
        "200x120",
        "--compare",
        "HEAD",
    ]);
    assert_eq!(n["compare"]["rev"], "HEAD");
    let (_, _, px) = pixels(&p.direct.join("n.png"));
    assert!(
        px.chunks(4).any(|q| q[1] > 150 && q[0] < 120 && q[2] < 120),
        "new green"
    );
    let back = p.ok(&[
        "render",
        "--out",
        "r.png",
        "--size",
        "200x120",
        "--rev",
        "HEAD",
        "--compare",
        "working",
    ]);
    assert_eq!(back["commit"], head.as_str());
    // The ghost is translucent: red over the background's grey, its blue
    // near its green (the compare's orange has little blue).
    let (_, _, px) = pixels(&p.direct.join("r.png"));
    assert!(
        px.chunks(4).any(|q| {
            let (r, g, b) = (i32::from(q[0]), i32::from(q[1]), i32::from(q[2]));
            r > g + 20 && b > 120 && (g - b).abs() < 12
        }),
        "removed red ghost"
    );
    assert_eq!(
        pixels(&p.direct.join("r.png")),
        pixels(&p.daemon.join("r.png"))
    );
    // A camera given explicitly isn't framed.
    p.fails(
        &[
            "render", "--out", "x.png", "--frame", "HEAD", "--of", "agent",
        ],
        "usage",
        2,
    );
    p.fails(
        &["render", "--out", "x.png", "--compare", "nowhere"],
        "rev_not_found",
        1,
    );
    p.fails(
        &["render", "--out", "x.png", "--rev", "nowhere"],
        "rev_not_found",
        1,
    );
}

#[test]
fn outputs_carry_their_schema() {
    let p = Pair::new();
    p.ok(&["init"]);
    p.ok(&["part", "create", "p"]);
    p.ok(&[
        "feature", "add", "p", "sphere", "--id", "s", "--param", "radius=1",
    ]);
    p.git(&["init", "-q", "-b", "main"]);
    p.git(&["add", "."]);
    p.git(&["commit", "-q", "-m", "start"]);
    for args in [
        &["diff"][..],
        &["inspect", "p"],
        &["mesh", "p"],
        &["mesh", "p", "--out", "m.bin"],
        &["release", "list"],
        &["check"],
    ] {
        assert_eq!(p.ok(args)["schema"], 1, "{args:?}");
    }
}

#[test]
fn review_needs_a_github_clone() {
    let dir = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        let out = Command::cargo_bin("ryucad")
            .unwrap()
            .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
            .current_dir(dir.path())
            .args(args)
            .env("RYUCAD_REVIEW_TOKEN", "t")
            .env("RYUCAD_REVIEW_URL", "http://127.0.0.1:9")
            .output()
            .unwrap();
        (
            out.status.code().unwrap(),
            serde_json::from_slice::<Value>(&out.stdout).unwrap(),
        )
    };
    let (code, v) = run(&["review", "status"]);
    assert_eq!(
        (code, v["error"]["code"].as_str()),
        (1, Some("not_a_git_repo")),
        "{v}"
    );
    git(dir.path(), &["init", "-q", "-b", "main"]);
    let (code, v) = run(&["review", "status", "3"]);
    assert_eq!(
        (code, v["error"]["code"].as_str()),
        (1, Some("review_no_remote")),
        "{v}"
    );
    git(
        dir.path(),
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/acme/widget.git",
        ],
    );
    let (code, v) = run(&["review", "status", "3"]);
    assert_eq!(
        (code, v["error"]["code"].as_str()),
        (4, Some("review_unreachable")),
        "{v}"
    );
    let (code, _) = run(&["review"]);
    assert_eq!(code, 2);
}

#[test]
fn review_against_a_fake_service() {
    use fake_review::{Fake, json};
    let thread = serde_json::json!({"id": "t1", "ref": "p/b/0123456789abcdef0123456789abcdef", "state": "open"});
    let fake = Fake::start(vec![
        json(
            "GET",
            "/api/v1/repos/acme/widget/pulls?branch=feature%2Farm",
            200,
            serde_json::json!({"pulls": [{"number": 7}]}),
        ),
        json(
            "GET",
            "/api/v1/repos/acme/widget/pulls/7",
            200,
            serde_json::json!({
                "checks": {"check": "success", "merge": "action_required"},
                "renders": [
                    {"project": "", "part": "p", "side": "before", "url": "/api/v1/artifacts/k1"},
                    {"project": "models/arm", "part": "p", "side": "after", "url": "/api/v1/artifacts/k2"}]}),
        ),
        json(
            "GET",
            "/api/v1/repos/acme/widget/pulls/7/threads?state=open",
            200,
            serde_json::json!({"threads": [thread]}),
        ),
        json(
            "POST",
            "/api/v1/repos/acme/widget/pulls/7/threads",
            201,
            thread.clone(),
        ),
        json(
            "POST",
            "/api/v1/threads/t1/resolve",
            200,
            serde_json::json!({"id": "t1", "state": "resolved"}),
        ),
        json(
            "POST",
            "/api/v1/repos/acme/widget/pulls/7/merge-in",
            409,
            serde_json::json!({"error": {"code": "head_moved",
                "message": "the head moved since the merge was checked"}}),
        ),
        (
            "GET",
            "/api/v1/artifacts/k1".to_owned(),
            200,
            "image/png",
            vec![1],
        ),
        (
            "GET",
            "/api/v1/artifacts/k2".to_owned(),
            200,
            "image/png",
            vec![2],
        ),
        json(
            "GET",
            "/api/v1/repos/acme/widget/pulls/7/approvals",
            200,
            serde_json::json!({"schema": 1, "proposals": [
                {"part": "p", "label": "A", "kind": "release",
                 "rules": [{"count": 1, "from": ["alice"], "parts": ["*"]}],
                 "approvals": [{"login": "alice", "commit": "abc", "at": "2026-11-02T09:14:03Z"}],
                 "needed": [], "blockers": [], "requested": ["alice"]}]}),
        ),
        json(
            "GET",
            "/api/v1/repos/acme/widget/audit?part=p&since=2026-11-01",
            200,
            serde_json::json!({"schema": 1, "events": [{"event": "attestation_signed", "part": "p", "label": "A"}]}),
        ),
        (
            "GET",
            "/api/v1/repos/acme/widget/audit?format=csv".to_owned(),
            200,
            "text/csv",
            b"at,event,part,label\n2026-11-02T09:20:11Z,attestation_signed,p,A\n".to_vec(),
        ),
        json(
            "GET",
            "/api/v1/repos/acme/widget/releases/p/A/package",
            200,
            serde_json::json!({"state": "built", "url": "/api/v1/artifacts/pk", "size": 9}),
        ),
        json(
            "GET",
            "/api/v1/repos/acme/widget/releases/p/B/package",
            200,
            serde_json::json!({"state": "building"}),
        ),
        (
            "GET",
            "/api/v1/artifacts/pk".to_owned(),
            200,
            "application/zip",
            b"not a zip".to_vec(),
        ),
        json(
            "POST",
            "/api/v1/repos/acme/widget/releases/p/A/package",
            202,
            serde_json::json!({"state": "queued"}),
        ),
        json(
            "POST",
            "/api/v1/repos/acme/widget/releases/p/A/package/share",
            201,
            serde_json::json!({"url": "https://review.example/s/x", "expires": "2026-11-17T00:00:00Z"}),
        ),
    ]);
    let dir = tempfile::tempdir().unwrap();
    git(dir.path(), &["init", "-q", "-b", "main"]);
    git(
        dir.path(),
        &["remote", "add", "origin", "git@github.com:acme/widget.git"],
    );
    git(dir.path(), &["checkout", "-q", "-b", "feature/arm"]);
    let empty = tempfile::tempdir().unwrap();
    let run = |args: &[&str], token: Option<&str>| {
        let mut cmd = Command::cargo_bin("ryucad").unwrap();
        // No repository above the test's folder is found (#1004).
        cmd.env("GIT_CEILING_DIRECTORIES", std::env::temp_dir());
        cmd.current_dir(dir.path())
            .args(args)
            .env("RYUCAD_REVIEW_URL", &fake.url)
            .env_remove("RYUCAD_REVIEW_TOKEN")
            .env_remove("GH_TOKEN")
            .env_remove("GITHUB_TOKEN")
            .env("PATH", empty.path());
        if let Some(t) = token {
            cmd.env("RYUCAD_REVIEW_TOKEN", t);
        }
        let out = cmd.output().unwrap();
        (
            out.status.code().unwrap(),
            serde_json::from_slice::<Value>(&out.stdout).unwrap(),
        )
    };
    let ok = |args: &[&str]| {
        let (code, v) = run(args, Some("tok"));
        assert_eq!((code, &v["ok"]), (0, &Value::Bool(true)), "{args:?}: {v}");
        v["result"].clone()
    };
    let s = ok(&["review", "status"]);
    assert_eq!(
        (s["repo"].as_str(), s["pull"].as_u64()),
        (Some("acme/widget"), Some(7))
    );
    assert_eq!(s["checks"]["merge"], "action_required");
    assert_eq!(
        ok(&["review", "threads", "--open"])["threads"][0]["id"],
        "t1"
    );
    let c = ok(&[
        "review",
        "comment",
        "p/b/0123456789abcdef0123456789abcdef",
        "too thin here",
    ]);
    assert_eq!(c["id"], "t1");
    assert_eq!(ok(&["review", "resolve", "t1"])["state"], "resolved");
    let a = ok(&["review", "approvals"]);
    assert_eq!(
        (a["repo"].as_str(), a["pull"].as_u64()),
        (Some("acme/widget"), Some(7))
    );
    assert_eq!(a["proposals"][0]["approvals"][0]["login"], "alice");
    let a = ok(&["review", "audit", "--part", "p", "--since", "2026-11-01"]);
    assert_eq!(
        (a["repo"].as_str(), &a["events"][0]["event"]),
        (
            Some("acme/widget"),
            &serde_json::json!("attestation_signed")
        )
    );
    let a = ok(&["review", "audit", "--format", "csv"]);
    assert!(a["csv"].as_str().unwrap().starts_with("at,event"));
    let a = ok(&["review", "audit", "--out", "audit.csv"]);
    assert_eq!(a["bytes"], 64);
    assert!(
        fs::read_to_string(dir.path().join("audit.csv"))
            .unwrap()
            .contains("attestation_signed")
    );
    // A package is downloaded and verified against the clone, which
    // refuses what the service sent here (it isn't a package).
    let (code, v) = run(&["init"], None);
    assert_eq!(code, 0, "{v}");
    let (code, v) = run(&["review", "package", "get", "p", "A"], Some("tok"));
    assert_eq!(
        (code, &v["error"]["code"], &v["error"]["details"]["clause"]),
        (
            1,
            &serde_json::json!("package_invalid"),
            &serde_json::json!("unreadable")
        ),
        "{v}"
    );
    assert_eq!(fs::read(dir.path().join("p-A.zip")).unwrap(), b"not a zip");
    let (code, v) = run(&["review", "package", "get", "p", "B"], Some("tok"));
    assert_eq!(
        (code, &v["error"]["code"]),
        (1, &serde_json::json!("review_not_found")),
        "{v}"
    );
    assert_eq!(
        run(&["review", "package", "build", "p", "A"], Some("tok")).1["error"]["code"],
        "review_pending"
    );
    let sh = ok(&["review", "package", "share", "p", "A", "--days", "7"]);
    assert_eq!(sh["url"], "https://review.example/s/x");
    let seen = fake.seen.lock().unwrap().clone();
    let share = seen
        .iter()
        .find(|r| r.path.ends_with("/package/share"))
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&share.body).unwrap(),
        serde_json::json!({"days": 7})
    );
    let r = ok(&["review", "renders", "7", "--out", "shots"]);
    assert_eq!(r["files"].as_array().unwrap().len(), 2);
    assert_eq!(
        fs::read(dir.path().join("shots/root-p-before.png")).unwrap(),
        vec![1]
    );
    assert_eq!(
        fs::read(dir.path().join("shots/models_arm-p-after.png")).unwrap(),
        vec![2]
    );
    let (code, v) = run(&["review", "update", "7"], Some("tok"));
    assert_eq!(
        (code, v["error"]["code"].as_str()),
        (1, Some("review_head_moved")),
        "{v}"
    );
    let (code, v) = run(&["review", "status", "7"], None);
    assert_eq!(
        (code, v["error"]["code"].as_str()),
        (1, Some("review_unauthenticated")),
        "{v}"
    );
    // Every request carried the token; the comment its reference and text.
    let seen = fake.seen.lock().unwrap().clone();
    assert!(
        seen.iter().all(|s| s.auth.as_deref() == Some("Bearer tok")),
        "{seen:?}"
    );
    let posted = seen
        .iter()
        .find(|s| s.path == "/api/v1/repos/acme/widget/pulls/7/threads")
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&posted.body).unwrap(),
        serde_json::json!({"ref": "p/b/0123456789abcdef0123456789abcdef", "body": "too thin here"})
    );
}

/// A body's planar face whose outward normal is `z` along z, as a
/// reference `<part>/<feature>/<name>`.
fn plane_face(body: &Value, of: &str, z: f64) -> String {
    body["faces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| {
            let sign = if f["reversed"] == true { -1.0 } else { 1.0 };
            f["surface"]["type"] == "plane"
                && f["surface"]["frame"]["z"][2].as_f64().unwrap() * sign == z
        })
        .map(|f| format!("{of}/{}", f["name"].as_str().unwrap()))
        .unwrap()
}

/// A body's vertex `name`'s point.
fn vertex_point(body: &Value, name: &Value) -> [f64; 3] {
    let v = body["vertices"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["name"] == *name)
        .unwrap();
    [0, 1, 2].map(|k| v["point"][k].as_f64().unwrap())
}

#[test]
fn holes_at_places_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "plate"]);
    p.ok(&[
        "feature", "add", "plate", "box", "--id", "b", "--param", "x=40", "--param", "y=30",
        "--param", "z=10",
    ]);
    let body = p.ok(&["inspect", "plate", "b"])["bodies"][0].clone();
    let top = plane_face(&body, "plate/b", 1.0);
    // The top's edges along x = 0 and along y = 0.
    let edge = |axis: usize| -> String {
        body["edges"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| {
                let (a, b) = (
                    vertex_point(&body, &e["start"]),
                    vertex_point(&body, &e["end"]),
                );
                a[2] == 0.01 && b[2] == 0.01 && a[axis] == 0.0 && b[axis] == 0.0
            })
            .map(|e| format!("plate/b/{}", e["name"].as_str().unwrap()))
            .unwrap()
    };
    // Two points at once, keyed a and b, then one from two edges.
    for (id, at) in [("q1", "10mm,10mm,10mm"), ("q2", "30mm,10mm,10mm")] {
        p.ok(&[
            "feature",
            "add",
            "plate",
            "point",
            "--id",
            id,
            "--by",
            "coordinates",
            "--coordinates",
            at,
        ]);
    }
    let h = p.ok(&[
        "feature",
        "add",
        "plate",
        "hole",
        "--id",
        "h",
        "--spec",
        "M6x1.0-6H THRU",
        "--at",
        "plate/q1",
        "--at",
        "plate/q2",
    ]);
    assert_eq!(
        h["feature"]["places"]
            .as_object()
            .unwrap()
            .keys()
            .collect::<Vec<_>>(),
        ["a", "b"]
    );
    let e = p.ok(&[
        "feature",
        "add",
        "plate",
        "hole",
        "--id",
        "g",
        "--diameter",
        "3",
        "--depth",
        "4",
        "--face",
        &top,
        "--from-edge",
        &format!("{}=20", edge(0)),
        "--from-edge",
        &format!("{}=15", edge(1)),
    ]);
    assert_eq!(
        e["feature"]["places"]["a"]["from"][1]["distance"]["value"],
        "15 mm"
    );
    let holes = p.ok(&["holes", "plate"]);
    let refs: Vec<&str> = holes["holes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["ref"].as_str().unwrap())
        .collect();
    assert_eq!(refs, ["plate/h/a", "plate/h/b", "plate/g/a"]);
}

/// #722's plate again, with one hole and a fill: 100 × M6 on the 20 mm
/// grid, the seed at (10, 10) mm and the lattice running up and right.
#[test]
fn the_fixture_plate_of_issue_722_by_a_fill() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "plate"]);
    p.ok(&[
        "feature", "add", "plate", "box", "--id", "b", "--param", "x=200", "--param", "y=200",
        "--param", "z=12",
    ]);
    let body = p.ok(&["inspect", "plate", "b"])["bodies"][0].clone();
    let top = plane_face(&body, "plate/b", 1.0);
    p.ok(&[
        "feature",
        "add",
        "plate",
        "point",
        "--id",
        "c",
        "--by",
        "coordinates",
        "--coordinates",
        "10mm,10mm,12mm",
    ]);
    p.ok(&[
        "feature",
        "add",
        "plate",
        "hole",
        "--id",
        "h",
        "--spec",
        "M6x1.0-6H THRU",
        "--at",
        "plate/c",
    ]);
    let f = p.ok(&[
        "feature",
        "add",
        "plate",
        "pattern",
        "--id",
        "grid",
        "--seed",
        "h",
        "--form",
        "fill",
        "--fill-face",
        &top,
        "--direction",
        "x",
        "--spacing",
        "20",
        "--margin",
        "2",
    ]);
    assert_eq!(f["feature"]["form"], "fill");
    assert_eq!(f["feature"]["margin"]["value"], "2 mm");
    let holes = p.ok(&["holes", "plate"]);
    let rows = holes["holes"].as_array().unwrap();
    assert_eq!(rows.len(), 100);
    assert!(rows.iter().all(|r| r["spec"] == "M6x1.0-6H THRU"));
    let last = rows
        .iter()
        .find(|r| r["pattern"]["instance"] == json!([9, 9]))
        .unwrap();
    assert_eq!(last["ref"], "plate/grid/h/a/9,9");
    // A dowel where one hole of the grid was: skipped there, drilled alone.
    p.ok(&["feature", "edit", "plate", "grid", "--skip", "4,4"]);
    p.ok(&[
        "feature",
        "add",
        "plate",
        "point",
        "--id",
        "d",
        "--by",
        "coordinates",
        "--coordinates",
        "90mm,90mm,12mm",
    ]);
    p.ok(&[
        "feature",
        "add",
        "plate",
        "hole",
        "--id",
        "dowel",
        "--spec",
        "DIA 6 H7 THRU",
        "--at",
        "plate/d",
    ]);
    let holes = p.ok(&["holes", "plate", "--group"]);
    let groups = holes["groups"].as_array().unwrap();
    let count = |spec: &str| {
        groups
            .iter()
            .find(|g| g["spec"] == spec)
            .unwrap_or_else(|| panic!("{spec} in {holes}"))["count"]
            .clone()
    };
    assert_eq!(
        (count("M6x1.0-6H THRU"), count("DIA 6 H7 THRU")),
        (json!(99), json!(1))
    );
}

/// #722: a 200 × 200 × 12 mm fixture plate, 100 × M6×1.0-6H THRU on a
/// 20 mm grid.
#[test]
fn the_fixture_plate_of_issue_722() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "plate"]);
    p.ok(&[
        "feature", "add", "plate", "box", "--id", "b", "--param", "x=200", "--param", "y=200",
        "--param", "z=12",
    ]);
    p.ok(&[
        "feature", "add", "plate", "sketch", "--id", "pts", "--origin", "0,0,12",
    ]);
    let ops = r#"[{"op": "add", "type": "point", "at": [10, 10]},
                  {"op": "add", "type": "fix", "a": "p1"}]"#;
    p.ok(&["sketch", "edit", "plate", "pts", ops]);
    let h = p.ok(&[
        "feature",
        "add",
        "plate",
        "hole",
        "--id",
        "h",
        "--spec",
        "M6x1.0-6H THRU",
        "--sketch",
        "pts",
    ]);
    assert_eq!(h["feature"]["sizes"]["drill"]["value"], "5 mm", "{h}");
    assert_eq!(
        h["feature"]["thread"],
        json!({"standard": "iso_metric", "size": "M6"})
    );
    p.ok(&[
        "feature",
        "add",
        "plate",
        "pattern",
        "--id",
        "grid",
        "--seed",
        "h",
        "--direction",
        "x",
        "--spacing",
        "20",
        "--count",
        "10",
        "--direction2",
        "y",
        "--spacing2",
        "20",
        "--count2",
        "10",
    ]);
    let holes = p.ok(&["holes", "plate"]);
    let rows = holes["holes"].as_array().unwrap();
    assert_eq!(rows.len(), 100);
    for r in rows {
        assert_eq!(r["spec"], "M6x1.0-6H THRU");
        assert_eq!(r["sizes"]["drill"]["value"], "5 mm");
    }
    // On the 20 mm grid, each with its pattern index.
    let at = |r: &Value| -> Vec<f64> {
        r["position"]["m"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_f64().unwrap())
            .collect()
    };
    let close = |got: Vec<f64>, want: [f64; 3]| {
        assert!(
            got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-12),
            "{got:?} != {want:?}"
        );
    };
    assert_eq!(rows[0]["ref"], "plate/h/p1");
    close(at(&rows[0]), [0.010, 0.010, 0.012]);
    let last = rows
        .iter()
        .find(|r| r["pattern"]["instance"] == json!([9, 9]))
        .unwrap();
    assert_eq!(last["ref"], "plate/grid/h/p1/9,9");
    close(at(last), [0.190, 0.190, 0.012]);
    // 99 instances, each index once; the seed is the 100th.
    let mut seen: Vec<String> = rows
        .iter()
        .filter_map(|r| r.get("pattern").map(|x| x["instance"].to_string()))
        .collect();
    seen.sort();
    seen.dedup();
    assert_eq!(seen.len(), 99);
    // The volume: the plate less 100 Ø5.0 bores 12 mm long.
    let mass = p.ok(&["measure", "plate/b"]);
    let volume = mass["volume"]["m3"].as_f64().unwrap();
    let want = 0.2 * 0.2 * 0.012 - 100.0 * core::f64::consts::PI * 0.0025 * 0.0025 * 0.012;
    assert!(
        (volume - want).abs() < 1e-6 * want,
        "{volume} != {want}: {mass}"
    );
    let g = p.ok(&["holes", "plate", "--group"]);
    assert_eq!(g["groups"][0]["count"], 100);
}

#[test]
fn holes_as_json_csv_and_groups() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "p"]);
    p.ok(&[
        "feature", "add", "p", "box", "--id", "b", "--param", "x=20", "--param", "y=10", "--param",
        "z=5",
    ]);
    p.ok(&[
        "feature", "add", "p", "sketch", "--id", "s", "--origin", "0,0,5",
    ]);
    let ops = r#"[
        {"op": "add", "type": "point", "at": [10, 5]},
        {"op": "add", "type": "fix", "a": "p1"},
        {"op": "add", "type": "point", "at": [4, 5]},
        {"op": "add", "type": "fix", "a": "p2"}
    ]"#;
    p.ok(&["sketch", "edit", "p", "s", ops]);
    p.ok(&[
        "feature",
        "add",
        "p",
        "hole",
        "--id",
        "h",
        "--sketch",
        "s",
        "--point",
        "p1",
        "--point",
        "p2",
        "--spec",
        "M2x0.4-6H THRU",
    ]);
    p.ok(&[
        "feature",
        "add",
        "p",
        "pattern",
        "--id",
        "row",
        "--seed",
        "h",
        "--direction",
        "y",
        "--spacing",
        "3",
        "--count",
        "2",
    ]);
    let all = p.ok(&["holes", "p"]);
    let rows = all["holes"].as_array().unwrap();
    assert_eq!(rows.len(), 4, "{all}");
    let r = &rows[2];
    assert_eq!(r["ref"], "p/row/h/p1/1");
    assert_eq!(r["spec"], "M2x0.4-6H THRU");
    assert_eq!(r["type"], "tapped");
    assert_eq!(
        r["pattern"],
        json!({"feature": "row", "seed": "h", "instance": [1]})
    );
    assert_eq!(r["axis"], json!([0.0, 0.0, -1.0]));
    assert_eq!(r["position"]["value"], "(10 mm, 8 mm, 5 mm)", "{r}");
    assert!(r["faces"]["wall"].as_str().unwrap().starts_with("p/b/"));
    assert_eq!(r["thread"]["designation"], "M2x0.4-6H");
    assert_eq!(all["gone"], json!([]));
    let g = p.ok(&["holes", "p", "--group"]);
    assert_eq!(
        g["groups"],
        json!([{"spec": "M2x0.4-6H THRU", "count": 4,
                "refs": ["p/h/p1", "p/h/p2", "p/row/h/p1/1", "p/row/h/p2/1"]}])
    );
    let one = p.ok(&["holes", "p", "--ref", "p/row/h/p2/1"]);
    assert_eq!(one["holes"].as_array().unwrap().len(), 1);
    p.fails(&["holes", "p", "--ref", "p/row/h/p9/1"], "not_found", 1);
    let csv = p.ok(&["holes", "p", "--csv"]);
    let text = csv["csv"].as_str().unwrap();
    let mut lines = text.lines();
    assert_eq!(
        lines.next().unwrap(),
        "ref,spec,type,x_m,y_m,z_m,axis_x,axis_y,axis_z,drill_m,depth_m,thread_depth_m,feature,pattern,instance,mirror_of,solid"
    );
    assert_eq!(
        lines.nth(2).unwrap(),
        "p/row/h/p1/1,M2x0.4-6H THRU,tapped,0.01,0.008,0.005,0,0,-1,0.0016,0.005,0.005,h,row,1,,b"
    );
}

#[test]
fn tapped_holes_from_the_cli() {
    let p = Pair::new();
    // A 40 × 10 × 5 mm box and a sketch on its top with three points.
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "p"]);
    p.ok(&[
        "feature", "add", "p", "box", "--id", "b", "--param", "x=40", "--param", "y=10", "--param",
        "z=5",
    ]);
    p.ok(&[
        "feature", "add", "p", "sketch", "--id", "s", "--origin", "0,0,5",
    ]);
    let ops = r#"[
        {"op": "add", "type": "point", "at": [5, 5]},
        {"op": "add", "type": "fix", "a": "p1"},
        {"op": "add", "type": "point", "at": [15, 5]},
        {"op": "add", "type": "fix", "a": "p2"},
        {"op": "add", "type": "point", "at": [30, 5]},
        {"op": "add", "type": "fix", "a": "p3"}
    ]"#;
    p.ok(&["sketch", "edit", "p", "s", ops]);
    let h = p.ok(&[
        "feature",
        "add",
        "p",
        "hole",
        "--id",
        "h",
        "--sketch",
        "s",
        "--point",
        "p1",
        "--spec",
        "M6x1.0-6H THRU",
    ]);
    assert_eq!(h["feature"]["spec"], "M6x1.0-6H THRU");
    assert_eq!(h["feature"]["sizes"]["drill"]["value"], "5 mm");
    let h = p.ok(&["feature", "edit", "p", "h", "--class", "5H", "--left-hand"]);
    assert_eq!(
        h["feature"]["thread"],
        json!({"standard": "iso_metric", "size": "M6", "class": "5H", "hand": "left"})
    );
    let h = p.ok(&[
        "feature",
        "edit",
        "p",
        "h",
        "--tap-drill",
        "engagement:75",
        "--dry-run",
    ]);
    assert_eq!(
        (&h["dry_run"], &h["feature"]["sizes"]["drill"]["value"]),
        (&json!(true), &json!("5.2 mm"))
    );
    let shown = p.ok(&["feature", "show", "p", "h"]);
    assert!(
        shown["feature"]["thread"].get("drill").is_none(),
        "a dry run writes nothing"
    );
    p.fails(
        &[
            "feature",
            "edit",
            "p",
            "h",
            "--spec",
            "M8 THRU",
            "--depth",
            "through_all",
        ],
        "usage",
        2,
    );
    let h = p.ok(&[
        "feature",
        "add",
        "p",
        "hole",
        "--id",
        "k",
        "--sketch",
        "s",
        "--point",
        "p2",
        "--thread",
        "unf:#10",
        "--depth",
        "through_all",
    ]);
    assert_eq!(h["feature"]["spec"], "#10-32 UNF-2B THRU");
    let e = p.fails(
        &["feature", "edit", "p", "k", "--tpi", "24"],
        "invalid_param",
        1,
    );
    assert_eq!(e["details"]["reason"], "pitch_not_standard");
    let h = p.ok(&[
        "feature",
        "add",
        "p",
        "hole",
        "--id",
        "f",
        "--sketch",
        "s",
        "--point",
        "p3",
        "--diameter",
        "6",
        "--fit",
        "H7",
        "--depth",
        "through_all",
    ]);
    assert_eq!(h["feature"]["spec"], "DIA 6 H7 THRU");
}

#[test]
fn holes_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "p"]);
    p.ok(&[
        "feature", "add", "p", "box", "--id", "b", "--param", "x=20", "--param", "y=10", "--param",
        "z=5",
    ]);
    // A sketch on the box's top with two points to drill at.
    p.ok(&[
        "feature", "add", "p", "sketch", "--id", "s", "--origin", "0,0,5",
    ]);
    let ops = r#"[
        {"op": "add", "type": "point", "at": [5, 5]},
        {"op": "add", "type": "fix", "a": "p1"},
        {"op": "add", "type": "point", "at": [15, 5]},
        {"op": "add", "type": "fix", "a": "p2"}
    ]"#;
    p.ok(&["sketch", "edit", "p", "s", ops]);
    let h = p.ok(&[
        "feature",
        "add",
        "p",
        "hole",
        "--id",
        "h",
        "--sketch",
        "s",
        "--form",
        "counterbore",
        "--diameter",
        "3",
        "--counterbore-diameter",
        "6",
        "--counterbore-depth",
        "1",
        "--depth",
        "3",
        "--bottom",
        "118",
    ]);
    let f = &h["feature"];
    assert_eq!(f["targets"], serde_json::json!(["b"]));
    assert_eq!(f["counterbore"]["depth"]["value"], "1 mm");
    assert_eq!(f["bottom"]["drill"]["value"], "118 deg");
    assert!(f.get("points").is_none());
    p.ok(&["rebuild", "p"]);
    // Countersunk, through everything, at one point.
    p.ok(&[
        "feature",
        "edit",
        "p",
        "h",
        "--form",
        "countersink",
        "--countersink-diameter",
        "6",
        "--countersink-angle",
        "90",
        "--depth",
        "through_all",
        "--bottom",
        "flat",
        "--point",
        "p2",
    ]);
    let show = p.ok(&["feature", "show", "p", "h"]);
    assert_eq!(show["points"], serde_json::json!(["p2"]));
    assert_eq!(show["depth"], "through_all");
    assert!(show.get("counterbore").is_none() && show.get("bottom").is_none());
    p.ok(&["rebuild", "p"]);
    // A drill point only ends a blind hole.
    p.fails(
        &["feature", "edit", "p", "h", "--bottom", "118"],
        "invalid_extent",
        1,
    );
    // Up to the bottom face, stopping 1 mm short; then every point again.
    let body = p.ok(&["inspect", "p", "b"])["bodies"][0].clone();
    let bottom = named(&body, "faces", |f| {
        let sign = if f["reversed"] == true { -1.0 } else { 1.0 };
        f["surface"]["frame"]["z"][2].as_f64().unwrap() * sign == -1.0
    });
    let bottom = format!("p/b/{bottom}");
    p.ok(&[
        "feature",
        "edit",
        "p",
        "h",
        "--depth",
        "up_to",
        "--up-to",
        &bottom,
        "--offset",
        "-1",
        "--all-points",
    ]);
    let show = p.ok(&["feature", "show", "p", "h"]);
    assert_eq!(show["depth"]["up_to"]["target"], bottom);
    assert!(show.get("points").is_none());
    p.ok(&["rebuild", "p"]);
    p.fails(
        &["feature", "edit", "p", "h", "--point", "p9"],
        "not_found",
        1,
    );
    p.fails(&["feature", "delete", "p", "s"], "has_dependents", 1);
}

#[test]
fn patterns_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "p"]);
    p.ok(&[
        "feature", "add", "p", "box", "--id", "b", "--param", "x=20", "--param", "y=10", "--param",
        "z=5", "--origin", "-10,-5,0",
    ]);
    p.ok(&[
        "feature", "add", "p", "sketch", "--id", "s", "--origin", "0,0,5",
    ]);
    let ops = r#"[
        {"op": "add", "type": "point", "at": [3, 2]},
        {"op": "add", "type": "fix", "a": "p1"}
    ]"#;
    p.ok(&["sketch", "edit", "p", "s", ops]);
    p.ok(&[
        "feature",
        "add",
        "p",
        "hole",
        "--id",
        "h",
        "--sketch",
        "s",
        "--diameter",
        "1",
        "--depth",
        "2",
    ]);
    // Three along x, then a second row along -y, one skipped.
    let pat = p.ok(&[
        "feature",
        "add",
        "p",
        "pattern",
        "--id",
        "pat",
        "--seed",
        "h",
        "--direction",
        "x",
        "--spacing",
        "2",
        "--count",
        "3",
    ]);
    assert_eq!(pat["feature"]["targets"], serde_json::json!(["b"]));
    assert_eq!(pat["feature"]["count"]["n"], 3.0);
    p.ok(&["rebuild", "p"]);
    p.ok(&[
        "feature",
        "edit",
        "p",
        "pat",
        "--direction2",
        "y",
        "--spacing2",
        "2",
        "--count2",
        "2",
        "--reverse2",
        "--skip",
        "2,1",
    ]);
    let show = p.ok(&["feature", "show", "p", "pat"]);
    assert_eq!(show["skip"], serde_json::json!([[2, 1]]));
    assert_eq!(show["reverse2"], true);
    p.ok(&["rebuild", "p"]);
    // Round the z axis, then its mirror image in the yz plane.
    p.ok(&[
        "feature",
        "edit",
        "p",
        "pat",
        "--form",
        "circular",
        "--axis",
        "z",
        "--count",
        "4",
        "--angle",
        "360",
        "--no-skip",
    ]);
    let show = p.ok(&["feature", "show", "p", "pat"]);
    assert_eq!(show["axis"], "z");
    assert!(show.get("skip").is_none() && show.get("direction").is_none());
    p.ok(&["rebuild", "p"]);
    p.ok(&[
        "feature", "edit", "p", "pat", "--form", "mirror", "--plane", "yz",
    ]);
    p.ok(&["rebuild", "p"]);
    p.fails(
        &["feature", "edit", "p", "pat", "--skip", "1"],
        "invalid_document",
        1,
    );
    p.fails(
        &["feature", "edit", "p", "pat", "--seed", "b"],
        "reference_wrong_kind",
        1,
    );
    p.fails(&["feature", "delete", "p", "h"], "has_dependents", 1);
}

/// An instance's part changed in place (ryueda 9.D's enclosure round put
/// a PCBA where a blank stood by deleting and adding the instance, as
/// `feature edit --help` named no part): `feature edit --of` keeps its ID,
/// pose and fixing, and the help says it can.
#[test]
fn an_instance_takes_another_part_in_place() {
    let p = Pair::new();
    p.ok(&["init"]);
    for part in ["blank", "board"] {
        p.ok(&["part", "create", part]);
        p.ok(&[
            "feature", "add", part, "box", "--param", "x=1", "--param", "y=1", "--param", "z=1",
        ]);
    }
    p.ok(&["part", "create", "case", "--assembly"]);
    p.ok(&[
        "feature", "add", "case", "instance", "--id", "b", "--of", "blank", "--origin", "4,4,6",
        "--fixed",
    ]);
    let e = p.ok(&["feature", "edit", "case", "b", "--of", "board"]);
    assert_eq!(e["feature"]["part"], "board", "{e}");
    assert_eq!(
        e["feature"]["pose"]["origin_m"],
        json!([0.004, 0.004, 0.006]),
        "{e}"
    );
    assert_eq!(e["feature"]["fixed"], true, "{e}");
    let help = Command::cargo_bin("ryucad")
        .unwrap()
        .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
        .args(["feature", "edit", "--help"])
        .output()
        .unwrap();
    // As one line: clap wraps the summary at the terminal's width.
    let help = String::from_utf8(help.stdout).unwrap();
    let help = help.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(help.contains("an instance's part (--of)"), "{help}");
}

#[test]
fn assemblies_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "bolt"]);
    p.ok(&[
        "feature",
        "add",
        "bolt",
        "cylinder",
        "--id",
        "shank",
        "--param",
        "radius=3",
        "--param",
        "height=20",
    ]);
    let made = p.ok(&["part", "create", "frame", "--assembly"]);
    assert_eq!(made["kind"], "assembly");
    let added = p.ok(&[
        "feature", "add", "frame", "instance", "--id", "b1", "--of", "bolt", "--origin", "10,0,0",
    ]);
    assert_eq!(added["feature"]["part"], "bolt");
    p.ok(&[
        "feature", "add", "frame", "instance", "--id", "b2", "--of", "bolt", "--fixed",
    ]);
    // A part takes no instance, an assembly no solid.
    p.fails(
        &["feature", "add", "bolt", "instance", "--of", "bolt"],
        "wrong_part_kind",
        1,
    );
    p.fails(
        &["feature", "add", "frame", "instance", "--of", "frame"],
        "assembly_cycle",
        1,
    );
    let moved = p.ok(&[
        "assembly",
        "move",
        "frame",
        "b1",
        "--translate",
        "0,5mm,0",
        "--axis",
        "0,0,1",
        "--angle",
        "90deg",
    ]);
    assert_eq!(
        moved["pose"]["origin_m"],
        serde_json::json!([0.01, 0.005, 0])
    );
    p.fails(
        &["assembly", "move", "frame", "b2", "--translate", "1,0,0"],
        "instance_fixed",
        1,
    );
    let tree = p.ok(&["assembly", "tree", "frame"]);
    assert_eq!(tree["instances"][0]["path"], "b1");
    assert_eq!(tree["instances"][1]["fixed"], true);
    let built = p.ok(&["rebuild", "frame"]);
    assert_eq!(
        built["parts"][0]["occurrences"].as_array().unwrap().len(),
        2
    );
    let shown = p.ok(&["inspect", "frame", "b1"]);
    let face = shown["occurrences"][0]["bodies"][0]["faces"][0]["name"]
        .as_str()
        .unwrap()
        .to_owned();
    let one = p.ok(&[
        "inspect",
        "frame",
        "--entity",
        &format!("frame/b1/shank/{face}"),
    ]);
    assert_eq!(one["kind"], "face");
    p.fails(&["part", "delete", "bolt"], "has_dependents", 1);
    // Undone through the daemon (undo needs one), the move is gone there.
    let (code, v) = p.run_in(&p.daemon, "", &["undo"]);
    assert_eq!(code, 0, "{v}");
    let (_, tree) = p.run_in(&p.daemon, "", &["assembly", "tree", "frame"]);
    assert_eq!(
        tree["result"]["instances"][0]["pose"]["origin_m"],
        serde_json::json!([0.01, 0, 0])
    );
}

#[test]
fn measure_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "p"]);
    p.ok(&[
        "feature", "add", "p", "box", "--id", "b", "--param", "x=10", "--param", "y=20", "--param",
        "z=30",
    ]);
    let body = p.ok(&["inspect", "p"])["bodies"][0].clone();
    let face = |k: usize| format!("p/b/{}", body["faces"][k]["name"].as_str().unwrap());
    let one = p.ok(&["measure", &face(0)]);
    assert_eq!(one["kind"], "face", "{one}");
    assert!(one["area"]["m2"].as_f64().unwrap() > 0.0);
    let two = p.ok(&["measure", &face(0), &face(1)]);
    assert!(two["distance"]["m"].is_number(), "{two}");
    let solid = p.ok(&["measure", "p/b"]);
    assert_eq!(solid["volume"]["value"], "6000 mm^3", "{solid}");
    p.fails(&["measure", "p/nothing"], "not_found", 1);
    let (code, _) = p.both_from("", &["measure"]);
    assert_eq!(code, 2);
}

#[test]
fn mate_axes_turns_and_subassembly_frames_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "rail"]);
    p.ok(&[
        "feature", "add", "rail", "box", "--id", "bar", "--param", "x=200", "--param", "y=20",
        "--param", "z=10",
    ]);
    p.ok(&["part", "create", "car"]);
    p.ok(&[
        "feature", "add", "car", "box", "--id", "block", "--param", "x=30", "--param", "y=30",
        "--param", "z=10",
    ]);
    p.ok(&["part", "create", "stage", "--assembly"]);
    p.ok(&[
        "feature", "add", "stage", "instance", "--id", "r", "--of", "rail", "--fixed",
    ]);
    p.ok(&["part", "create", "gantry", "--assembly"]);
    p.ok(&[
        "feature", "add", "gantry", "instance", "--id", "yl", "--of", "stage", "--fixed",
        "--origin", "300,0,0", "--z", "0,0,1", "--x", "0,1,0",
    ]);
    p.ok(&[
        "feature", "add", "gantry", "instance", "--id", "c1", "--of", "car",
    ]);
    p.ok(&[
        "feature", "add", "gantry", "instance", "--id", "c2", "--of", "car",
    ]);
    // Along the subassembly's x, at its own frame, no face named.
    let r = p.ok(&[
        "feature",
        "add",
        "gantry",
        "mate",
        "--id",
        "s1",
        "--form",
        "slider",
        "--a",
        "gantry/yl",
        "--a-offset",
        r#"{"origin": ["0 mm", "10 mm", "10 mm"]}"#,
        "--b",
        "gantry/c1",
        "--axis",
        "x",
        "--distance",
        "40mm",
    ]);
    assert_eq!(r["feature"]["axis"], "x", "{r}");
    // The same part stood on its side: a quarter turn about y.
    p.ok(&[
        "feature",
        "add",
        "gantry",
        "mate",
        "--id",
        "f2",
        "--form",
        "fastened",
        "--a",
        "gantry/yl",
        "--a-offset",
        r#"{"origin": ["100 mm", "10 mm", "10 mm"], "rotate": [{"about": "y", "angle": "90 deg"}]}"#,
        "--b",
        "gantry/c2",
    ]);
    let tree = p.ok(&["assembly", "tree", "gantry"]);
    let result = &tree;
    for m in result["mates"].as_array().unwrap() {
        assert_eq!(m["state"], "well", "{tree}");
    }
    let pose = |id: &str| {
        result["instances"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["id"] == id)
            .unwrap_or_else(|| panic!("no {id} in {tree}"))["pose"]
            .clone()
    };
    // 300 mm out, then 40 mm along the stage's x (the world's y), 10 mm
    // along its y (the world's -x), 10 mm up.
    let o = &pose("c1")["origin_m"];
    for (k, want) in [0.29, 0.04, 0.01].into_iter().enumerate() {
        assert!((o[k].as_f64().unwrap() - want).abs() < 1e-9, "{tree}");
    }
    // c2's z along the stage's x: the world's y.
    let z = &pose("c2")["z"];
    for (k, want) in [0.0, 1.0, 0.0].into_iter().enumerate() {
        assert!((z[k].as_f64().unwrap() - want).abs() < 1e-9, "{tree}");
    }
    let help = Command::cargo_bin("ryucad")
        .unwrap()
        .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
        .args(["feature", "add", "--help"])
        .output()
        .unwrap();
    let help = String::from_utf8(help.stdout).unwrap();
    assert!(help.contains("a subassembly's own frame"), "{help}");
    assert!(help.contains("--axis x|y|z"), "{help}");
}

#[test]
fn datums_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "bracket"]);
    p.ok(&[
        "feature", "add", "bracket", "box", "--id", "base", "--param", "x=20", "--param", "y=10",
        "--param", "z=5",
    ]);
    let body = p.ok(&["inspect", "bracket", "base"])["bodies"][0].clone();
    let face = |n: [f64; 3]| {
        let f = body["faces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| {
                let z = &f["surface"]["frame"]["z"];
                let sign = if f["reversed"] == true { -1.0 } else { 1.0 };
                f["surface"]["type"] == "plane"
                    && (0..3).all(|k| (z[k].as_f64().unwrap() * sign - n[k]).abs() < 1e-12)
            })
            .unwrap();
        format!("bracket/base/{}", f["name"].as_str().unwrap())
    };
    let top = face([0.0, 0.0, 1.0]);
    // A plane 30 mm above the top, written as the agent named it.
    let r = p.ok(&[
        "feature",
        "add",
        "bracket",
        "plane",
        "--id",
        "d1",
        "--by",
        "offset",
        "--from",
        &top,
        "--distance",
        "30mm",
    ]);
    assert_eq!(r["feature"]["from"], top.as_str(), "{r}");
    assert_eq!(r["feature"]["distance"]["value"], "30 mm");
    // Tilted 15° about the origin's x, with its own x; an axis and a point.
    p.ok(&[
        "feature", "add", "bracket", "plane", "--id", "d2", "--by", "angle", "--from", "xy",
        "--about", "x", "--angle", "15deg", "--x", "x",
    ]);
    p.ok(&[
        "feature",
        "add",
        "bracket",
        "axis",
        "--id",
        "a1",
        "--by",
        "planes",
        "--between",
        "d1",
        "--between",
        "yz",
    ]);
    p.ok(&[
        "feature",
        "add",
        "bracket",
        "point",
        "--id",
        "q1",
        "--by",
        "coordinates",
        "--coordinates",
        "1mm,2mm,0",
        "--in",
        "d1",
    ]);
    let r = p.ok(&["rebuild", "bracket"]);
    let report = |id: &str| -> Value {
        r["parts"][0]["features"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["id"] == id)
            .unwrap()["datum"]
            .clone()
    };
    let at = |v: &Value, want: [f64; 3]| {
        for k in 0..3 {
            assert!((v[k].as_f64().unwrap() - want[k]).abs() < 1e-12, "{v}");
        }
    };
    at(&report("d1")["origin_m"], [0.0, 0.0, 0.035]);
    at(&report("q1")["origin_m"], [0.001, 0.002, 0.035]);
    assert_eq!(report("a1")["kind"], "axis");
    // A sketch on it, measured, and refusals.
    p.ok(&[
        "feature",
        "add",
        "bracket",
        "sketch",
        "--id",
        "s",
        "--plane",
        "bracket/d1",
    ]);
    let m = p.ok(&["measure", "bracket/q1", &top]);
    assert_eq!(m["distance"]["value"], "30 mm", "{m}");
    p.fails(
        &[
            "feature",
            "add",
            "bracket",
            "plane",
            "--by",
            "offset",
            "--from",
            "origin",
            "--distance",
            "1",
        ],
        "reference_wrong_kind",
        1,
    );
    p.fails(
        &["feature", "add", "bracket", "plane", "--by", "sideways"],
        "invalid_param",
        1,
    );
    p.fails(&["feature", "delete", "bracket", "d1"], "has_dependents", 1);
    // Edited by field, and the edit undone through the daemon.
    p.ok(&["feature", "edit", "bracket", "d1", "--distance", "12mm"]);
    let show = p.ok(&["feature", "show", "bracket", "d1"]);
    assert_eq!(show["distance"]["value"], "12 mm");
    let (code, v) = p.run_in(&p.daemon, "", &["undo"]);
    assert_eq!(code, 0, "{v}");
    let (_, v) = p.run_in(&p.daemon, "", &["feature", "show", "bracket", "d1"]);
    assert_eq!(v["result"]["distance"]["value"], "30 mm");
    let f = fs::read_to_string(p.direct.join("parts/bracket/features/d1.json")).unwrap();
    assert!(f.contains("\"format\": 7"), "{f}");
}

#[test]
fn drafts_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "box"]);
    p.ok(&[
        "feature", "add", "box", "box", "--id", "base", "--param", "x=40", "--param", "y=30",
        "--param", "z=20",
    ]);
    let base = p.ok(&["inspect", "box", "base"])["bodies"][0].clone();
    let wall = |axis: usize, n: f64| -> String {
        let f = base["faces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| {
                let sign = if f["reversed"] == true { -1.0 } else { 1.0 };
                f["surface"]["type"] == "plane"
                    && f["surface"]["frame"]["z"][axis].as_f64().unwrap() * sign == n
            })
            .unwrap();
        format!("box/base/{}", f["name"].as_str().unwrap())
    };
    let (east, west, north, south) = (wall(0, 1.0), wall(0, -1.0), wall(1, 1.0), wall(1, -1.0));
    let north_angle = format!("{north}=5deg");
    let r = p.ok(&[
        "feature",
        "add",
        "box",
        "draft",
        "--id",
        "d",
        "--neutral",
        "xy",
        "--angle",
        "2deg",
        "--face",
        &east,
        "--face",
        &west,
        "--face",
        &south,
        "--face-angle",
        &north_angle,
        "--flip",
        &south,
    ]);
    let f = &r["feature"];
    assert_eq!(f["target"], "base", "{r}");
    assert_eq!(f["faces"], json!([east, west, south]), "{r}");
    assert_eq!(f["groups"][0]["faces"], json!([north]), "{r}");
    assert_eq!(f["flip"], json!([south]), "{r}");
    // The rebuild reports each face's angle.
    let built = p.ok(&["rebuild", "box"]);
    let d = built["parts"][0]["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == "d")
        .unwrap()["draft"]
        .clone();
    assert_eq!(d["angles"].as_array().unwrap().len(), 4, "{d}");
    // A parting line replaces the neutral plane.
    let rim = format!("box/base/{}", base["edges"][0]["name"].as_str().unwrap());
    p.ok_failing(
        &[
            "feature",
            "edit",
            "box",
            "d",
            "--parting",
            &rim,
            "--pull",
            "z",
            "--no-flip",
        ],
        "box",
        "d",
        "the parting line isn't one chain",
    );
    let shown = p.ok(&["feature", "show", "box", "d"]);
    assert!(
        shown.get("neutral").is_none() || shown["neutral"].is_null(),
        "{shown}"
    );
    assert_eq!(shown["pull"], "z", "{shown}");
    assert!(shown.get("flip").is_none(), "{shown}");
    // An angle out of range is the agent's to fix.
    p.fails(
        &["feature", "edit", "box", "d", "--angle", "90deg"],
        "invalid_param",
        1,
    );
    // The daemon logged the draft: undo takes its file away, redo puts it
    // back.
    let file = p.daemon.join("parts/box/features/d.json");
    let (code, v) = p.run_in(&p.daemon, "", &["undo"]);
    assert_eq!(code, 0, "{v}");
    let (code, v) = p.run_in(&p.daemon, "", &["undo"]);
    assert_eq!(code, 0, "{v}");
    assert!(!file.exists());
    let (code, v) = p.run_in(&p.daemon, "", &["redo"]);
    assert_eq!(code, 0, "{v}");
    assert!(file.exists());
}

#[test]
fn direct_edits_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "plate"]);
    p.ok(&[
        "feature", "add", "plate", "box", "--id", "base", "--param", "x=40", "--param", "y=30",
        "--param", "z=10",
    ]);
    p.ok(&[
        "feature",
        "add",
        "plate",
        "cylinder",
        "--id",
        "boss",
        "--operation",
        "join",
        "--radius",
        "4",
        "--param",
        "height=6",
        "--origin",
        "20,15,10",
    ]);
    let j = p.ok(&["inspect", "plate", "boss"])["bodies"][0].clone();
    let wall = j["faces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["surface"]["type"] == "cylinder")
        .map(|f| format!("plate/base/{}", f["name"].as_str().unwrap()))
        .unwrap();
    // What the seed takes, then the delete by it.
    let ff = p.ok(&["feature-faces", &wall]);
    assert_eq!(ff["faces"].as_array().unwrap().len(), 2, "{ff}");
    let r = p.ok(&[
        "feature",
        "add",
        "plate",
        "delete_face",
        "--id",
        "flat",
        "--seed",
        &wall,
        "--heal",
        "cap",
    ]);
    assert_eq!(r["feature"]["seeds"], json!([wall]), "{r}");
    assert_eq!(r["feature"]["heal"], "cap", "{r}");
    // A tweak told it may change topology.
    let base = p.ok(&["inspect", "plate", "base"])["bodies"][0].clone();
    let side = base["faces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| {
            let sign = if f["reversed"] == true { -1.0 } else { 1.0 };
            f["surface"]["type"] == "plane"
                && f["surface"]["frame"]["z"][0].as_f64().unwrap() * sign == -1.0
        })
        .map(|f| format!("plate/base/{}", f["name"].as_str().unwrap()))
        .unwrap();
    let r = p.ok(&[
        "feature",
        "add",
        "plate",
        "draft",
        "--id",
        "lean",
        "--neutral",
        "xy",
        "--angle",
        "1.3rad",
        "--face",
        &side,
        "--topology",
        "change",
    ]);
    assert_eq!(r["feature"]["topology"], "change", "{r}");
    p.ok_failing(
        &[
            "feature",
            "edit",
            "plate",
            "lean",
            "--topology",
            "keep",
            "--blends",
            "rebuild",
        ],
        "plate",
        "lean",
        "the edge would vanish",
    );
    let shown = p.ok(&["feature", "show", "plate", "lean"]);
    assert_eq!(
        (shown["topology"].as_str(), shown["blends"].as_str()),
        (Some("keep"), Some("rebuild")),
        "{shown}"
    );
    // A bad heal is the protocol's invalid_param.
    p.fails(
        &["feature", "edit", "plate", "flat", "--heal", "patch"],
        "invalid_param",
        1,
    );
    // The daemon logged the delete: undo takes its file away, redo puts it
    // back.
    let flat = p.daemon.join("parts/plate/features/flat.json");
    let lean = p.daemon.join("parts/plate/features/lean.json");
    assert!(flat.exists() && lean.exists());
    for _ in 0..3 {
        let (code, v) = p.run_in(&p.daemon, "", &["undo"]);
        assert_eq!(code, 0, "{v}");
    }
    assert!(!flat.exists());
    let (code, v) = p.run_in(&p.daemon, "", &["redo"]);
    assert_eq!(code, 0, "{v}");
    assert!(flat.exists());
}

#[test]
fn face_tweaks_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "box"]);
    p.ok(&[
        "feature", "add", "box", "box", "--id", "base", "--param", "x=40", "--param", "y=30",
        "--param", "z=20",
    ]);
    p.ok(&[
        "feature", "add", "box", "box", "--id", "lid", "--param", "x=10", "--param", "y=10",
        "--param", "z=25", "--origin", "60,0,0",
    ]);
    let plane = |body: &Value, solid: &str, n: f64, z: f64| -> String {
        let f = body["faces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| {
                let sign = if f["reversed"] == true { -1.0 } else { 1.0 };
                f["surface"]["type"] == "plane"
                    && f["surface"]["frame"]["z"][2].as_f64().unwrap() * sign == n
                    && (f["surface"]["frame"]["origin"][2].as_f64().unwrap() - z).abs() < 1e-12
            })
            .unwrap();
        format!("box/{solid}/{}", f["name"].as_str().unwrap())
    };
    let base = p.ok(&["inspect", "box", "base"])["bodies"][0].clone();
    let top = plane(&base, "base", 1.0, 0.02);
    let lid = plane(
        &p.ok(&["inspect", "box", "lid"])["bodies"][0],
        "lid",
        1.0,
        0.025,
    );
    // Two solids: the face names the target.
    let r = p.ok(&[
        "feature",
        "add",
        "box",
        "move_face",
        "--id",
        "up",
        "--by",
        "translate",
        "--direction",
        "z",
        "--distance",
        "5mm",
        "--face",
        &top,
    ]);
    assert_eq!(r["feature"]["target"], "base", "{r}");
    assert_eq!(r["feature"]["faces"], json!([top]), "{r}");
    // A new by keeps only what it takes; tangency off.
    p.ok(&[
        "feature",
        "edit",
        "box",
        "up",
        "--by",
        "offset",
        "--distance",
        "-2mm",
        "--no-tangent",
    ]);
    let shown = p.ok(&["feature", "show", "box", "up"]);
    assert_eq!(shown["tangent"], false, "{shown}");
    assert_eq!(shown["distance"]["m"], -0.002, "{shown}");
    // Made flush with the lid's top, the faces after --with.
    let r = p.ok(&[
        "feature",
        "add",
        "box",
        "replace_face",
        "--id",
        "flush",
        "--with",
        &lid,
        "--face",
        &top,
    ]);
    assert_eq!(r["feature"]["groups"][0]["with"], json!(lid), "{r}");
    // A face before any --with is a usage error.
    p.fails(
        &[
            "feature",
            "add",
            "box",
            "replace_face",
            "--face",
            &top,
            "--with",
            &lid,
        ],
        "usage",
        2,
    );
    // The daemon logged the replacement: undo takes its file away, redo
    // puts it back (last: the two projects differ after it).
    let flush = p.daemon.join("parts/box/features/flush.json");
    assert!(flush.exists());
    let (code, v) = p.run_in(&p.daemon, "", &["undo"]);
    assert_eq!(code, 0, "{v}");
    assert!(!flush.exists());
    let (code, v) = p.run_in(&p.daemon, "", &["redo"]);
    assert_eq!(code, 0, "{v}");
    assert!(flush.exists());
}

#[test]
fn shells_and_offsets_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "box"]);
    p.ok(&[
        "feature", "add", "box", "box", "--id", "base", "--param", "x=40", "--param", "y=30",
        "--param", "z=20",
    ]);
    let plane = |body: &Value, solid: &str, n: f64, z: f64| -> String {
        let f = body["faces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| {
                let sign = if f["reversed"] == true { -1.0 } else { 1.0 };
                f["surface"]["type"] == "plane"
                    && f["surface"]["frame"]["z"][2].as_f64().unwrap() * sign == n
                    && (f["surface"]["frame"]["origin"][2].as_f64().unwrap() - z).abs() < 1e-12
            })
            .unwrap();
        format!("box/{solid}/{}", f["name"].as_str().unwrap())
    };
    let body = p.ok(&["inspect", "box", "base"])["bodies"][0].clone();
    let (top, bottom) = (
        plane(&body, "base", 1.0, 0.02),
        plane(&body, "base", -1.0, 0.0),
    );
    let edge = format!("box/base/{}", body["edges"][0]["name"].as_str().unwrap());
    // An edge where a face goes.
    p.fails(
        &[
            "feature",
            "add",
            "box",
            "shell",
            "--id",
            "bad",
            "--thickness",
            "1mm",
            "--open",
            &edge,
        ],
        "reference_wrong_kind",
        1,
    );
    // Open at its top, its floor thicker; the target is the part's one
    // solid.
    let floor = format!("{bottom}=4mm");
    let r = p.ok(&[
        "feature",
        "add",
        "box",
        "shell",
        "--id",
        "sh",
        "--thickness",
        "2mm",
        "--open",
        &top,
        "--face-thickness",
        &floor,
    ]);
    assert_eq!(r["feature"]["target"], "base", "{r}");
    assert_eq!(r["feature"]["direction"], "inward", "{r}");
    assert_eq!(r["feature"]["open"], json!([top]), "{r}");
    assert_eq!(
        r["feature"]["faces"],
        json!([{"thickness": {"value": "4 mm", "m": 0.004}, "faces": [bottom]}]),
        "{r}"
    );
    // A second solid, grown, then its top pushed down alone.
    p.ok(&[
        "feature", "add", "box", "box", "--id", "g", "--param", "x=10", "--param", "y=10",
        "--param", "z=10", "--origin", "60,0,0",
    ]);
    p.ok(&[
        "feature",
        "add",
        "box",
        "offset",
        "--id",
        "o",
        "--target",
        "g",
        "--distance",
        "1mm",
    ]);
    let lid = plane(&p.ok(&["inspect", "box", "g"])["bodies"][0], "g", 1.0, 0.01);
    let pushed = format!("{lid}=-2mm");
    let r = p.ok(&[
        "feature",
        "edit",
        "box",
        "o",
        "--distance",
        "0",
        "--face-distance",
        &pushed,
    ]);
    assert_eq!(r["feature"]["faces"][0]["distance"]["m"], -0.002, "{r}");
    // Nothing moving at all is refused.
    p.fails(
        &["feature", "edit", "box", "o", "--no-faces"],
        "invalid_param",
        1,
    );
    let r = p.ok(&["rebuild", "box"]);
    let report = |id: &str| -> Value {
        r["parts"][0]["features"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["id"] == id)
            .unwrap()
            .clone()
    };
    assert_eq!(report("sh")["ok"], true, "{r}");
    assert_eq!(report("sh")["shell"]["thickness"]["m"], 0.002, "{r}");
    assert_eq!(report("o")["ok"], true, "{r}");
    assert_eq!(report("o")["offset"]["distance"]["m"], 0.0, "{r}");
    // Outwards and closed, then back by undo through the daemon.
    p.ok(&[
        "feature",
        "edit",
        "box",
        "sh",
        "--outward",
        "--no-open",
        "--no-faces",
    ]);
    let shown = p.ok(&["feature", "show", "box", "sh"]);
    assert_eq!(
        (&shown["direction"], &shown["open"], &shown["faces"]),
        (&json!("outward"), &Value::Null, &Value::Null),
        "{shown}"
    );
    let (code, v) = p.run_in(&p.daemon, "", &["undo"]);
    assert_eq!(code, 0, "{v}");
    let (_, v) = p.run_in(&p.daemon, "", &["feature", "show", "box", "sh"]);
    assert_eq!(v["result"]["direction"], "inward", "{v}");
    assert_eq!(v["result"]["open"], json!([top]), "{v}");
}

#[test]
fn sheet_metal_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "p"]);
    p.ok(&[
        "feature", "add", "p", "sketch", "--id", "s", "--plane", "xy",
    ]);
    let mut ops = Vec::new();
    for (i, at) in [[0, 0], [60, 0], [60, 40], [0, 40]].into_iter().enumerate() {
        ops.push(json!({"op": "add", "id": format!("p{}", i + 1), "type": "point", "at": at}));
        ops.push(json!({"op": "add", "type": "fix", "a": format!("p{}", i + 1)}));
    }
    for i in 1..=4 {
        ops.push(json!({"op": "add", "id": format!("l{i}"), "type": "line",
                        "start": format!("p{i}"), "end": format!("p{}", i % 4 + 1)}));
    }
    p.ok(&[
        "sketch",
        "edit",
        "p",
        "s",
        &serde_json::to_string(&ops).unwrap(),
    ]);
    let r = p.ok(&[
        "feature",
        "add",
        "p",
        "base_flange",
        "--id",
        "plate",
        "--sketch",
        "s",
        "--thickness",
        "1.5mm",
        "--radius",
        "1mm",
        "--k-factor",
        "0.44",
        "--relief",
        "rectangular",
        "--relief-width",
        "1mm",
        "--relief-depth",
        "0.5mm",
    ]);
    assert_eq!(r["feature"]["relief"]["kind"], "rectangular", "{r}");
    let body = p.ok(&["inspect", "p", "plate"])["bodies"][0].clone();
    let at = |q: [f64; 3]| -> String {
        body["vertices"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| (0..3).all(|k| (v["point"][k].as_f64().unwrap() - q[k] * 1e-3).abs() < 1e-9))
            .map(|v| v["name"].as_str().unwrap().to_owned())
            .unwrap()
    };
    let (a, b) = (at([60.0, 0.0, 1.5]), at([60.0, 40.0, 1.5]));
    let edge = body["edges"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| (e["start"] == a && e["end"] == b) || (e["start"] == b && e["end"] == a))
        .map(|e| format!("p/plate/{}", e["name"].as_str().unwrap()))
        .unwrap();
    let corner = format!("p/plate/{b}");
    // A flange set back 5 mm at one end, taking the founder's relief.
    let setback = format!("{corner}=5mm");
    let r = p.ok(&[
        "feature",
        "add",
        "p",
        "flange",
        "--id",
        "f",
        "--edge",
        &edge,
        "--angle",
        "90deg",
        "--length",
        "20mm",
        "--end-setback",
        &setback,
    ]);
    assert_eq!(r["feature"]["target"], "plate", "{r}");
    assert_eq!(r["feature"]["ends"][0]["setback"]["m"], 0.005, "{r}");
    assert_eq!(
        r["feature"]["inherited"],
        json!(["radius", "relief"]),
        "{r}"
    );
    p.ok(&["rebuild", "p"]);
    let v = p.ok(&["sheet", "p", "plate"]);
    assert_eq!(v["bends"].as_array().unwrap().len(), 1, "{v}");
    // Its angle and position edited, then put back: the default position
    // is written as nothing again.
    p.ok(&[
        "feature",
        "edit",
        "p",
        "f",
        "--angle",
        "80deg",
        "--position",
        "bend_outside",
    ]);
    let show = p.ok(&["feature", "show", "p", "f"]);
    assert_eq!(show["position"], "bend_outside", "{show}");
    p.ok(&[
        "feature",
        "edit",
        "p",
        "f",
        "--angle",
        "90deg",
        "--position",
        "material_inside",
    ]);
    let file = std::fs::read_to_string(p.direct.join("parts/p/features/f.json")).unwrap();
    assert!(!file.contains("position"), "{file}");
    // The end's relief its own, then no ends, then no relief: the kernel
    // refuses at rebuild.
    let relief = format!("{corner}=tear,0.5mm");
    p.ok(&["feature", "edit", "p", "f", "--end-relief", &relief]);
    p.ok(&["rebuild", "p"]);
    p.ok_failing(
        &[
            "feature",
            "edit",
            "p",
            "f",
            "--no-ends",
            "--setback",
            "5mm",
            "--relief",
            "none",
        ],
        "p",
        "f",
        "needs a relief",
    );
    let (code, v) = p.both_from("", &["rebuild", "p"]);
    assert_eq!(
        (code, v["error"]["code"].as_str()),
        (1, Some("rebuild_failed")),
        "{v}"
    );
    let f = v["error"]["details"]["parts"][0]["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == "f")
        .unwrap()
        .clone();
    assert_eq!(f["error"]["code"], "sheet_metal_failed", "{f}");
    assert_eq!(f["error"]["details"]["reason"], "relief_needed", "{f}");
    // A bent section of an open chain, with a deduction.
    p.ok(&[
        "feature", "add", "p", "sketch", "--id", "z", "--plane", "zx",
    ]);
    let mut ops = Vec::new();
    for (i, at) in [[0, 0], [20, 0], [20, 25], [45, 25]]
        .into_iter()
        .enumerate()
    {
        ops.push(json!({"op": "add", "id": format!("p{}", i + 1), "type": "point", "at": at}));
        ops.push(json!({"op": "add", "type": "fix", "a": format!("p{}", i + 1)}));
    }
    for i in 1..=3 {
        ops.push(json!({"op": "add", "id": format!("l{i}"), "type": "line",
                        "start": format!("p{i}"), "end": format!("p{}", i + 1)}));
    }
    p.ok(&[
        "sketch",
        "edit",
        "p",
        "z",
        &serde_json::to_string(&ops).unwrap(),
    ]);
    let r = p.ok(&[
        "feature",
        "add",
        "p",
        "base_flange",
        "--id",
        "zb",
        "--sketch",
        "z",
        "--thickness",
        "1mm",
        "--radius",
        "2mm",
        "--deduction",
        "2.4mm",
        "--depth",
        "30mm",
    ]);
    assert_eq!(r["feature"]["depth"]["m"], 0.03, "{r}");
    assert_eq!(r["feature"]["allowance"]["deduction"]["m"], 0.0024, "{r}");
    // A flange with no target of two sheet metal solids: one of the two is
    // named, or it is refused.
    p.fails(
        &[
            "feature", "add", "p", "flange", "--id", "g", "--edge", &edge, "--angle", "90deg",
            "--length", "10mm",
        ],
        "invalid_param",
        1,
    );
    // The daemon logged the last write it made: undo takes the Z away. The
    // two folders part here (undo is the daemon's), so nothing is
    // compared after it.
    let (code, v) = p.run_in(&p.daemon, "", &["undo"]);
    assert_eq!(code, 0, "{v}");
    let (_, v) = p.run_in(&p.daemon, "", &["feature", "list", "p"]);
    assert!(!v.to_string().contains("\"zb\""), "{v}");
}

#[test]
fn flat_patterns_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "p"]);
    p.ok(&[
        "feature", "add", "p", "sketch", "--id", "l", "--plane", "xy",
    ]);
    let mut ops = Vec::new();
    for (i, at) in [[40, 0], [0, 0], [0, 30]].into_iter().enumerate() {
        ops.push(json!({"op": "add", "id": format!("p{}", i + 1), "type": "point", "at": at}));
        ops.push(json!({"op": "add", "type": "fix", "a": format!("p{}", i + 1)}));
    }
    for i in 1..=2 {
        ops.push(json!({"op": "add", "id": format!("l{i}"), "type": "line",
                        "start": format!("p{i}"), "end": format!("p{}", i + 1)}));
    }
    p.ok(&[
        "sketch",
        "edit",
        "p",
        "l",
        &serde_json::to_string(&ops).unwrap(),
    ]);
    p.ok(&[
        "feature",
        "add",
        "p",
        "base_flange",
        "--id",
        "bl",
        "--sketch",
        "l",
        "--thickness",
        "1.5mm",
        "--radius",
        "1mm",
        "--k-factor",
        "0.44",
        "--depth",
        "20mm",
    ]);
    let f = p.ok(&["flat", "p"]);
    assert_eq!(
        (f["solid"].as_str(), f["from"].as_str()),
        (Some("bl"), Some("whole"))
    );
    let bend = f["bend_lines"][0]["bend"].as_str().unwrap().to_owned();
    let half = p.ok(&["flat", "p", "bl", "--bend", &format!("{bend}=k_factor:0.5")]);
    assert!(
        half["bend_lines"][0]["note"]
            .as_str()
            .unwrap()
            .ends_with("K0.5"),
        "{half}"
    );
    p.ok(&["export", "p", "--out", "l.dxf", "--solid", "bl"]);
    let (a, b) = (
        fs::read(p.direct.join("l.dxf")).unwrap(),
        fs::read(p.daemon.join("l.dxf")).unwrap(),
    );
    assert_eq!(a, b, "the same DXF both ways");
    assert!(String::from_utf8(a).unwrap().contains("BEND_UP"));
    p.ok(&[
        "export",
        "p",
        "--out",
        "l-in.dxf",
        "--unit",
        "in",
        "--no-notes",
    ]);
    p.ok(&[
        "render", "p", "--flat", "--out", "flat.png", "--size", "160x120",
    ]);
    assert!(p.direct.join("flat.png").exists() && p.daemon.join("flat.png").exists());
    p.fails(&["flat", "p", "--bend", "nonsense"], "usage", 2);
    // The flat body as a mesh: the part's one sheet metal solid, or the
    // one named, as JSON and as bytes alike both ways.
    let folded = p.ok(&["mesh", "p"]);
    let m = p.ok(&["mesh", "p", "--flat"]);
    assert_eq!(m["flat"], "bl");
    assert_eq!(m["bodies"].as_array().unwrap().len(), 1);
    assert_eq!(m["bodies"][0]["feature"], "bl");
    assert_ne!(m["bodies"][0]["hash"], folded["bodies"][0]["hash"]);
    assert_eq!(p.ok(&["mesh", "p", "--flat", "bl"]), m);
    let r = p.ok(&["mesh", "p", "--flat", "bl", "--out", "flat.mesh"]);
    assert_eq!(r["binary"]["encoding"], "ryucad.mesh.1");
    let a = fs::read(p.direct.join("flat.mesh")).unwrap();
    assert_eq!(a, fs::read(p.daemon.join("flat.mesh")).unwrap());
    let wire = ryucad::mesh::decode(&a).unwrap();
    assert_eq!(wire.len(), 1);
    assert_eq!(wire[0].feature, "bl");
    // Laid flat: 1.5 mm through the sheet, its thinnest way.
    let mesh = wire[0].mesh.as_ref().unwrap();
    let thinnest = (0..3)
        .map(|k| {
            let (lo, hi) = mesh
                .positions
                .iter()
                .fold((f32::MAX, f32::MIN), |(lo, hi), q| {
                    (lo.min(q[k]), hi.max(q[k]))
                });
            f64::from(hi - lo)
        })
        .fold(f64::MAX, f64::min);
    assert!((thinnest - 1.5e-3).abs() < 1e-6, "{thinnest}");
    let r = p.ok(&["mesh", "p", "--flat", "--out", "flat2.mesh", "--compact"]);
    assert_eq!(r["binary"]["encoding"], "ryucad.mesh.2");
    // What a flat can't honour is refused, not ignored.
    p.fails(&["mesh", "p", "bl", "--flat"], "invalid_param", 1);
    p.fails(
        &["mesh", "p", "--flat", "--quality", "fine"],
        "invalid_param",
        1,
    );
    p.fails(
        &[
            "mesh",
            "p",
            "--flat",
            "--occurrence",
            "x",
            "--out",
            "f.mesh",
        ],
        "invalid_param",
        1,
    );
    p.fails(&["mesh", "p", "--flat", "nope"], "not_found", 1);
}

#[test]
fn unfold_and_refold_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "p"]);
    p.ok(&[
        "feature", "add", "p", "sketch", "--id", "s", "--plane", "xy",
    ]);
    let mut ops = Vec::new();
    for (i, at) in [[0, 0], [60, 0], [60, 40], [0, 40]].into_iter().enumerate() {
        ops.push(json!({"op": "add", "id": format!("p{}", i + 1), "type": "point", "at": at}));
        ops.push(json!({"op": "add", "type": "fix", "a": format!("p{}", i + 1)}));
    }
    for i in 1..=4 {
        ops.push(json!({"op": "add", "id": format!("l{i}"), "type": "line",
                        "start": format!("p{i}"), "end": format!("p{}", i % 4 + 1)}));
    }
    p.ok(&[
        "sketch",
        "edit",
        "p",
        "s",
        &serde_json::to_string(&ops).unwrap(),
    ]);
    p.ok(&[
        "feature",
        "add",
        "p",
        "base_flange",
        "--id",
        "plate",
        "--sketch",
        "s",
        "--thickness",
        "1.5mm",
        "--radius",
        "1mm",
        "--k-factor",
        "0.44",
    ]);
    let body = p.ok(&["inspect", "p", "plate"])["bodies"][0].clone();
    let at = |q: [f64; 3]| -> String {
        body["vertices"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| (0..3).all(|k| (v["point"][k].as_f64().unwrap() - q[k] * 1e-3).abs() < 1e-9))
            .map(|v| v["name"].as_str().unwrap().to_owned())
            .unwrap()
    };
    let (a, b) = (at([60.0, 0.0, 1.5]), at([60.0, 40.0, 1.5]));
    let edge = body["edges"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| (e["start"] == a && e["end"] == b) || (e["start"] == b && e["end"] == a))
        .map(|e| format!("p/plate/{}", e["name"].as_str().unwrap()))
        .unwrap();
    p.ok(&[
        "feature", "add", "p", "flange", "--id", "f", "--edge", &edge, "--angle", "90deg",
        "--length", "20mm",
    ]);
    let sheet = p.ok(&["sheet", "p"]);
    let bend = sheet["bends"][0]["bend"].as_str().unwrap().to_owned();
    // Unfolded with its own deduction and one bend's allowance.
    let over = format!("{bend}=allowance:2.1mm");
    let r = p.ok(&[
        "feature",
        "add",
        "p",
        "unfold",
        "--id",
        "u",
        "--deduction",
        "2.4mm",
        "--bend",
        &over,
    ]);
    assert_eq!(r["feature"]["target"], "plate", "{r}");
    assert_eq!(r["feature"]["allowance"]["deduction"]["m"], 0.0024, "{r}");
    assert_eq!(
        r["feature"]["bends"][0]["allowance"]["value"], "2.1 mm",
        "{r}"
    );
    let v = p.ok(&["sheet", "p"]);
    assert_eq!(v["state"], "flat", "{v}");
    // Its overrides dropped, then refolded by name.
    p.ok(&["feature", "edit", "p", "u", "--no-bends"]);
    let file = std::fs::read_to_string(p.direct.join("parts/p/features/u.json")).unwrap();
    assert!(!file.contains("bends"), "{file}");
    let r = p.ok(&[
        "feature", "add", "p", "refold", "--id", "rf", "--unfold", "u", "--only", &bend,
    ]);
    assert_eq!(r["feature"]["only"], json!([bend]), "{r}");
    p.ok(&["rebuild", "p"]);
    assert_eq!(p.ok(&["sheet", "p"])["state"], "folded");
    // A refold of what isn't an unfold is refused when written.
    let (code, v) = p.both_from(
        "",
        &[
            "feature", "add", "p", "refold", "--id", "rf2", "--unfold", "f",
        ],
    );
    assert_eq!(
        (code, v["error"]["code"].as_str()),
        (1, Some("invalid_param")),
        "{v}"
    );
    // Undone through the daemon, the part is flat again.
    let (code, v) = p.run_in(&p.daemon, "", &["undo"]);
    assert_eq!(code, 0, "{v}");
    let (_, v) = p.run_in(&p.daemon, "", &["sheet", "p"]);
    assert_eq!(v["result"]["state"], "flat", "{v}");
}

/// #1517 as the bake-off wrote it: a part inserted from a left-hand one,
/// mirrored about yz as a new copy with --no-keep, is the copy alone; a
/// combining mirror is refused --no-keep; --keep true puts the source
/// back. Both ways.
#[test]
fn issue_1517_a_right_hand_part_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "side_skin"]);
    p.ok(&[
        "feature",
        "add",
        "side_skin",
        "box",
        "--id",
        "plate",
        "--param",
        "x=20",
        "--param",
        "y=10",
        "--param",
        "z=2",
    ]);
    p.ok(&["part", "create", "right_skin"]);
    p.ok(&[
        "feature",
        "add",
        "right_skin",
        "insert",
        "--id",
        "b",
        "--of",
        "side_skin",
        "--rev",
        "working",
    ]);
    let v = p.ok(&[
        "feature",
        "add",
        "right_skin",
        "mirror",
        "--id",
        "m",
        "--solid",
        "b/plate",
        "--plane",
        "yz",
        "--operation",
        "new",
        "--no-keep",
    ]);
    assert_eq!(v["feature"]["keep"], false, "{v}");
    // The copy alone, its source's box reflected in yz.
    let model = p.ok(&["inspect", "right_skin"]);
    let bodies = model["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), 1, "{model}");
    assert_eq!(
        bodies[0]["bounds"]["min"],
        json!([-0.02, 0.0, 0.0]),
        "{model}"
    );
    // No material: mass warns, and still gives the volume.
    let (_, m) = p.both_from("", &["mass", "right_skin"]);
    let got = m["result"]["volume"]["m3"].as_f64().unwrap();
    assert!((got - 4e-7).abs() < 1e-15, "{got}");
    // The file says so, at format 31.
    let file = fs::read_to_string(p.direct.join("parts/right_skin/features/m.json")).unwrap();
    assert!(
        file.contains("\"keep\": false") && file.contains("\"format\": 31"),
        "{file}"
    );
    p.fails(
        &[
            "feature",
            "add",
            "right_skin",
            "mirror",
            "--solid",
            "b/plate",
            "--plane",
            "zx",
            "--operation",
            "join",
            "--target",
            "m",
            "--no-keep",
        ],
        "invalid_param",
        1,
    );
    // --keep true puts the source back: twice the volume.
    p.ok(&["feature", "edit", "right_skin", "m", "--keep", "true"]);
    let (_, m) = p.both_from("", &["mass", "right_skin"]);
    let got = m["result"]["volume"]["m3"].as_f64().unwrap();
    assert!((got - 8e-7).abs() < 1e-15, "{got}");
}

#[test]
fn mirrors_and_splits_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "bracket"]);
    p.ok(&[
        "feature", "add", "bracket", "box", "--id", "half", "--param", "x=20", "--param", "y=10",
        "--param", "z=5",
    ]);
    p.ok(&[
        "feature",
        "add",
        "bracket",
        "plane",
        "--id",
        "mid",
        "--by",
        "offset",
        "--from",
        "yz",
        "--distance",
        "0",
    ]);
    // Half a bracket mirrored about a datum plane: one solid, joined.
    let v = p.ok(&[
        "feature",
        "add",
        "bracket",
        "mirror",
        "--id",
        "m",
        "--solid",
        "half",
        "--plane",
        "bracket/mid",
    ]);
    assert_eq!(v["feature"]["operation"], "join");
    let model = p.ok(&["inspect", "bracket"]);
    assert_eq!(model["bodies"].as_array().unwrap().len(), 1);
    // A new copy.
    p.ok(&[
        "feature",
        "add",
        "bracket",
        "mirror",
        "--id",
        "c",
        "--solid",
        "half",
        "--plane",
        "zx",
        "--operation",
        "new",
    ]);
    let model = p.ok(&["inspect", "bracket"]);
    assert_eq!(model["bodies"].as_array().unwrap().len(), 2);
    // A split by the plane xy moved up, flipped; then a trim.
    p.ok(&["part", "create", "housing"]);
    p.ok(&[
        "feature", "add", "housing", "box", "--id", "h", "--param", "x=40", "--param", "y=30",
        "--param", "z=20",
    ]);
    p.ok(&[
        "feature",
        "add",
        "housing",
        "plane",
        "--id",
        "parting",
        "--by",
        "offset",
        "--from",
        "xy",
        "--distance",
        "8",
    ]);
    p.ok(&[
        "feature",
        "add",
        "housing",
        "split",
        "--id",
        "s",
        "--target",
        "h",
        "--plane",
        "housing/parting",
        "--flip",
    ]);
    let r = p.ok(&["rebuild", "housing"]);
    let s = r["parts"][0]["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["id"] == "s")
        .unwrap()
        .clone();
    assert_eq!(s["solids"], json!(["h", "s"]));
    assert_eq!(s["split"]["flip"], true);
    let shown = p.ok(&["feature", "show", "housing", "s"]);
    assert_eq!(
        (&shown["plane"], &shown["keep"]),
        (&json!("housing/parting"), &json!("both")),
        "{shown}"
    );
    p.ok(&[
        "feature", "edit", "housing", "s", "--keep", "behind", "--flip", "false",
    ]);
    let model = p.ok(&["inspect", "housing"]);
    assert_eq!(model["bodies"].as_array().unwrap().len(), 1);
    // Undone through the daemon (the log is the daemon's), both sides again.
    let (code, v) = p.run_in(&p.daemon, "", &["undo"]);
    assert_eq!(code, 0, "{v}");
    let (_, v) = p.run_in(&p.daemon, "", &["inspect", "housing"]);
    assert_eq!(v["result"]["bodies"].as_array().unwrap().len(), 2, "{v}");
    // An axis isn't a plane.
    p.fails(
        &[
            "feature", "add", "housing", "split", "--id", "bad", "--target", "h", "--plane", "z",
        ],
        "reference_wrong_kind",
        1,
    );
}

#[test]
fn paths_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "bracket"]);
    p.ok(&[
        "feature", "add", "bracket", "box", "--id", "base", "--param", "x=20", "--param", "y=10",
        "--param", "z=5",
    ]);
    let body = p.ok(&["inspect", "bracket", "base"])["bodies"][0].clone();
    let vertex = |at: [f64; 3]| -> String {
        body["vertices"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| (0..3).all(|k| (v["point"][k].as_f64().unwrap() - at[k]).abs() < 1e-9))
            .map(|v| v["name"].as_str().unwrap().to_owned())
            .unwrap()
    };
    let edge = |a: [f64; 3], b: [f64; 3]| -> String {
        let (a, b) = (vertex(a), vertex(b));
        let e = body["edges"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| (e["start"] == a && e["end"] == b) || (e["start"] == b && e["end"] == a))
            .unwrap();
        format!("bracket/base/{}", e["name"].as_str().unwrap())
    };
    // The box's four upright edges rounded, so its top rim is one tangent
    // chain.
    let mut fillet = vec![
        "feature", "add", "bracket", "fillet", "--id", "f", "--radius", "2mm",
    ];
    let uprights: Vec<String> = [(0.0, 0.0), (0.02, 0.0), (0.02, 0.01), (0.0, 0.01)]
        .iter()
        .map(|(x, y)| edge([*x, *y, 0.0], [*x, *y, 0.005]))
        .collect();
    for e in &uprights {
        fillet.extend(["--edge", e]);
    }
    p.ok(&fillet);
    let front = edge([0.0, 0.0, 0.005], [0.02, 0.0, 0.005]);
    // A path round the rim from one edge of it, grown by --propagate.
    let r = p.ok(&[
        "feature",
        "add",
        "bracket",
        "path",
        "--id",
        "rim",
        "--segment",
        &front,
        "--propagate",
    ]);
    assert_eq!(
        r["feature"]["segments"],
        json!([{"curve": front, "propagate": true}]),
        "{r}"
    );
    // A helix, and a path along it.
    p.ok(&[
        "feature", "add", "bracket", "helix", "--id", "h", "--axis", "z", "--radius", "8mm",
        "--pitch", "2mm", "--turns", "10", "--hand", "left",
    ]);
    p.ok(&[
        "feature",
        "add",
        "bracket",
        "path",
        "--id",
        "w",
        "--segment",
        "h",
    ]);
    let r = p.ok(&["rebuild", "bracket"]);
    let report = |id: &str| -> Value {
        r["parts"][0]["features"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["id"] == id)
            .unwrap()
            .clone()
    };
    let rim = &report("rim")["path"];
    assert_eq!(rim["closed"], true, "{rim}");
    assert_eq!(rim["segments"].as_array().unwrap().len(), 8);
    assert_eq!(report("h")["helix"]["helix"]["hand"], "left");
    // Measured, its length is certified.
    let m = p.ok(&["measure", "bracket/rim"]);
    let want = 0.032 + 0.012 + core::f64::consts::TAU * 0.002;
    assert!(
        (m["length"]["m"].as_f64().unwrap() - want).abs() < 1e-12,
        "{m}"
    );
    // As the app draws it: the helix as a polyline, at its part's
    // revision; what isn't a path is refused.
    let g = p.ok(&["path", "get", "bracket", "h", "--quality", "coarse"]);
    assert_eq!(g["type"], "helix");
    assert_eq!(g["closed"], false);
    assert_eq!(g["revision"], r["parts"][0]["revision"]);
    assert!(g["polyline"].as_array().unwrap().len() > 10, "{g}");
    p.fails(
        &["path", "get", "bracket", "base"],
        "reference_wrong_kind",
        1,
    );
    // Refusals: --propagate before any --segment, a curve that isn't one,
    // what a path reads deleted.
    p.fails(
        &[
            "feature",
            "add",
            "bracket",
            "path",
            "--propagate",
            "--segment",
            &front,
        ],
        "usage",
        2,
    );
    p.fails(
        &["feature", "add", "bracket", "path", "--segment", "origin"],
        "invalid_document",
        1,
    );
    p.fails(&["feature", "delete", "bracket", "h"], "has_dependents", 1);
    // Edited by field, and the edit undone through the daemon.
    p.ok(&["feature", "edit", "bracket", "h", "--turns", "5"]);
    let show = p.ok(&["feature", "show", "bracket", "h"]);
    assert_eq!(show["turns"]["value"], "5");
    let (code, v) = p.run_in(&p.daemon, "", &["undo"]);
    assert_eq!(code, 0, "{v}");
    let (_, v) = p.run_in(&p.daemon, "", &["feature", "show", "bracket", "h"]);
    assert_eq!(v["result"]["turns"]["value"], "10");
    let f = fs::read_to_string(p.direct.join("parts/bracket/features/rim.json")).unwrap();
    assert!(
        f.contains("\"format\": 7") && f.contains("\"propagate\": true"),
        "{f}"
    );
}

#[test]
fn sweeps_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "bar"]);
    // A square on xy, and a line up z drawn on zx (its x is z).
    p.ok(&[
        "feature", "add", "bar", "sketch", "--id", "s", "--plane", "xy",
    ]);
    p.ok(&[
        "sketch",
        "edit",
        "bar",
        "s",
        r#"[{"op": "add", "id": "p1", "type": "point", "at": [-2, -2]},
            {"op": "add", "id": "p2", "type": "point", "at": [2, -2]},
            {"op": "add", "id": "p3", "type": "point", "at": [2, 2]},
            {"op": "add", "id": "p4", "type": "point", "at": [-2, 2]},
            {"op": "add", "id": "l1", "type": "line", "start": "p1", "end": "p2"},
            {"op": "add", "id": "l2", "type": "line", "start": "p2", "end": "p3"},
            {"op": "add", "id": "l3", "type": "line", "start": "p3", "end": "p4"},
            {"op": "add", "id": "l4", "type": "line", "start": "p4", "end": "p1"}]"#,
    ]);
    p.ok(&[
        "feature", "add", "bar", "sketch", "--id", "up", "--plane", "zx",
    ]);
    p.ok(&[
        "sketch",
        "edit",
        "bar",
        "up",
        r#"[{"op": "add", "id": "a", "type": "point", "at": [0, 0]},
            {"op": "add", "id": "b", "type": "point", "at": [20, 0]},
            {"op": "add", "id": "l1", "type": "line", "start": "a", "end": "b"}]"#,
    ]);
    // A twisted bar: the law it chose (minimal: the path is no helix) is
    // written.
    let r = p.ok(&[
        "feature",
        "add",
        "bar",
        "sweep",
        "--id",
        "w",
        "--sketch",
        "s",
        "--path",
        "bar/up/l1",
        "--twist",
        "90",
    ]);
    assert_eq!(r["feature"]["law"], "minimal", "{r}");
    let f = fs::read_to_string(p.direct.join("parts/bar/features/w.json")).unwrap();
    assert!(
        f.contains("\"format\": 8") && f.contains("\"law\": \"minimal\""),
        "{f}"
    );
    let rebuilt = p.ok(&["rebuild", "bar"]);
    let w = rebuilt["parts"][0]["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["id"] == "w")
        .unwrap()
        .clone();
    assert_eq!(w["ok"], true, "{w}");
    assert_eq!(
        w["sweep"]["path"]["segments"][0]["from"], "bar/up/l1",
        "{w}"
    );
    // Binormal about x and scaled: an edit by field, undone through the
    // daemon.
    p.ok(&[
        "feature",
        "edit",
        "bar",
        "w",
        "--law",
        "binormal",
        "--direction",
        "x",
        "--scale",
        "0.5",
    ]);
    let show = p.ok(&["feature", "show", "bar", "w"]);
    assert_eq!(show["law"], "binormal", "{show}");
    assert_eq!(show["direction"], "x", "{show}");
    assert_eq!(show["scale"]["value"], "0.5", "{show}");
    assert_eq!(show["twist"]["value"], "90 deg", "{show}");
    let (code, v) = p.run_in(&p.daemon, "", &["undo"]);
    assert_eq!(code, 0, "{v}");
    let (_, v) = p.run_in(&p.daemon, "", &["feature", "show", "bar", "w"]);
    assert_eq!(v["result"]["law"], "minimal", "{v}");
    // Refusals: no path, a law ryucad doesn't know, what the sweep reads
    // deleted.
    p.fails(
        &["feature", "add", "bar", "sweep", "--sketch", "s"],
        "invalid_param",
        1,
    );
    p.fails(
        &[
            "feature",
            "add",
            "bar",
            "sweep",
            "--sketch",
            "s",
            "--path",
            "bar/up/l1",
            "--law",
            "frenet",
        ],
        "invalid_param",
        1,
    );
    p.fails(&["feature", "delete", "bar", "s"], "has_dependents", 1);
    p.fails(&["feature", "delete", "bar", "up"], "has_dependents", 1);
}

#[test]
fn surfaces_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "skin"]);
    p.ok(&[
        "feature", "add", "skin", "sketch", "--id", "s1", "--plane", "xy",
    ]);
    p.ok(&[
        "sketch",
        "edit",
        "skin",
        "s1",
        r#"[{"op": "add", "id": "o", "type": "point", "at": [0, 0]},
            {"op": "add", "id": "p", "type": "point", "at": [10, 0]},
            {"op": "add", "id": "q", "type": "point", "at": [0, 10]},
            {"op": "add", "id": "a1", "type": "arc", "center": "o", "start": "p", "end": "q"}]"#,
    ]);
    let v = p.ok(&[
        "feature",
        "add",
        "skin",
        "extrude",
        "--sketch",
        "s1",
        "--loop",
        "a1",
        "--surface",
        "--length",
        "20",
        "--id",
        "wall",
    ]);
    assert_eq!(v["feature"]["surface"], true, "{v}");
    let r = p.ok(&["rebuild", "skin"]);
    assert_eq!(r["parts"][0]["solids"][0]["kind"], "sheet", "{r}");
    // A join to the wall is refused in the agent's terms (a cut trims
    // it since 18.C).
    let e = p.fails(
        &[
            "feature",
            "add",
            "skin",
            "box",
            "--param",
            "x=1",
            "--param",
            "y=1",
            "--param",
            "z=1",
            "--operation",
            "join",
            "--target",
            "wall",
        ],
        "wrong_body_kind",
        1,
    );
    assert_eq!(e["details"]["solid"], "wall", "{e}");
    // A planar face of a square.
    p.ok(&[
        "feature", "add", "skin", "sketch", "--id", "s6", "--plane", "xy",
    ]);
    p.ok(&[
        "sketch",
        "edit",
        "skin",
        "s6",
        r#"[{"op": "add", "id": "p1", "type": "point", "at": [20, 0]},
            {"op": "add", "id": "p2", "type": "point", "at": [30, 0]},
            {"op": "add", "id": "p3", "type": "point", "at": [30, 10]},
            {"op": "add", "id": "p4", "type": "point", "at": [20, 10]},
            {"op": "add", "id": "l1", "type": "line", "start": "p1", "end": "p2"},
            {"op": "add", "id": "l2", "type": "line", "start": "p2", "end": "p3"},
            {"op": "add", "id": "l3", "type": "line", "start": "p3", "end": "p4"},
            {"op": "add", "id": "l4", "type": "line", "start": "p4", "end": "p1"}]"#,
    ]);
    p.ok(&[
        "feature", "add", "skin", "planar", "--sketch", "s6", "--id", "pad",
    ]);
    let m = p.ok(&["measure", "skin/pad"]);
    let area = m["area"]["m2"].as_f64().unwrap();
    assert!((area - 1e-4).abs() < 1e-12, "{m}");
    // An edit keeps it a surface, until --surface false.
    let v = p.ok(&["feature", "edit", "skin", "wall", "--length", "25"]);
    assert_eq!(v["feature"]["surface"], true, "{v}");
    let v = p.ok(&[
        "feature", "edit", "skin", "pad", "--sketch", "s6", "--loop", "l1",
    ]);
    assert_eq!(
        v["feature"]["profile"]["loops"],
        serde_json::json!(["l1"]),
        "{v}"
    );
    // The daemon logged the planar face, the wall's edit and the face's:
    // three undos take the face away.
    for _ in 0..3 {
        let (code, v) = p.run_in(&p.daemon, "", &["undo"]);
        assert_eq!(code, 0, "{v}");
    }
    let (_, l) = p.run_in(&p.daemon, "", &["feature", "list", "skin"]);
    assert!(!l.to_string().contains("\"pad\""), "{l}");
}

/// The ops of a 10 mm square from `(x, y)`: points `p1`..`p4`, lines
/// `l1`..`l4`.
fn square_10(x: f64, y: f64) -> String {
    let p = [[x, y], [x + 10.0, y], [x + 10.0, y + 10.0], [x, y + 10.0]];
    let mut ops = Vec::new();
    for (i, q) in p.iter().enumerate() {
        ops.push(
            serde_json::json!({"op": "add", "id": format!("p{}", i + 1), "type": "point", "at": q}),
        );
    }
    for i in 1..=4 {
        ops.push(
            serde_json::json!({"op": "add", "id": format!("l{i}"), "type": "line",
                                    "start": format!("p{i}"), "end": format!("p{}", i % 4 + 1)}),
        );
    }
    serde_json::Value::Array(ops).to_string()
}

/// The faces of `feature`'s body in part `p`, each `p/<feature>/<name>`,
/// with the z of their plane's origin (bottom to top for a box).
fn faces_by_z(p: &Pair, feature: &str) -> Vec<(String, f64)> {
    let body = p.ok(&["inspect", "p", feature])["bodies"][0].clone();
    let mut out: Vec<(String, f64)> = body["faces"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            let z = f["surface"]["frame"]["origin"][2].as_f64().unwrap_or(0.0);
            (format!("p/{feature}/{}", f["name"].as_str().unwrap()), z)
        })
        .collect();
    out.sort_by(|a, b| a.1.total_cmp(&b.1));
    out
}

#[test]
fn fills_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "p"]);
    p.ok(&[
        "feature", "add", "p", "sketch", "--id", "s", "--plane", "xy",
    ]);
    p.ok(&["sketch", "edit", "p", "s", &square_10(0.0, 0.0)]);
    let v = p.ok(&[
        "feature",
        "add",
        "p",
        "fill",
        "--id",
        "f",
        "--curve",
        "p/s/l1",
        "--curve",
        "p/s/l2",
        "--curve",
        "p/s/l3",
        "--curve",
        "p/s/l4",
        "--tolerance",
        "0.002mm",
    ]);
    assert_eq!(v["feature"]["tolerance"]["value"], "0.002 mm", "{v}");
    assert_eq!(v["feature"]["sides"][3]["curve"], "p/s/l4", "{v}");
    p.ok(&[
        "feature", "add", "p", "box", "--id", "b", "--param", "x=10", "--param", "y=10", "--param",
        "z=10", "--origin", "20,0,0",
    ]);
    let faces = faces_by_z(&p, "b");
    let (bottom, top) = (&faces[0].0, &faces[faces.len() - 1].0);
    let v = p.ok(&["feature", "add", "p", "extract", "--id", "x", "--face", top]);
    assert_eq!(v["feature"]["faces"], serde_json::json!([top]), "{v}");
    let v = p.ok(&[
        "feature", "add", "p", "extract", "--id", "x2", "--face", top, "--face", bottom,
    ]);
    assert_eq!(v["feature"]["faces"].as_array().unwrap().len(), 2, "{v}");
    let r = p.ok(&["rebuild", "p"]);
    let kinds: Vec<&Value> = r["parts"][0]["solids"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|x| x["solid"] == "x" || x["solid"] == "f")
        .map(|x| &x["kind"])
        .collect();
    assert_eq!(
        kinds,
        [&serde_json::json!("sheet"), &serde_json::json!("sheet")],
        "{r}"
    );
    // An edge of the box (two faces) asked tangent is refused at rebuild.
    let edge = p.ok(&["inspect", "p", "b"])["bodies"][0]["edges"][0]["name"]
        .as_str()
        .unwrap()
        .to_owned();
    let (code, v) = p.both_from(
        "",
        &[
            "feature",
            "add",
            "p",
            "fill",
            "--id",
            "g",
            "--edge",
            &format!("p/b/{edge}"),
            "--tangent",
            "--curve",
            "p/s/l2",
            "--curve",
            "p/s/l3",
        ],
    );
    assert_eq!((code, &v["ok"]), (0, &Value::Bool(true)), "{v}");
    let (_, r) = p.both_from("", &["rebuild", "p"]);
    assert!(r.to_string().contains("fill_failed"), "{r}");
    let (code, v) = p.run_in(&p.daemon, "", &["undo"]);
    assert_eq!(code, 0, "{v}");
    let (_, l) = p.run_in(&p.daemon, "", &["feature", "list", "p"]);
    assert!(!l.to_string().contains("\"g\""), "{l}");
}

#[test]
fn sew_and_thicken_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "p"]);
    p.ok(&[
        "feature", "add", "p", "box", "--id", "b", "--param", "x=10", "--param", "y=10", "--param",
        "z=10",
    ]);
    let faces = faces_by_z(&p, "b");
    let mut sheets = Vec::new();
    for (k, (f, _)) in faces.iter().enumerate() {
        let id = format!("x{k}");
        p.ok(&["feature", "add", "p", "extract", "--id", &id, "--face", f]);
        sheets.push(id);
    }
    let mut args: Vec<&str> = vec!["feature", "add", "p", "sew", "--id", "sw"];
    for s in &sheets {
        args.extend(["--sheet", s.as_str()]);
    }
    let v = p.ok(&args);
    assert_eq!(v["feature"]["solid"], true, "{v}");
    let kind = |p: &Pair, solid: &str| -> Value {
        let r = p.ok(&["rebuild", "p"]);
        r["parts"][0]["solids"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["solid"] == solid)
            .map(|x| x["kind"].clone())
            .unwrap_or_else(|| panic!("{r}"))
    };
    assert_eq!(kind(&p, "sw"), "solid");
    p.ok(&["feature", "edit", "p", "sw", "--no-solid"]);
    assert_eq!(kind(&p, "sw"), "sheet");
    p.ok(&[
        "feature", "add", "p", "sketch", "--id", "s", "--plane", "xy",
    ]);
    p.ok(&["sketch", "edit", "p", "s", &square_10(20.0, 0.0)]);
    p.ok(&[
        "feature", "add", "p", "planar", "--id", "pf", "--sketch", "s",
    ]);
    let v = p.ok(&[
        "feature", "add", "p", "thicken", "--id", "t", "--sheet", "pf", "--front", "2mm",
    ]);
    assert_eq!(v["feature"]["front"]["value"], "2 mm", "{v}");
    let v = p.ok(&["feature", "edit", "p", "t", "--back", "1mm"]);
    assert_eq!(v["feature"]["back"]["value"], "1 mm", "{v}");
    assert_eq!(kind(&p, "t"), "solid");
    p.ok(&[
        "feature", "add", "p", "box", "--id", "c", "--param", "x=10", "--param", "y=10", "--param",
        "z=10", "--origin", "40,0,0",
    ]);
    let c = faces_by_z(&p, "c");
    let top = &c[c.len() - 1].0;
    let v = p.ok(&[
        "feature",
        "add",
        "p",
        "thicken",
        "--id",
        "tj",
        "--face",
        top,
        "--front",
        "3mm",
        "--operation",
        "join",
        "--target",
        "c",
    ]);
    assert_eq!(v["feature"]["operation"], "join", "{v}");
    p.fails(
        &[
            "feature", "add", "p", "sew", "--sheet", "pf", "--sheet", "x0",
        ],
        "body_consumed",
        1,
    );
    let (code, v) = p.run_in(&p.daemon, "", &["undo"]);
    assert_eq!(code, 0, "{v}");
    let (code, v) = p.run_in(&p.daemon, "", &["redo"]);
    assert_eq!(code, 0, "{v}");
}

#[test]
fn trims_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "p"]);
    // A wall across where box `h` stands, and a box `k` over its top half.
    p.ok(&[
        "feature", "add", "p", "sketch", "--id", "s", "--plane", "xy",
    ]);
    let line = serde_json::json!([
        {"op": "add", "id": "a", "type": "point", "at": [5, -5]},
        {"op": "add", "id": "b", "type": "point", "at": [5, 15]},
        {"op": "add", "id": "l1", "type": "line", "start": "a", "end": "b"}
    ])
    .to_string();
    p.ok(&["sketch", "edit", "p", "s", &line]);
    p.ok(&[
        "feature",
        "add",
        "p",
        "extrude",
        "--sketch",
        "s",
        "--surface",
        "--length",
        "20mm",
        "--id",
        "w",
    ]);
    p.ok(&[
        "feature", "add", "p", "box", "--id", "h", "--param", "x=10", "--param", "y=10", "--param",
        "z=10",
    ]);
    p.ok(&[
        "feature",
        "add",
        "p",
        "box",
        "--id",
        "k",
        "--param",
        "x=20",
        "--param",
        "y=30",
        "--param",
        "z=20",
        "--origin",
        "-5,-10,10",
    ]);
    p.ok(&[
        "feature", "add", "p", "split", "--target", "h", "--tool", "w", "--id", "sp",
    ]);
    p.ok(&[
        "feature", "add", "p", "split", "--target", "w", "--tool", "k", "--keep", "behind", "--id",
        "t",
    ]);
    let line_of = |r: &Value, id: &str| -> Value {
        r["parts"][0]["features"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["id"] == id)
            .cloned()
            .unwrap_or_else(|| panic!("{id}: {r}"))
    };
    let r = p.ok(&["rebuild", "p"]);
    let sp = line_of(&r, "sp");
    let sides = sp["split"]["sides"].as_array().unwrap();
    assert_eq!(sides.len(), 2, "{sp}");
    assert!(sides.iter().all(|x| x["kind"] == "solid"), "{sp}");
    assert_eq!(line_of(&r, "t")["split"]["trim"], true, "{r}");
    p.ok(&[
        "export",
        "p",
        "--out",
        "x.step",
        "--time-stamp",
        "2026-11-09T00:00:00",
    ]);
    let step = fs::read_to_string(p.direct.join("x.step")).unwrap();
    assert!(step.contains("SHELL_BASED_SURFACE_MODEL"));
    p.ok(&[
        "export",
        "p",
        "--out",
        "x.3mf",
        "--time-stamp",
        "2026-11-09T00:00:00",
    ]);
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(
        fs::read(p.daemon.join("x.3mf")).unwrap(),
    ))
    .unwrap();
    let mut model = String::new();
    std::io::Read::read_to_string(&mut z.by_name("3D/3dmodel.model").unwrap(), &mut model).unwrap();
    assert!(model.contains("type=\"surface\""), "{model}");
    // Through the daemon: undo takes the trim back.
    let (code, v) = p.run_in(&p.daemon, "", &["undo"]);
    assert_eq!(code, 0, "{v}");
    let (code, v) = p.run_in(&p.daemon, "", &["rebuild", "p"]);
    assert_eq!(code, 0, "{v}");
    assert!(
        v["result"]["parts"][0]["features"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["id"] != "t"),
        "{v}"
    );
}

#[test]
fn lofts_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "duct"]);
    // A square on xy, and another on a datum plane 10 mm above it.
    p.ok(&[
        "feature", "add", "duct", "sketch", "--id", "s1", "--plane", "xy",
    ]);
    p.ok(&[
        "sketch",
        "edit",
        "duct",
        "s1",
        r#"[{"op": "add", "id": "p1", "type": "point", "at": [-2, -2]},
            {"op": "add", "id": "p2", "type": "point", "at": [2, -2]},
            {"op": "add", "id": "p3", "type": "point", "at": [2, 2]},
            {"op": "add", "id": "p4", "type": "point", "at": [-2, 2]},
            {"op": "add", "id": "l1", "type": "line", "start": "p1", "end": "p2"},
            {"op": "add", "id": "l2", "type": "line", "start": "p2", "end": "p3"},
            {"op": "add", "id": "l3", "type": "line", "start": "p3", "end": "p4"},
            {"op": "add", "id": "l4", "type": "line", "start": "p4", "end": "p1"}]"#,
    ]);
    p.ok(&[
        "feature",
        "add",
        "duct",
        "plane",
        "--id",
        "d",
        "--by",
        "offset",
        "--from",
        "xy",
        "--distance",
        "10",
    ]);
    p.ok(&[
        "feature", "add", "duct", "sketch", "--id", "s2", "--plane", "duct/d",
    ]);
    p.ok(&[
        "sketch",
        "edit",
        "duct",
        "s2",
        r#"[{"op": "add", "id": "p1", "type": "point", "at": [-2, -2]},
            {"op": "add", "id": "p2", "type": "point", "at": [2, -2]},
            {"op": "add", "id": "p3", "type": "point", "at": [2, 2]},
            {"op": "add", "id": "p4", "type": "point", "at": [-2, 2]},
            {"op": "add", "id": "l1", "type": "line", "start": "p1", "end": "p2"},
            {"op": "add", "id": "l2", "type": "line", "start": "p2", "end": "p3"},
            {"op": "add", "id": "l3", "type": "line", "start": "p3", "end": "p4"},
            {"op": "add", "id": "l4", "type": "line", "start": "p4", "end": "p1"}]"#,
    ]);
    // The second section pinned to start at p2, a weighted start tangent:
    // each --loop narrows the --section before it.
    let r = p.ok(&[
        "feature",
        "add",
        "duct",
        "loft",
        "--id",
        "l",
        "--section",
        "s1",
        "--section",
        "duct/s2",
        "--loop",
        "p2",
        "--start-tangent",
        "normal",
        "--start-weight",
        "1.5",
    ]);
    assert_eq!(
        r["feature"]["sections"],
        json!([{"sketch": "s1"}, {"sketch": "s2", "loops": ["p2"]}]),
        "{r}"
    );
    let f = fs::read_to_string(p.direct.join("parts/duct/features/l.json")).unwrap();
    assert!(f.contains("\"format\": 8"), "{f}");
    let rebuilt = p.ok(&["rebuild", "duct"]);
    let l = rebuilt["parts"][0]["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["id"] == "l")
        .unwrap()
        .clone();
    assert_eq!(l["ok"], true, "{l}");
    assert_eq!(l["loft"]["sections"][1]["loops"][0]["start"], "p2", "{l}");
    // What the app draws of it: each section, each loop from its start.
    let drawn = p.ok(&["sweep", "get", "duct", "l"]);
    assert_eq!(drawn["type"], "loft", "{drawn}");
    assert_eq!(drawn["sections"][1]["loops"][0]["start"], "p2", "{drawn}");
    assert_eq!(
        drawn["sections"][1]["loops"][0]["start_m"],
        json!([0.002, -0.002, 0.01]),
        "{drawn}"
    );
    p.fails(&["sweep", "get", "duct", "s1"], "reference_wrong_kind", 1);
    // An end tangent by field, undone through the daemon.
    p.ok(&["feature", "edit", "duct", "l", "--end-tangent", "z"]);
    let show = p.ok(&["feature", "show", "duct", "l"]);
    assert_eq!(show["end_tangent"]["direction"], "z", "{show}");
    assert_eq!(show["start_tangent"]["weight"]["value"], "1.5", "{show}");
    let (code, v) = p.run_in(&p.daemon, "", &["undo"]);
    assert_eq!(code, 0, "{v}");
    let (_, v) = p.run_in(&p.daemon, "", &["feature", "show", "duct", "l"]);
    assert!(v["result"].get("end_tangent").is_none(), "{v}");
    // Refusals: a --loop before any --section, one section, what the
    // loft reads deleted.
    p.fails(
        &[
            "feature",
            "add",
            "duct",
            "loft",
            "--loop",
            "p1",
            "--section",
            "s1",
            "--section",
            "s2",
        ],
        "usage",
        2,
    );
    p.fails(
        &["feature", "add", "duct", "loft", "--section", "s1"],
        "invalid_param",
        1,
    );
    p.fails(&["feature", "delete", "duct", "s1"], "has_dependents", 1);
}

#[test]
fn materials_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "bracket"]);
    let set = p.ok(&[
        "materials",
        "set",
        "steel",
        "--density",
        "7850 kg/m^3",
        "--default",
    ]);
    assert_eq!(set["created"], true, "{set}");
    let rev = set["project_revision"].as_str().unwrap().to_owned();
    p.ok(&[
        "materials",
        "set",
        "aluminium 6061",
        "--density",
        "2.7 g/cm^3",
        "--colour",
        "#b8bcc2",
        "--expect",
        &rev,
    ]);
    p.fails(
        &[
            "materials",
            "set",
            "brass",
            "--density",
            "8.5 g/cm^3",
            "--expect",
            &rev,
        ],
        "conflict",
        1,
    );
    p.fails(
        &["materials", "set", "brass", "--density", "8.5"],
        "invalid_quantity",
        1,
    );
    // As an agent would write it: `props set` would give each project an
    // ID of its own, and the two answers would differ.
    p.write(
        "parts/bracket/properties.json",
        &ryucad::doc::canonical::to_string(&json!({
            "format": 1, "kind": "ryupdm.properties", "material": "aluminium 6061"
        })),
    );
    let list = p.ok(&["materials", "list"]);
    assert_eq!(list["default"], "steel", "{list}");
    assert_eq!(list["materials"][0]["parts"], json!(["bracket"]), "{list}");
    p.fails(
        &["materials", "delete", "aluminium 6061"],
        "has_dependents",
        1,
    );
    // The bracket's mass at aluminium's density; with no material and no
    // default a part gives its geometry and a warning.
    p.ok(&[
        "feature", "add", "bracket", "box", "--id", "b", "--param", "x=10", "--param", "y=10",
        "--param", "z=10",
    ]);
    let m = p.ok(&["mass", "bracket"]);
    assert_eq!(m["mass"]["value"], "0.0027 kg", "{m}");
    assert_eq!(m["parts"][0]["material"], "aluminium 6061");
    p.ok(&["part", "create", "loose"]);
    p.ok(&[
        "feature", "add", "loose", "box", "--id", "b", "--param", "x=10", "--param", "y=10",
        "--param", "z=10",
    ]);
    p.ok(&["materials", "delete", "steel"]);
    assert_eq!(p.ok(&["materials", "list"])["default"], json!(null));
    let (code, v) = p.both_from("", &["mass", "loose"]);
    assert_eq!(code, 0, "{v}");
    assert!(
        v["warnings"][0].as_str().unwrap().contains("no material"),
        "{v}"
    );
    assert!(v["result"].get("mass").is_none(), "{v}");
    // In a session, the delete is one undoable change.
    let (code, v) = p.run_in(&p.daemon, "", &["undo"]);
    assert_eq!((code, &v["ok"]), (0, &json!(true)), "{v}");
    let (_, v) = p.run_in(&p.daemon, "", &["materials", "list"]);
    assert_eq!(v["result"]["default"], "steel", "{v}");
}

#[test]
fn named_views_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "p"]);
    p.ok(&[
        "feature", "add", "p", "box", "--id", "b", "--param", "x=40", "--param", "y=20", "--param",
        "z=10",
    ]);
    let rev = p.ok(&["view", "list", "p"])["revisions"]["p"]
        .as_str()
        .unwrap()
        .to_owned();
    let saved = p.ok(&[
        "view",
        "save",
        "p",
        "detail",
        "--eye",
        "100,-80,60",
        "--target",
        "0,0,0",
        "--up",
        "0,0,1",
        "--ortho",
        "70",
        "--expect",
        &rev,
    ]);
    assert_eq!(saved["camera"]["eye"], json!([0.1, -0.08, 0.06]), "{saved}");
    assert_eq!(
        saved["camera"]["projection"],
        json!({"orthographic": {"height": 0.07}})
    );
    assert!(p.direct.join("parts/p/views/detail.json").is_file());
    p.fails(
        &[
            "view", "save", "p", "other", "--eye", "1,1,1", "--target", "0,0,0", "--up", "0,0,1",
            "--expect", &rev,
        ],
        "conflict",
        1,
    );
    p.fails(
        &[
            "view", "save", "p", "iso", "--eye", "1,1,1", "--target", "0,0,0", "--up", "0,0,1",
        ],
        "invalid_id",
        1,
    );
    // A render restores it, and draws the origin when asked.
    let r = p.ok(&[
        "render", "p", "--out", "a.png", "--size", "160x120", "--view", "detail", "--origin",
    ]);
    assert_eq!(r["camera"], saved["camera"], "{r}");
    let r = p.ok(&[
        "render",
        "--out",
        "b.png",
        "--size",
        "160x120",
        "--view",
        "back_bottom_left",
    ]);
    assert!(r["camera"]["eye"][0].as_f64().unwrap() < 0.0, "{r}");
    p.ok(&["view", "rename", "p", "detail", "close"]);
    let list = p.ok(&["view", "list"]);
    assert_eq!(list["views"][0]["view"], "close", "{list}");
    p.fails(&["view", "delete", "p", "detail"], "view_not_found", 1);
    // In a session, the camera restores it too; with no daemon there is
    // no camera to set.
    let (code, v) = p.run_in(&p.daemon, "", &["camera", "--view", "close"]);
    assert_eq!((code, &v["result"]["camera"]), (0, &saved["camera"]), "{v}");
    let (code, v) = p.run_in(&p.daemon, "", &["view", "save", "p", "mine"]);
    assert_eq!((code, &v["result"]["camera"]), (0, &saved["camera"]), "{v}");
    let (_, v) = p.run_in(&p.daemon, "", &["inspect", "p"]);
    let top = v["result"]["bodies"][0]["faces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| {
            f["surface"]["type"] == "plane"
                && f["surface"]["frame"]["z"][2].as_f64().unwrap()
                    * if f["reversed"] == true { -1.0 } else { 1.0 }
                    == 1.0
        })
        .map(|f| format!("p/b/{}", f["name"].as_str().unwrap()))
        .unwrap();
    let (code, v) = p.run_in(&p.daemon, "", &["camera", "--normal-to", &top]);
    assert_eq!(code, 0, "{v}");
    let eye = &v["result"]["camera"]["eye"];
    let target = &v["result"]["camera"]["target"];
    assert!(
        eye[2].as_f64().unwrap() > target[2].as_f64().unwrap(),
        "{v}"
    );
    let (code, v) = p.run_in(&p.daemon, "", &["view", "delete", "p", "close"]);
    assert_eq!(code, 0, "{v}");
    // One undoable change.
    let (code, v) = p.run_in(&p.daemon, "", &["undo"]);
    assert_eq!((code, &v["ok"]), (0, &json!(true)), "{v}");
    assert!(p.daemon.join("parts/p/views/close.json").is_file());
}

/// `ryucad follow` (#812): a window's, so a session's only; an agent
/// alone has no window to ask; named, one participant's window follows
/// another's camera, and --off stops it.
#[test]
fn follow_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    let (code, v) = p.run_in(&p.direct, "", &["follow"]);
    assert_eq!(
        (code, &v["error"]["code"]),
        (1, &json!("no_live_session")),
        "{v}"
    );
    // The agent alone: its own view can't follow itself.
    let (code, v) = p.run_in(&p.daemon, "", &["follow"]);
    assert_eq!(
        (code, &v["error"]["code"]),
        (1, &json!("invalid_param")),
        "{v}"
    );
    // The reviewer's view follows the agent.
    let (code, v) = p.run_in(
        &p.daemon,
        "",
        &["--as", "reviewer", "follow", "agent", "--for", "reviewer"],
    );
    assert_eq!(code, 0, "{v}");
    let agent = v["result"]["following"].as_str().unwrap().to_owned();
    let (_, list) = p.run_in(&p.daemon, "", &["participants"]);
    let reviewer = list["result"]["participants"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["name"] == "reviewer")
        .unwrap()
        .clone();
    assert_eq!(reviewer["following"], json!(agent));
    let (code, v) = p.run_in(&p.daemon, "", &["follow", "--for", "reviewer", "--off"]);
    assert_eq!((code, &v["result"]["following"]), (0, &Value::Null), "{v}");
}

#[test]
fn sections_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "p"]);
    p.ok(&[
        "feature", "add", "p", "box", "--id", "b", "--param", "x=40", "--param", "y=20", "--param",
        "z=10",
    ]);
    // Planes are a window's: with no daemon there is no window to cut.
    let (code, v) = p.run_in(&p.direct, "", &["section", "xy"]);
    assert_eq!(
        (code, &v["error"]["code"]),
        (1, &json!("no_live_session")),
        "{v}"
    );
    let cut = |args: &[&str]| {
        let (code, v) = p.run_in(&p.daemon, "", args);
        assert_eq!(code, 0, "{v}");
        v["result"]["sections"].clone()
    };
    assert_eq!(
        cut(&["section", "xy", "--offset", "5", "--flip"]),
        // A plane keeps no unit sibling (#1637): it is read back strictly.
        json!([{"origin_m": [0.0, 0.0, 0.005], "normal": [0.0, 0.0, -1.0]}])
    );
    assert_eq!(
        cut(&["section", "--origin", "1,2,3", "--normal", "0,0,2", "--add"]),
        json!([
            {"origin_m": [0.0, 0.0, 0.005], "normal": [0.0, 0.0, -1.0]},
            {"origin_m": [0.001, 0.002, 0.003], "normal": [0.0, 0.0, 1.0]}
        ])
    );
    assert_eq!(cut(&["section"]).as_array().unwrap().len(), 2);
    cut(&["section", "yz", "--add"]);
    let (code, v) = p.run_in(&p.daemon, "", &["section", "zx", "--add"]);
    assert_eq!(
        (code, &v["error"]["code"]),
        (1, &json!("invalid_param")),
        "{v}"
    );
    let (code, v) = p.run_in(&p.daemon, "", &["section", "front"]);
    assert_eq!(
        (code, &v["error"]["code"]),
        (1, &json!("invalid_param")),
        "{v}"
    );
    assert_eq!(cut(&["section", "--off"]), json!([]));
    // A render cuts with the planes it is given, either way.
    let r = p.ok(&[
        "render",
        "p",
        "--out",
        "cut.png",
        "--size",
        "80x60",
        "--section",
        "zx,offset=10,flip",
        "--section",
        "xy",
    ]);
    assert_eq!(r["width"], 80, "{r}");
    let cut_png = fs::read(p.direct.join("cut.png")).unwrap();
    assert_eq!(fs::read(p.daemon.join("cut.png")).unwrap(), cut_png);
    p.ok(&["render", "p", "--out", "whole.png", "--size", "80x60"]);
    assert_ne!(fs::read(p.direct.join("whole.png")).unwrap(), cut_png);
    p.fails(
        &["render", "p", "--out", "x.png", "--section", "xy,tilt=2"],
        "usage",
        2,
    );
}

#[test]
fn drawings_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "plate"]);
    p.ok(&[
        "feature", "add", "plate", "box", "--id", "base", "--param", "x=60", "--param", "y=30",
        "--param", "z=6",
    ]);
    let rev = p.ok(&["drawing", "list", "plate"])["revisions"]["plate"]
        .as_str()
        .unwrap()
        .to_owned();
    // A drawing of standard views, laid out: their places written back.
    let made = p.ok(&[
        "drawing", "create", "plate", "main", "--name", "Plate", "--views", "standard", "--expect",
        &rev,
    ]);
    assert_eq!(
        made["sheets"][0]["views"].as_array().unwrap().len(),
        4,
        "{made}"
    );
    assert_eq!(made["findings"], json!([]), "{made}");
    let text = fs::read_to_string(p.direct.join("parts/plate/drawings/main.json")).unwrap();
    let file: Value = serde_json::from_str(&text).unwrap();
    assert!(file["views"]["v1"]["at"].is_array(), "{file}");
    assert!(file["views"]["v2"]["offset"].is_string(), "{file}");
    // Its revision moved; the old one no longer writes.
    p.fails(
        &["drawing", "delete", "plate", "main", "--expect", &rev],
        "conflict",
        1,
    );
    // An edit: the top view dashed, a left view added.
    let edited = p.ok(&[
        "drawing",
        "edit",
        "plate",
        "main",
        "--ops",
        r#"[{"op": "set", "id": "v2", "fields": {"hidden": "dashed"}}]"#,
    ]);
    assert_eq!(edited["replaced"], true);
    p.ok(&[
        "drawing", "view", "add", "plate", "main", "--from", "v1", "--side", "left",
    ]);
    p.ok(&["drawing", "move", "plate", "main", "v1", "--at", "150,180"]);
    let got = p.ok(&["drawing", "get", "plate", "main"]);
    let views = got["sheets"][0]["views"].as_array().unwrap();
    assert_eq!(views.len(), 5);
    assert_eq!(views[0]["at_mm"], json!([150.0, 180.0]), "{got}");
    // A section of the top view at x = 20 mm: its letter given, placed
    // on the top view's row and its offset written back.
    p.ok(&[
        "drawing",
        "view",
        "add",
        "plate",
        "main",
        "--from",
        "v2",
        "--cut",
        "yz",
        "--cut-offset",
        "20",
    ]);
    let text = fs::read_to_string(p.direct.join("parts/plate/drawings/main.json")).unwrap();
    let file: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(file["views"]["v6"]["type"], "section", "{file}");
    assert_eq!(file["views"]["v6"]["label"], "A", "{file}");
    assert!(file["views"]["v6"]["offset"].is_string(), "{file}");
    // A detail of the front view about its corner.
    p.ok(&[
        "drawing", "view", "add", "plate", "main", "--from", "v1", "--centre", "0,0,0", "--radius",
        "5",
    ]);
    let got = p.ok(&["drawing", "get", "plate", "main"]);
    // Only the lint's findings (plan 9.C), none of the drawing's own.
    assert!(
        got["findings"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["lint"] == true),
        "{got}"
    );
    assert_eq!(got["sheets"][0]["views"].as_array().unwrap().len(), 7);
    // What the agent reads in words.
    let d = p.ok(&["drawing", "describe", "plate", "main"]);
    let words = d["sheets"][0]["views"][0]["text"].as_str().unwrap();
    assert!(words.starts_with("v1 (base) of plate"), "{words}");
    // A sheet as PNG and SVG, the whole drawing as PDF.
    p.ok(&["drawing", "render", "plate", "main", "--out", "s1.png"]);
    assert!(
        fs::read(p.direct.join("s1.png"))
            .unwrap()
            .starts_with(b"\x89PNG")
    );
    p.ok(&[
        "drawing", "render", "plate", "main", "--out", "s1.svg", "--format", "svg",
    ]);
    assert!(
        fs::read_to_string(p.direct.join("s1.svg"))
            .unwrap()
            .starts_with("<svg")
    );
    // A sheet as DXF, in inches.
    let dxf = p.ok(&[
        "drawing", "export", "plate", "main", "--out", "s1.dxf", "--unit", "in",
    ]);
    assert_eq!(
        (dxf["format"].as_str(), dxf["unit"].as_str()),
        (Some("dxf"), Some("in")),
        "{dxf}"
    );
    let bytes = fs::read_to_string(p.direct.join("s1.dxf")).unwrap();
    assert!(
        bytes.contains("AC1015") && bytes.contains("HATCH\n"),
        "{bytes}"
    );
    p.fails(
        &[
            "drawing", "export", "plate", "main", "--out", "x.pdf", "--unit", "in",
        ],
        "invalid_param",
        1,
    );
    let pdf = p.ok(&["drawing", "export", "plate", "main", "--out", "main.pdf"]);
    assert_eq!(pdf["sheets"], 1, "{pdf}");
    assert!(
        fs::read(p.direct.join("main.pdf"))
            .unwrap()
            .starts_with(b"%PDF")
    );
    p.fails(
        &[
            "drawing",
            "export",
            "plate",
            "main",
            "--out",
            "parts/plate/part.json",
            "--format",
            "pdf",
        ],
        "invalid_param",
        1,
    );
    p.fails(
        &["drawing", "get", "plate", "nothing"],
        "drawing_not_found",
        1,
    );
    // Laid out again from nothing, then renamed and deleted.
    let dry = p.ok(&["drawing", "layout", "plate", "main", "--dry-run"]);
    assert_eq!(dry["dry_run"], true);
    p.ok(&["drawing", "rename", "plate", "main", "front"]);
    assert!(p.direct.join("parts/plate/drawings/front.json").is_file());
    let checked = p.ok(&["check", "plate"]);
    assert!(
        checked["findings"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["source"] != "drawing" || f["lint"] == true),
        "{checked}"
    );
    p.ok(&["drawing", "delete", "plate", "front"]);
    assert_eq!(p.ok(&["drawing", "list"])["drawings"], json!([]));
}

#[test]
fn drawing_annotations_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "plate"]);
    p.ok(&[
        "feature", "add", "plate", "box", "--id", "base", "--param", "x=60", "--param", "y=30",
        "--param", "z=6",
    ]);
    p.ok(&["drawing", "create", "plate", "d"]);
    p.ok(&[
        "drawing", "view", "add", "plate", "d", "--orient", "top", "--at", "120,150",
    ]);
    // The end faces, seen edge on from above.
    let body = p.ok(&["inspect", "plate"])["bodies"][0].clone();
    let end = |x: f64| -> String {
        body["faces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| {
                let sign = if f["reversed"] == true { -1.0 } else { 1.0 };
                f["surface"]["frame"]["z"][0].as_f64().unwrap() * sign == x
            })
            .map(|f| format!("base/{}", f["name"].as_str().unwrap()))
            .unwrap()
    };
    let (left, right) = (end(-1.0), end(1.0));
    let got = p.ok(&[
        "drawing",
        "dim",
        "add",
        "plate",
        "d",
        "--view",
        "v1",
        "--type",
        "linear",
        "--a",
        &left,
        "--b",
        &right,
        "--along",
        "horizontal",
        "--tol",
        "0.1 mm",
    ]);
    let d1 = &got["sheets"][0]["annotations"][0];
    assert_eq!(d1["text"], "60.00 ±0.10", "{got}");
    p.ok(&[
        "drawing", "gdt", "add", "plate", "d", "--view", "v1", "--letter", "A", "--on", &left,
    ]);
    p.ok(&[
        "drawing",
        "gdt",
        "add",
        "plate",
        "d",
        "--view",
        "v1",
        "--characteristic",
        "perpendicularity",
        "--tol",
        "0.05 mm",
        "--datum",
        "A",
        "--on",
        &right,
    ]);
    p.ok(&[
        "drawing", "note", "add", "plate", "d", "--text", "DEBURR", "--at", "30,30",
    ]);
    let file: Value = serde_json::from_str(
        &fs::read_to_string(p.direct.join("parts/plate/drawings/d.json")).unwrap(),
    )
    .unwrap();
    let keys: Vec<&String> = file["annotations"].as_object().unwrap().keys().collect();
    assert_eq!(keys, ["d1", "g1", "g2", "n1"], "{file}");
    // The dimension's offset ryucad chose is written back.
    assert!(file["annotations"]["d1"]["offset"].is_string(), "{file}");
    // The lint, a rule's entry, and a rule turned off.
    let lint = p.ok(&["drawing", "lint", "plate", "d"]);
    assert!(lint["scores"]["s1"].is_i64(), "{lint}");
    let e = p.ok(&["drawing", "lint", "--explain", "dwg_untoleranced"]);
    assert_eq!(e["weight"], 1);
    p.ok(&[
        "drawing",
        "lint-configure",
        "--severity",
        "dwg_untoleranced=off",
    ]);
    assert!(p.direct.join("drawing_lint.json").is_file());
    p.ok(&[
        "drawing",
        "lint-configure",
        "--severity",
        "dwg_untoleranced=default",
    ]);
    assert!(!p.direct.join("drawing_lint.json").exists());
    // A dimension that can't be measured is refused, naming why.
    p.fails(
        &[
            "drawing", "dim", "add", "plate", "d", "--view", "v1", "--type", "radius", "--of",
            &left,
        ],
        "invalid_param",
        1,
    );
}

#[test]
fn explodes_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    for (part, ty, params) in [
        (
            "bolt",
            "cylinder",
            vec!["--param", "radius=2", "--param", "height=10"],
        ),
        (
            "plate",
            "box",
            vec!["--param", "x=60", "--param", "y=30", "--param", "z=6"],
        ),
    ] {
        p.ok(&["part", "create", part]);
        let mut args = vec!["feature", "add", part, ty, "--id", "s"];
        args.extend(params);
        p.ok(&args);
    }
    p.ok(&["part", "create", "frame", "--assembly"]);
    p.ok(&[
        "feature", "add", "frame", "instance", "--id", "base", "--of", "plate",
    ]);
    p.ok(&[
        "feature", "add", "frame", "instance", "--id", "pin", "--of", "bolt", "--origin", "10,10,6",
    ]);
    let rev = p.ok(&["explode", "list", "frame"])["revisions"]["frame"]
        .as_str()
        .unwrap()
        .to_owned();
    let saved = p.ok(&[
        "explode",
        "save",
        "frame",
        "apart",
        "--steps",
        r#"[{"instances": ["pin"], "translate": [0, 0, "40 mm"]}]"#,
        "--expect",
        &rev,
    ]);
    assert_eq!(
        saved["resolved"][0]["occurrences"],
        json!(["pin"]),
        "{saved}"
    );
    assert!(p.direct.join("parts/frame/explodes/apart.json").is_file());
    p.fails(
        &["explode", "save", "bolt", "apart", "--steps", "[]"],
        "wrong_part_kind",
        1,
    );
    p.fails(
        &["explode", "save", "frame", "apart", "--steps", "{}"],
        "usage",
        2,
    );
    let list = p.ok(&["explode", "list"]);
    assert_eq!(list["explodes"][0]["explode"], "apart", "{list}");
    // A render draws it, by name; the default draws none.
    let whole = p.ok(&["render", "frame", "--out", "whole.png", "--size", "80x60"]);
    let apart = p.ok(&[
        "render",
        "frame",
        "--out",
        "apart.png",
        "--size",
        "80x60",
        "--explode",
        "apart",
    ]);
    assert_ne!(
        fs::read(p.direct.join("whole.png")).unwrap(),
        fs::read(p.direct.join("apart.png")).unwrap()
    );
    assert_ne!(whole["camera"], apart["camera"], "framed with it exploded");
    p.fails(
        &["render", "frame", "--out", "x.png", "--explode", "nothing"],
        "explode_not_found",
        1,
    );
    // Shown in a window, in a session only.
    let (code, v) = p.run_in(&p.direct, "", &["explode", "show", "apart"]);
    assert_eq!(
        (code, &v["error"]["code"]),
        (1, &json!("no_live_session")),
        "{v}"
    );
    let (code, v) = p.run_in(
        &p.daemon,
        "",
        &["explode", "show", "apart", "--fraction", "0.5"],
    );
    assert_eq!(code, 0, "{v}");
    assert_eq!(
        v["result"]["explode"],
        json!({"part": "frame", "explode": "apart", "fraction": 0.5})
    );
    let (_, v) = p.run_in(&p.daemon, "", &["explode", "show", "--fraction", "1"]);
    assert_eq!(v["result"]["explode"]["fraction"], 1.0, "{v}");
    let (_, v) = p.run_in(&p.daemon, "", &["explode", "show", "--off"]);
    assert_eq!(v["result"]["explode"], Value::Null, "{v}");
    // One undoable change.
    let (code, v) = p.run_in(&p.daemon, "", &["explode", "delete", "frame", "apart"]);
    assert_eq!(code, 0, "{v}");
    let (code, v) = p.run_in(&p.daemon, "", &["undo"]);
    assert_eq!((code, &v["ok"]), (0, &json!(true)), "{v}");
    assert!(p.daemon.join("parts/frame/explodes/apart.json").is_file());
}

#[test]
fn motions_are_shown_and_drawn_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    for (part, x, y) in [("arm", "50", "4"), ("block", "10", "10")] {
        p.ok(&["part", "create", part]);
        let (px, py) = (format!("x={x}"), format!("y={y}"));
        p.ok(&[
            "feature", "add", part, "box", "--id", "body", "--param", &px, "--param", &py,
            "--param", "z=4",
        ]);
    }
    p.ok(&["part", "create", "swing", "--assembly"]);
    p.ok(&[
        "feature", "add", "swing", "instance", "--id", "arm", "--of", "arm",
    ]);
    p.ok(&[
        "feature", "add", "swing", "instance", "--id", "block", "--of", "block", "--fixed",
        "--origin", "30,20,0",
    ]);
    p.ok(&[
        "motion",
        "save",
        "swing",
        "turn",
        "--steps",
        "46",
        "--drives",
        r#"[{"instances": ["arm"], "rotate": {"axis": {"origin": [0, 0, 0], "direction": "z"},
             "from": "0 deg", "to": "45 deg"}}]"#,
    ]);
    // Frames, alike both ways.
    let frames = p.ok(&["motion", "frames", "swing", "turn", "--frames", "5"]);
    assert_eq!(frames["frames"].as_array().unwrap().len(), 5, "{frames}");
    assert!(
        frames["frames"][4]["offsets"]["arm"].is_object(),
        "{frames}"
    );
    // Renders at a fraction, and with what collides painted, alike both
    // ways.
    let png = |name: &str| {
        let a = fs::read(p.direct.join(name)).unwrap();
        assert_eq!(
            a,
            fs::read(p.daemon.join(name)).unwrap(),
            "{name} both ways"
        );
        a
    };
    let render = |out: &str, extra: &[&str]| {
        let mut args = vec![
            "render", "swing", "--out", out, "--size", "96x72", "--view", "top",
        ];
        args.extend(extra);
        p.ok(&args);
        png(out)
    };
    let whole = render("whole.png", &[]);
    let half = render("half.png", &["--motion", "turn", "--fraction", "0.5"]);
    let hit = render(
        "hit.png",
        &["--motion", "turn", "--fraction", "0.5", "--interference"],
    );
    assert_ne!(whole, half);
    assert_ne!(half, hit);
    p.fails(
        &["render", "swing", "--out", "x.png", "--motion", "nothing"],
        "motion_not_found",
        1,
    );
    p.fails(
        &["render", "swing", "--out", "x.png", "--interference"],
        "invalid_param",
        1,
    );
    // Shown in a window, in a session only.
    let (code, v) = p.run_in(
        &p.direct,
        "",
        &["motion", "show", "turn", "--part", "swing"],
    );
    assert_eq!(
        (code, &v["error"]["code"]),
        (1, &json!("no_live_session")),
        "{v}"
    );
    let (code, v) = p.run_in(
        &p.daemon,
        "",
        &[
            "motion",
            "show",
            "turn",
            "--part",
            "swing",
            "--fraction",
            "0.5",
            "--play",
        ],
    );
    assert_eq!(code, 0, "{v}");
    assert_eq!(
        v["result"]["motion"],
        json!({"part": "swing", "motion": "turn", "fraction": 0.5, "playing": true})
    );
    let (_, v) = p.run_in(&p.daemon, "", &["motion", "show", "--pause"]);
    assert_eq!(v["result"]["motion"]["playing"], false, "{v}");
    let (_, v) = p.run_in(&p.daemon, "", &["motion", "show", "--off"]);
    assert_eq!(v["result"]["motion"], Value::Null, "{v}");
}

#[test]
fn appearance_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "p"]);
    p.ok(&[
        "feature", "add", "p", "box", "--id", "b", "--param", "x=40", "--param", "y=20", "--param",
        "z=10",
    ]);
    let got = p.ok(&["appearance", "p"]);
    assert_eq!(
        got["solids"],
        json!([{"part": "p", "solid": "b", "opacity": 1}]),
        "{got}"
    );
    let rev = got["revisions"]["p"].as_str().unwrap().to_owned();
    let set = p.ok(&["colour", "p", "--colour", "#D03030", "--expect", &rev]);
    assert_eq!(
        set["entries"][0]["look"],
        json!({"colour": "#d03030"}),
        "{set}"
    );
    p.fails(
        &["colour", "p/b", "--opacity", "0.5", "--expect", &rev],
        "conflict",
        1,
    );
    p.fails(&["colour", "p/b", "--opacity", "1.5"], "invalid_param", 1);
    p.fails(&["colour", "p/nothing", "--opacity", "0.5"], "not_found", 1);
    let (code, _) = p.run_in(
        &p.direct,
        "",
        &["colour", "p", "--colour", "#000000", "--material"],
    );
    assert_eq!(code, 2);
    p.ok(&["colour", "p/b", "--opacity", "0.5"]);
    let (_, v) = p.run_in(&p.direct, "", &["inspect", "p"]);
    let face = v["result"]["bodies"][0]["faces"][0]["name"]
        .as_str()
        .unwrap()
        .to_owned();
    p.ok(&["colour", &format!("p/b/{face}"), "--colour", "#2050c0"]);
    let got = p.ok(&["appearance"]);
    assert_eq!(got["solids"][0]["colour"], "#d03030", "{got}");
    assert_eq!(got["solids"][0]["opacity"], 0.5);
    assert_eq!(got["solids"][0]["faces"][&face]["colour"], "#2050c0");
    // The opacity taken out, it comes from nothing: opaque again.
    p.ok(&["colour", "p/b", "--no-opacity"]);
    assert_eq!(p.ok(&["appearance", "p"])["solids"][0]["opacity"], 1);
    // Renders draw it, or the theme.
    p.ok(&["render", "p", "--out", "a.png", "--size", "160x120"]);
    p.ok(&[
        "render",
        "p",
        "--out",
        "b.png",
        "--size",
        "160x120",
        "--no-appearance",
    ]);
    for root in [&p.direct, &p.daemon] {
        assert_ne!(
            fs::read(root.join("a.png")).unwrap(),
            fs::read(root.join("b.png")).unwrap()
        );
    }
    // Cleared, and one undoable change.
    let (code, v) = p.run_in(&p.daemon, "", &["colour", "p", "--clear"]);
    assert_eq!(code, 0, "{v}");
    let (code, v) = p.run_in(&p.daemon, "", &["undo"]);
    assert_eq!((code, &v["ok"]), (0, &json!(true)), "{v}");
    let text = fs::read_to_string(p.daemon.join("parts/p/appearance.json")).unwrap();
    assert!(text.contains("\"part\""), "{text}");
}

#[test]
fn interference_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "bolt"]);
    p.ok(&[
        "feature",
        "add",
        "bolt",
        "cylinder",
        "--id",
        "shank",
        "--param",
        "radius=3",
        "--param",
        "height=20",
    ]);
    p.ok(&["part", "create", "plate"]);
    p.ok(&[
        "feature", "add", "plate", "box", "--id", "slab", "--param", "x=100", "--param", "y=50",
        "--param", "z=5",
    ]);
    p.ok(&["part", "create", "frame", "--assembly"]);
    p.ok(&[
        "feature", "add", "frame", "instance", "--id", "p1", "--of", "plate",
    ]);
    // Through the plate, standing on it, and away from it.
    for (id, at) in [("b1", "10,10,0"), ("b2", "30,10,5"), ("b3", "500,0,0")] {
        p.ok(&[
            "feature", "add", "frame", "instance", "--id", id, "--of", "bolt", "--origin", at,
        ]);
    }
    let all = p.ok(&["interference", "frame"]);
    assert_eq!(
        (&all["pairs"], &all["clear"]),
        (&json!(2), &json!(1)),
        "{all}"
    );
    let i = &all["interferences"][0];
    assert_eq!(
        (&i["a"], &i["b"]),
        (&json!("frame/p1/slab"), &json!("frame/b1/shank"))
    );
    let v = i["volume_m3"].as_f64().unwrap();
    assert!((v - std::f64::consts::PI * 45e-9).abs() < 1e-3 * v, "{v}");
    let one = p.ok(&["interference", "frame", "--instance", "b2"]);
    assert_eq!(
        (&one["pairs"], &one["interferences"]),
        (&json!(1), &json!([]))
    );
    p.fails(
        &["interference", "frame", "--instance", "b9"],
        "not_found",
        1,
    );
    p.fails(&["interference", "bolt"], "wrong_part_kind", 1);
    // The same assembly's clearances: b2 stands on the plate (0), b3 is
    // half a metre away (only within a reach that long).
    let c = p.ok(&["clearance", "frame", "--below", "1000"]);
    let list = c["clearances"].as_array().unwrap();
    assert_eq!(list[0]["distance"]["m"], json!(0.0), "{c}");
    assert!(list.iter().any(|x| x["b"] == "frame/b3/shank"), "{c}");
    let near = p.ok(&["clearance", "frame", "--instance", "b3"]);
    assert_eq!(near["clearances"], json!([]), "{near}");
    p.fails(&["clearance", "bolt"], "wrong_part_kind", 1);
}

/// #840: `interference --changed-since`, both ways: nothing since the
/// commit checks nothing; a bolt moved into the plate checks its pair
/// only; narrowed to an unchanged bolt, nothing; a revision that isn't
/// one is refused.
#[test]
fn interference_since_a_revision_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "bolt"]);
    p.ok(&[
        "feature",
        "add",
        "bolt",
        "cylinder",
        "--id",
        "shank",
        "--param",
        "radius=3",
        "--param",
        "height=20",
    ]);
    p.ok(&["part", "create", "plate"]);
    p.ok(&[
        "feature", "add", "plate", "box", "--id", "slab", "--param", "x=100", "--param", "y=50",
        "--param", "z=5",
    ]);
    p.ok(&["part", "create", "frame", "--assembly"]);
    p.ok(&[
        "feature", "add", "frame", "instance", "--id", "p1", "--of", "plate",
    ]);
    // Through the plate, and standing on it.
    for (id, at) in [("b1", "10,10,0"), ("b2", "30,10,5")] {
        p.ok(&[
            "feature", "add", "frame", "instance", "--id", id, "--of", "bolt", "--origin", at,
        ]);
    }
    p.git(&["init", "-q", "-b", "main"]);
    p.ok(&["git", "install"]);
    p.git(&["add", "."]);
    p.git(&["commit", "-q", "-m", "start"]);
    let head = git(&p.direct, &["rev-parse", "HEAD"]).trim().to_owned();
    let none = p.ok(&["interference", "frame", "--changed-since", "HEAD"]);
    assert_eq!(
        (&none["pairs"], &none["scope"]),
        (
            &json!(0),
            &json!({"since": "HEAD", "commit": head, "occurrences": [], "skipped": 2})
        ),
        "{none}"
    );
    // b2 down into the plate: only its pair, now an interference.
    p.ok(&["feature", "edit", "frame", "b2", "--origin", "30,10,0"]);
    let one = p.ok(&["interference", "frame", "--changed-since", "HEAD"]);
    assert_eq!(
        (
            &one["pairs"],
            &one["scope"]["occurrences"],
            &one["scope"]["skipped"]
        ),
        (&json!(1), &json!(["b2"]), &json!(1)),
        "{one}"
    );
    assert_eq!(one["interferences"][0]["b"], "frame/b2/shank");
    let all = p.ok(&["interference", "frame"]);
    assert_eq!(all["interferences"][1], one["interferences"][0], "{all}");
    // Of b1, nothing changed.
    let b1 = p.ok(&[
        "interference",
        "frame",
        "--changed-since",
        "HEAD",
        "--instance",
        "b1",
    ]);
    assert_eq!(
        (&b1["pairs"], &b1["scope"]["occurrences"]),
        (&json!(0), &json!([]))
    );
    p.fails(
        &["interference", "frame", "--changed-since", "nowhere"],
        "rev_not_found",
        1,
    );
}

/// A plate `base` (100 × 50 × 5 mm, fixed) and a bolt `pin` (radius 3,
/// height 20) placed 50 mm along x in assembly `frame`; the plate's top
/// and the bolt's foot as entity references.
fn plate_and_bolt(p: &Pair) -> (String, String) {
    let params: [(&str, &str, &str, &[&str]); 2] = [
        ("plate", "box", "slab", &["x=100", "y=50", "z=5"]),
        ("bolt", "cylinder", "shank", &["radius=3", "height=20"]),
    ];
    for (part, ty, id, params) in params {
        p.ok(&["part", "create", part]);
        let mut args = vec!["feature", "add", part, ty, "--id", id];
        for x in params {
            args.extend(["--param", x]);
        }
        p.ok(&args);
    }
    p.ok(&["part", "create", "frame", "--assembly"]);
    p.ok(&[
        "feature", "add", "frame", "instance", "--id", "base", "--of", "plate", "--fixed",
    ]);
    p.ok(&[
        "feature", "add", "frame", "instance", "--id", "pin", "--of", "bolt", "--origin", "50,0,0",
    ]);
    let face = |part: &str, solid: &str, z: f64| -> String {
        let v = p.ok(&["inspect", part, solid]);
        v["bodies"][0]["faces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| {
                let sign = if f["reversed"] == true { -1.0 } else { 1.0 };
                f["surface"]["type"] == "plane"
                    && (f["surface"]["frame"]["z"][2].as_f64().unwrap() * sign - z).abs() < 1e-12
            })
            .map(|f| f["name"].as_str().unwrap().to_owned())
            .unwrap()
    };
    (
        format!("frame/base/slab/{}", face("plate", "slab", 1.0)),
        format!("frame/pin/shank/{}", face("bolt", "shank", -1.0)),
    )
}

#[test]
fn controlled_edits_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    let (top, foot) = plate_and_bolt(&p);
    // A mate previewed, nothing written.
    let mate = format!(
        r#"{{"form": "revolute", "a": "{top}", "b": "{foot}", "b_offset": {{"flip": true}}}}"#
    );
    let v = p.ok(&["assembly", "solve", "frame", "--mate", &mate]);
    assert_eq!(v["converged"], true, "{v}");
    assert_eq!(v["solve"]["instances"]["pin"]["dof"], 1, "{v}");
    let listed = p.ok(&["feature", "list", "frame"]);
    assert!(!listed.to_string().contains("\"mate\""), "{listed}");
    // A turn about a point, written.
    let v = p.ok(&[
        "assembly", "move", "frame", "pin", "--axis", "0,0,1", "--angle", "90deg", "--about",
        "60mm,0,0",
    ]);
    let o = &v["pose"]["origin_m"];
    assert!((o[0].as_f64().unwrap() - 0.06).abs() < 1e-12, "{v}");
    assert!((o[1].as_f64().unwrap() + 0.01).abs() < 1e-12, "{v}");
    // About alone is refused.
    let e = p.fails(
        &["assembly", "move", "frame", "pin", "--about", "0,0,0"],
        "invalid_param",
        1,
    );
    assert_eq!(e["details"]["param"], "about", "{e}");
}

#[test]
fn mates_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    let (top, foot) = plate_and_bolt(&p);
    let added = p.ok(&[
        "feature",
        "add",
        "frame",
        "mate",
        "--id",
        "m1",
        "--form",
        "revolute",
        "--a",
        &top,
        "--a-offset",
        r#"{"origin": ["20 mm", "10 mm", "0 mm"]}"#,
        "--b",
        &foot,
        "--b-offset",
        r#"{"flip": true}"#,
    ]);
    // The write keeps the assembly current: the pin's solved pose stored.
    assert_eq!(added["assemblies"][0]["moved"], serde_json::json!(["pin"]));
    let solved = p.ok(&["assembly", "solve", "frame"]);
    assert_eq!(solved["converged"], true);
    assert_eq!(solved["solve"]["instances"]["pin"]["dof"], 1);
    // A turn about the hinge, previewed, then made.
    let preview = p.ok(&[
        "assembly", "solve", "frame", "pin", "--axis", "0,0,1", "--angle", "30deg",
    ]);
    assert_eq!(preview["held"], true);
    // As a drag previews it: only what the pin's mates reach, the fixed
    // plate left out, the pin where the whole solve puts it.
    let part = p.ok(&[
        "assembly",
        "solve",
        "frame",
        "pin",
        "--axis",
        "0,0,1",
        "--angle",
        "30deg",
        "--component",
    ]);
    assert_eq!(part["component"], true);
    let ids: Vec<&String> = part["instances"].as_object().unwrap().keys().collect();
    assert_eq!(ids, ["pin"]);
    assert_eq!(
        part["instances"]["pin"]["pose"],
        preview["instances"]["pin"]["pose"]
    );
    p.fails(&["assembly", "solve", "frame", "--component"], "usage", 2);
    p.ok(&[
        "assembly", "move", "frame", "pin", "--axis", "0,0,1", "--angle", "30deg",
    ]);
    // Driven: no freedom left; a second hinge elsewhere is refused.
    p.ok(&["feature", "edit", "frame", "m1", "--angle", "45deg"]);
    let tree = p.ok(&["assembly", "tree", "frame"]);
    assert_eq!(tree["instances"][1]["solve"]["dof"], 0);
    p.fails(
        &[
            "feature",
            "add",
            "frame",
            "mate",
            "--form",
            "revolute",
            "--a",
            &top,
            "--b",
            &foot,
            "--b-offset",
            r#"{"flip": true}"#,
        ],
        "assembly_overconstrained",
        1,
    );
    // Copies round the plate's z, one named by a path.
    p.ok(&[
        "feature",
        "add",
        "frame",
        "instance_pattern",
        "--id",
        "ring",
        "--instance",
        "pin",
        "--axis",
        "z",
        "--count",
        "4",
        "--angle",
        "360deg",
    ]);
    let built = p.ok(&["rebuild", "frame"]);
    assert_eq!(
        built["parts"][0]["occurrences"].as_array().unwrap().len(),
        5
    );
    let on_copy = foot.replace("frame/pin/", "frame/ring:2/pin/");
    let one = p.ok(&["inspect", "frame", "--entity", &on_copy]);
    assert_eq!(one["kind"], "face");
    p.fails(&["feature", "delete", "frame", "pin"], "has_dependents", 1);
    p.ok(&["check", "frame"]);
}

#[test]
fn mate_limits_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    let (top, foot) = plate_and_bolt(&p);
    p.ok(&[
        "feature",
        "add",
        "frame",
        "mate",
        "--id",
        "m1",
        "--form",
        "revolute",
        "--a",
        &top,
        "--a-offset",
        r#"{"origin": ["20 mm", "10 mm", "0 mm"]}"#,
        "--b",
        &foot,
        "--b-offset",
        r#"{"flip": true}"#,
    ]);
    p.ok(&[
        "feature",
        "edit",
        "frame",
        "m1",
        "--angle-min",
        "-6deg",
        "--angle-max",
        "6deg",
    ]);
    p.ok(&[
        "assembly", "move", "frame", "pin", "--axis", "0,0,1", "--angle", "30deg",
    ]);
    let tree = p.ok(&["assembly", "tree", "frame"]);
    let m1 = &tree["mates"][0];
    assert_eq!(m1["id"], "m1");
    let deg = m1["value"]["angle_deg"].as_f64().unwrap();
    assert!((deg.abs() - 6.0).abs() < 1e-6, "{m1}");
    assert!(
        m1["limit"]["angle"] == "min" || m1["limit"]["angle"] == "max",
        "{m1}"
    );
    // Driving past the stop is refused; within it writes.
    p.fails(
        &["feature", "edit", "frame", "m1", "--angle", "45deg"],
        "mate_out_of_limits",
        1,
    );
    p.ok(&["feature", "edit", "frame", "m1", "--angle", "3deg"]);
    // A bound cleared; then undone.
    p.ok(&[
        "feature",
        "edit",
        "frame",
        "m1",
        "--angle",
        "",
        "--angle-max",
        "",
    ]);
    let v: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(p.direct.join("parts/frame/features/m1.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(v["limits"], serde_json::json!({"angle": {"min": "-6 deg"}}));
    // Undo is the daemon's: the cleared bound comes back there.
    let (code, v) = p.run_in(&p.daemon, "", &["undo"]);
    assert_eq!(code, 0, "{v}");
    let v: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(p.daemon.join("parts/frame/features/m1.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(v["limits"]["angle"]["max"], "6 deg", "{v}");
    let (code, v) = p.run_in(&p.daemon, "", &["check", "frame"]);
    assert_eq!(code, 0, "{v}");
}

#[test]
fn motions_save_list_and_delete_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    let _ = plate_and_bolt(&p);
    let v = p.ok(&[
        "motion",
        "save",
        "frame",
        "lift",
        "--drives",
        r#"[{"instances": ["pin"], "translate": {"direction": "z", "from": "0 mm", "to": "5 mm"}}]"#,
        "--steps",
        "6",
    ]);
    assert_eq!(v["motion"], "lift", "{v}");
    let list = p.ok(&["motion", "list", "frame"]);
    assert_eq!(list["motions"][0]["steps"], 6, "{list}");
    p.fails(
        &["motion", "delete", "frame", "nope"],
        "motion_not_found",
        1,
    );
    p.ok(&["motion", "delete", "frame", "lift"]);
    assert_eq!(
        p.ok(&["motion", "list", "frame"])["motions"],
        serde_json::json!([])
    );
}

#[test]
fn a_failing_mate_warns_from_the_cli() {
    // Issues #155 and #158: the slot grown into a skim over the plate's
    // whole top takes away the face m1 stands on, in frame, which top
    // places. (A slot across the top only splits it, both pieces on its
    // plane, and m1 follows the first: design 447.)
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    let params: [(&str, &str, &str, &[&str]); 2] = [
        ("plate", "box", "slab", &["x=100", "y=50", "z=5"]),
        ("bolt", "cylinder", "shank", &["radius=3", "height=20"]),
    ];
    for (part, ty, id, params) in params {
        p.ok(&["part", "create", part]);
        let mut args = vec!["feature", "add", part, ty, "--id", id];
        for x in params {
            args.extend(["--param", x]);
        }
        p.ok(&args);
    }
    p.ok(&[
        "feature",
        "add",
        "plate",
        "box",
        "--id",
        "slot",
        "--param",
        "x=4",
        "--param",
        "y=4",
        "--param",
        "z=10",
        "--origin",
        "70,-2,-1",
        "--operation",
        "cut",
        "--target",
        "slab",
    ]);
    p.ok(&["part", "create", "frame", "--assembly"]);
    p.ok(&[
        "feature", "add", "frame", "instance", "--id", "base", "--of", "plate", "--fixed",
    ]);
    p.ok(&[
        "feature", "add", "frame", "instance", "--id", "pin", "--of", "bolt", "--origin", "50,0,0",
    ]);
    let face = |part: &str, solid: &str, z: f64| -> String {
        let v = p.ok(&["inspect", part, solid]);
        v["bodies"][0]["faces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| {
                let sign = if f["reversed"] == true { -1.0 } else { 1.0 };
                f["surface"]["type"] == "plane"
                    && (f["surface"]["frame"]["z"][2].as_f64().unwrap() * sign - z).abs() < 1e-12
            })
            .map(|f| f["name"].as_str().unwrap().to_owned())
            .unwrap()
    };
    let top = format!("frame/base/slab/{}", face("plate", "slab", 1.0));
    let foot = format!("frame/pin/shank/{}", face("bolt", "shank", -1.0));
    p.ok(&[
        "feature",
        "add",
        "frame",
        "mate",
        "--id",
        "m1",
        "--form",
        "revolute",
        "--a",
        &top,
        "--a-offset",
        r#"{"origin": ["20 mm", "10 mm", "0 mm"]}"#,
        "--b",
        &foot,
        "--b-offset",
        r#"{"flip": true}"#,
    ]);
    p.ok(&["part", "create", "top", "--assembly"]);
    p.ok(&[
        "feature", "add", "top", "instance", "--id", "f", "--of", "frame", "--fixed",
    ]);
    p.ok(&["check", "top"]);
    // How many of an answer's envelope warnings name m1.
    let naming = |v: &Value| {
        v["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|w| w.as_str().unwrap().contains("m1"))
            .count()
    };
    let (code, v) = p.both_from(
        "",
        &[
            "feature",
            "edit",
            "plate",
            "slot",
            "--param",
            "x=200",
            "--param",
            "y=200",
            "--param",
            "z=2",
            "--origin",
            "-50,-50,4",
        ],
    );
    assert_eq!((code, naming(&v)), (0, 1), "{v}");
    for args in [
        &["assembly", "tree", "frame"][..],
        &["interference", "frame"],
        &["interference", "top"],
    ] {
        let (code, v) = p.both_from("", args);
        assert_eq!((code, naming(&v)), (0, 1), "{args:?}: {v}");
    }
    let (code, v) = p.both_from("", &["assembly", "solve", "frame"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["result"]["solve"]["mates"]["m1"], "failing", "{v}");
    assert_eq!(
        v["result"]["solve"]["errors"]["m1"]["code"], "reference_unresolved",
        "{v}"
    );
    p.fails(&["rebuild", "top"], "rebuild_failed", 1);
    p.fails(&["check", "top"], "check_failed", 1);
}

/// External-reference assemblies both ways (design 448, 24.D, #443): an
/// assembly alone is refused naming its part files; with --search it
/// imports, its part files stored; a changed part file follows an
/// update of the assembly.
#[test]
fn external_assemblies_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    let set = Path::new(env!("CARGO_MANIFEST_DIR")).join("../ryustep/tests/data/external/set");
    let beside = p.direct.parent().unwrap();
    fs::create_dir_all(beside.join("alone")).unwrap();
    fs::copy(set.join("asm.stp"), beside.join("alone/asm.stp")).unwrap();
    let e = p.fails(
        &["import", "../alone/asm.stp"],
        "import_external_missing",
        1,
    );
    let files: Vec<&str> = e["details"]["missing"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["file"].as_str().unwrap())
        .collect();
    assert_eq!(files, ["box.stp", "cylinder.stp"], "{e}");
    let (lib, parts) = (
        set.to_str().unwrap().to_owned(),
        set.join("parts").to_str().unwrap().to_owned(),
    );
    let made = p.ok(&[
        "import",
        "../alone/asm.stp",
        "--search",
        &lib,
        "--search",
        &parts,
    ]);
    let kinds: Vec<(&str, &str)> = made["parts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| (x["part"].as_str().unwrap(), x["kind"].as_str().unwrap()))
        .collect();
    assert_eq!(
        kinds,
        [("asm", "assembly"), ("box", "part"), ("pin", "part")]
    );
    assert_eq!(made["external"].as_array().unwrap().len(), 2);
    // A new version: the same assembly, the box written by OCCT in AP242
    // (its product named as the AP214 box's is, so it is the same product).
    fs::create_dir_all(beside.join("v2/parts")).unwrap();
    fs::copy(set.join("asm.stp"), beside.join("v2/asm.stp")).unwrap();
    fs::copy(
        set.join("parts/cylinder.stp"),
        beside.join("v2/parts/cylinder.stp"),
    )
    .unwrap();
    let ap242 = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../ryustep/tests/data/occt/box_ap242.stp"),
    )
    .unwrap();
    fs::write(
        beside.join("v2/box.stp"),
        ap242.replace("PRODUCT('part 1','part 1'", "PRODUCT('part 2','part 2'"),
    )
    .unwrap();
    let v = p.ok(&["import", "../v2/asm.stp", "--update", "imports/asm.step"]);
    let changed: Vec<&str> = v["external"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["path"].as_str().unwrap())
        .collect();
    assert_eq!(changed, ["imports/box.step"], "{v}");
    p.ok(&["rebuild", "asm"]);
}

/// The transfer report both ways (design 448): an import's answer and
/// `import report` agree, `--detail` lists instances, an assembly of
/// external parts is refused naming its files, and a STEP export says
/// what it wrote and warns of a colour it leaves out.
#[test]
fn transfer_reports_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../ryustep/tests/data");
    let beside = p.direct.parent().unwrap();
    fs::copy(data.join("occt/assembly.stp"), beside.join("asm.stp")).unwrap();
    fs::copy(data.join("external/occt_style.stp"), beside.join("ext.stp")).unwrap();
    let made = p.ok(&["import", "../asm.stp"]);
    let stored = made["file"]["path"].as_str().unwrap().to_owned();
    let again = p.ok(&["import", "report", &stored]);
    assert_eq!(
        again["transfer"]["categories"],
        made["transfer"]["categories"]
    );
    let detail = p.ok(&["import", "report", &stored, "--detail"]);
    assert_eq!(detail["transfer"]["detail"], true);
    assert!(detail["transfer"]["categories"][0]["interpreted"]["names"][0]["instances"].is_array());
    let e = p.fails(&["import", "../ext.stp"], "import_external_missing", 1);
    assert_eq!(e["details"]["missing"][0]["file"], "bracket.stp", "{e}");
    assert!(e["details"]["transfer"]["categories"].is_array());
    p.fails(&["import", "report", "imports/none.step"], "not_found", 1);
    // An export asked to leave a part's colour out says so.
    let part = made["parts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["kind"] == "part")
        .and_then(|x| x["part"].as_str())
        .unwrap()
        .to_owned();
    p.ok(&["colour", &part, "--colour", "#ff0000"]);
    let (code, v) = p.both_from(
        "",
        &[
            "export",
            &part,
            "--out",
            "../out.step",
            "--time-stamp",
            "2026-11-10T00:00:00",
            "--no-appearance",
        ],
    );
    assert_eq!((code, &v["ok"]), (0, &Value::Bool(true)), "{v}");
    assert!(v["result"]["transfer"]["written"].is_array(), "{v}");
    let codes: Vec<&str> = v["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|w| w.as_str())
        .collect();
    assert!(
        codes
            .iter()
            .any(|w| w.starts_with("export_metadata_omitted")),
        "{codes:?}"
    );
}

#[test]
fn imports_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    // Beside both projects, named as an agent would from inside one.
    let occt = Path::new(env!("CARGO_MANIFEST_DIR")).join("../ryustep/tests/data/occt");
    let beside = p.direct.parent().unwrap();
    fs::copy(occt.join("box_ap214.stp"), beside.join("box.stp")).unwrap();
    fs::write(beside.join("junk.step"), "not step").unwrap();
    let dry = p.ok(&["import", "--solid", "../box.stp", "--dry-run"]);
    assert_eq!(dry["dry_run"], true);
    assert_eq!(dry["parts"][0]["features"][0]["ok"], true, "{dry}");
    assert!(!p.direct.join("imports").exists());
    let made = p.ok(&["import", "--solid", "../box.stp", "--part", "block"]);
    assert_eq!(made["file"]["path"], "imports/box.step");
    assert_eq!(made["parts"][0]["part"], "block");
    let built = p.ok(&["rebuild", "block"]);
    assert_eq!(built["parts"][0]["features"][0]["type"], "import");
    assert_eq!(built["parts"][0]["features"][0]["counts"]["faces"], 6);
    // A fillet on an imported edge, by its stable name.
    let body = p.ok(&["inspect", "block", "body"]);
    let edge = body["bodies"][0]["edges"][0]["name"]
        .as_str()
        .unwrap()
        .to_owned();
    p.ok(&[
        "feature",
        "add",
        "block",
        "fillet",
        "--radius",
        "1",
        "--edge",
        &format!("block/body/{edge}"),
    ]);
    p.ok(&["check", "block"]);
    p.fails(&["import", "--solid", "../junk.step"], "step_unreadable", 1);
    p.fails(&["feature", "add", "block", "import"], "invalid_param", 1);
}

/// A reference import (design 364) both ways: made by default, refused
/// to a fillet with the hint to convert, measured, weighed and checked,
/// exported as STEP, STL and USD (warning that USD holds it as a mesh),
/// converted to a solid the fillet then builds on, undone through the
/// daemon, and refused to convert back while a feature acts on it.
#[test]
fn flattened_imports_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    let occt = Path::new(env!("CARGO_MANIFEST_DIR")).join("../ryustep/tests/data/occt");
    let beside = p.direct.parent().unwrap();
    fs::copy(occt.join("assembly.stp"), beside.join("asm.stp")).unwrap();
    // The same file imported whole makes parts and an assembly.
    let whole = p.ok(&["import", "../asm.stp", "--dry-run"]);
    assert!(whole["parts"].as_array().unwrap().len() > 1, "{whole}");
    let v = p.ok(&["import", "../asm.stp", "--flatten", "--part", "board"]);
    let parts = v["parts"].as_array().unwrap();
    assert_eq!(parts.len(), 1, "{v}");
    assert_eq!(parts[0]["part"], "board");
    assert_eq!(parts[0]["kind"], "part", "{v}");
    let features = parts[0]["features"].as_array().unwrap();
    assert!(features.len() > 1, "{v}");
    assert!(features.iter().all(|f| f["mode"] == "reference"), "{v}");
    let built = p.ok(&["rebuild", "board"]);
    // Each flattened body's import says so, for the window's one row per
    // file (ryucad 25.B).
    let reported = built["parts"][0]["features"].as_array().unwrap();
    assert!(
        reported.iter().all(|f| f["import"]["flattened"] == true),
        "{built}"
    );
    let solids = built["parts"][0]["solids"].as_array().unwrap();
    assert_eq!(solids.len(), features.len(), "{built}");
    assert!(solids.iter().all(|s| s["ok"] == true), "{built}");
    for bad in [
        &["import", "../asm.stp", "--flatten", "--into", "board"][..],
        &[
            "import",
            "../asm.stp",
            "--flatten",
            "--update",
            "imports/asm.step",
        ][..],
    ] {
        p.fails(bad, "usage", 2);
    }
}

#[test]
fn reference_imports_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    let occt = Path::new(env!("CARGO_MANIFEST_DIR")).join("../ryustep/tests/data/occt");
    let beside = p.direct.parent().unwrap();
    fs::copy(occt.join("box_ap214.stp"), beside.join("box.stp")).unwrap();
    let made = p.ok(&["import", "../box.stp", "--part", "r"]);
    let f = &made["parts"][0]["features"][0];
    assert_eq!(f["mode"], "reference", "{made}");
    let fid = f["id"].as_str().unwrap().to_owned();
    let built = p.ok(&["rebuild", "r"]);
    assert_eq!(built["parts"][0]["solids"][0]["reference"], true, "{built}");
    assert!(
        built["parts"][0]["features"][0]["import"]
            .get("flattened")
            .is_none(),
        "{built}"
    );
    let body = p.ok(&["inspect", "r", &fid]);
    let edge = body["bodies"][0]["edges"][0]["name"]
        .as_str()
        .unwrap()
        .to_owned();
    let edge = format!("r/{fid}/{edge}");
    let fillet = [
        "feature", "add", "r", "fillet", "--id", "f", "--radius", "1", "--edge", &edge,
    ];
    let e = p.fails(&fillet, "reference_body", 1);
    assert_eq!(
        e["details"]["hint"],
        format!("ryucad import convert r/{fid}")
    );
    let solid = format!("r/{fid}");
    let m = p.ok(&["measure", &solid]);
    assert_eq!(m["reference"], true, "{m}");
    p.ok(&[
        "materials",
        "set",
        "steel",
        "--density",
        "7850 kg/m^3",
        "--default",
    ]);
    // Weighed from its display mesh, and said to be an estimate (#1940).
    let (code, v) = p.both_from("", &["mass", &solid]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["result"]["reference"], true, "{v}");
    let said = v["warnings"].as_array().unwrap();
    assert_eq!(said.len(), 1, "{v}");
    assert!(said[0].as_str().unwrap().contains("an estimate"), "{v}");
    // A fixed time stamp: the in-process and daemon runs must write the same
    // header whatever second each runs in (#607).
    p.ok(&[
        "export",
        "r",
        "--out",
        "r.step",
        "--time-stamp",
        "2026-11-07T00:00:00",
    ]);
    p.ok(&["export", "r", "--out", "r.stl"]);
    let (code, v) = p.both_from(
        "",
        &[
            "export",
            "r",
            "--out",
            "r.usda",
            "--time-stamp",
            "2026-11-07T00:00:00",
        ],
    );
    assert_eq!(code, 0, "{v}");
    assert!(
        v["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w.as_str().unwrap().contains("as its mesh alone")),
        "{v}"
    );
    p.ok(&["check", "r"]);
    let c = p.ok(&["import", "convert", &solid]);
    assert_eq!(c["converted"], serde_json::json!([fid]), "{c}");
    p.ok(&fillet);
    // Through the daemon: undo the fillet, then the conversion.
    let (code, v) = p.run_in(&p.daemon, "", &["undo"]);
    assert_eq!(code, 0, "{v}");
    let (code, v) = p.run_in(&p.daemon, "", &["undo"]);
    assert_eq!(code, 0, "{v}");
    let (_, v) = p.run_in(&p.daemon, "", &["rebuild", "r"]);
    assert_eq!(
        v["result"]["parts"][0]["solids"][0]["reference"], true,
        "{v}"
    );
    // In process the fillet stands: converting back is refused.
    let (_, v) = p.run_in(&p.direct, "", &["import", "convert", "r", "--reference"]);
    assert_eq!(v["error"]["code"], "reference_body", "{v}");
    assert_eq!(
        v["error"]["details"]["acting"],
        serde_json::json!(["f"]),
        "{v}"
    );
}

/// A heal budget too small for a body fails that body alone with
/// `import_budget_exceeded`, both ways, warning with its code; the
/// default heals it again.
#[test]
fn heal_budgets_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    let occt = Path::new(env!("CARGO_MANIFEST_DIR")).join("../ryustep/tests/data/occt");
    let beside = p.direct.parent().unwrap();
    fs::copy(occt.join("box_ap214.stp"), beside.join("box.stp")).unwrap();
    p.ok(&["config", "set", "heal.budget", "1"]);
    let (code, v) = p.both_from("", &["import", "--solid", "../box.stp", "--part", "block"]);
    assert_eq!((code, &v["ok"]), (0, &Value::Bool(true)), "{v}");
    let f = &v["result"]["parts"][0]["features"][0];
    assert_eq!(f["ok"], false, "{v}");
    assert_eq!(f["error"]["code"], "import_budget_exceeded", "{v}");
    assert_eq!(f["error"]["details"]["budget"], 1);
    let warnings = v["warnings"].as_array().unwrap();
    assert!(
        warnings.iter().any(|w| w
            .as_str()
            .unwrap()
            .starts_with("import_budget_exceeded: block/")),
        "{v}"
    );
    // ryucad has no `config unset`: a preference set to its default is
    // removed.
    let default = ryucad::import::DEFAULT_HEAL_BUDGET.to_string();
    p.ok(&["config", "set", "heal.budget", &default]);
    let built = p.ok(&["rebuild", "block"]);
    assert_eq!(built["parts"][0]["features"][0]["ok"], true, "{built}");
}

#[test]
fn exports_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "p"]);
    p.ok(&[
        "feature", "add", "p", "box", "--id", "b", "--param", "x=10", "--param", "y=20", "--param",
        "z=5",
    ]);
    let stamp = "2026-10-27T00:00:00";
    // The daemon writes the file, in a folder that must exist.
    p.fails(
        &["export", "p", "--out", "out/p.step", "--time-stamp", stamp],
        "not_found",
        1,
    );
    fs::create_dir(p.direct.join("out")).unwrap();
    fs::create_dir(p.daemon.join("out")).unwrap();
    let v = p.ok(&["export", "p", "--out", "out/p.step", "--time-stamp", stamp]);
    assert_eq!(
        Path::new(v["out"].as_str().unwrap()),
        Path::new("<root>").join("out").join("p.step")
    );
    assert_eq!(
        (
            &v["format"],
            &v["schema"],
            &v["unit"],
            &v["file_name"],
            &v["time_stamp"]
        ),
        (
            &json!("step"),
            &json!("ap242"),
            &json!("mm"),
            &json!("p.step"),
            &json!(stamp)
        )
    );
    assert_eq!(v["products"][0]["product"], "p");
    // The same bytes in process and through the daemon, written whole.
    let direct = fs::read(p.direct.join("out/p.step")).unwrap();
    assert_eq!(direct, fs::read(p.daemon.join("out/p.step")).unwrap());
    assert!(direct.starts_with(b"ISO-10303-21;"));
    assert!(!p.direct.join("out/.p.step.tmp").exists());
    assert_eq!(v["bytes"], json!(direct.len()));
    assert_eq!(
        v["blake3"],
        json!(blake3::hash(&direct).to_hex().to_string())
    );
    // The format by name, whatever the extension; an extension export
    // doesn't know is refused.
    let v = p.ok(&[
        "export",
        "p",
        "--out",
        "out/p.txt",
        "--format",
        "step",
        "--time-stamp",
        stamp,
    ]);
    assert_eq!(v["format"], "step");
    p.fails(&["export", "p", "--out", "out/p.txt"], "invalid_param", 1);
    let v = p.ok(&[
        "export",
        "p",
        "--out",
        "out/p214.step",
        "--schema",
        "ap214",
        "--unit",
        "m",
        "--time-stamp",
        stamp,
    ]);
    assert_eq!((&v["schema"], &v["unit"]), (&json!("ap214"), &json!("m")));
    // What it wrote imports again: the box's six faces.
    p.ok(&["import", "--solid", "out/p.step", "--part", "q"]);
    let built = p.ok(&["rebuild", "q"]);
    assert_eq!(built["parts"][0]["features"][0]["counts"]["faces"], 6);
    p.fails(&["export", "nope", "--out", "out/x.step"], "not_found", 1);
    p.fails(
        &["export", "p", "--out", "out/x.step", "--schema", "ap203"],
        "invalid_param",
        1,
    );
    p.fails(
        &["export", "p", "--out", "out/x.step", "--rev", "HEAD"],
        "not_a_git_repo",
        1,
    );
    assert!(!p.direct.join("out/x.step").exists());
}

/// An assembly placing an import whose body didn't heal is refused
/// `export_failed`, both ways; `--skip-failing` writes the rest and warns
/// of what it left out (#435).
#[test]
fn exports_skip_what_fails_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "p"]);
    p.ok(&[
        "feature", "add", "p", "box", "--id", "b", "--param", "x=10", "--param", "y=20", "--param",
        "z=5",
    ]);
    let occt = Path::new(env!("CARGO_MANIFEST_DIR")).join("../ryustep/tests/data/occt");
    let beside = p.direct.parent().unwrap();
    fs::copy(occt.join("box_ap214.stp"), beside.join("box.stp")).unwrap();
    // A heal budget of one unit: the import's body fails.
    p.ok(&["config", "set", "heal.budget", "1"]);
    let (code, _) = p.both_from("", &["import", "--solid", "../box.stp", "--part", "block"]);
    assert_eq!(code, 0);
    p.ok(&["part", "create", "frame", "--assembly"]);
    p.ok(&[
        "feature", "add", "frame", "instance", "--id", "a", "--of", "p", "--fixed",
    ]);
    p.ok(&[
        "feature", "add", "frame", "instance", "--id", "k", "--of", "block", "--origin", "50,0,0",
    ]);
    let stamp = "2026-11-03T00:00:00";
    let e = p.fails(
        &[
            "export",
            "frame",
            "--out",
            "frame.step",
            "--time-stamp",
            stamp,
        ],
        "export_failed",
        1,
    );
    assert_eq!(e["details"]["failing"][0]["part"], "block", "{e}");
    assert_eq!(
        e["details"]["failing"][0]["code"], "import_budget_exceeded",
        "{e}"
    );
    assert!(!p.direct.join("frame.step").exists());
    for out in ["frame.step", "frame.stl"] {
        let args = [
            "export",
            "frame",
            "--out",
            out,
            "--time-stamp",
            stamp,
            "--skip-failing",
        ];
        let (code, v) = p.both_from("", &args);
        assert_eq!((code, &v["ok"]), (0, &Value::Bool(true)), "{v}");
        assert_eq!(v["result"]["skipped"][0]["part"], "block", "{v}");
        let warnings = v["warnings"].as_array().unwrap();
        assert_eq!(warnings.len(), 1, "{v}");
        assert!(warnings[0].as_str().unwrap().starts_with("block/"), "{v}");
        // STEP's transfer names what was left out (ryucad 37.A, #593);
        // STL gives no transfer.
        if out.ends_with(".step") {
            let omitted = v["result"]["transfer"]["omitted"].as_array().unwrap();
            let features: Vec<&Value> =
                omitted.iter().filter(|o| o["what"] == "features").collect();
            assert_eq!(features.len(), 1, "{v}");
            assert_eq!(features[0]["count"], 1, "{v}");
        }
        let products = v["result"]["products"].as_array().unwrap();
        let bodies =
            |part: &str| products.iter().find(|x| x["part"] == part).unwrap()["bodies"].clone();
        assert_eq!((bodies("p"), bodies("block")), (json!(1), json!(0)), "{v}");
        assert_eq!(
            fs::read(p.direct.join(out)).unwrap(),
            fs::read(p.daemon.join(out)).unwrap()
        );
    }
    // The box written imports again: six faces.
    p.ok(&[
        "config",
        "set",
        "heal.budget",
        &ryucad::import::DEFAULT_HEAL_BUDGET.to_string(),
    ]);
    p.ok(&["import", "--solid", "frame.step", "--part", "again"]);
}

#[test]
fn mesh_exports_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "p"]);
    p.ok(&[
        "feature", "add", "p", "box", "--id", "b", "--param", "x=10", "--param", "y=20", "--param",
        "z=5",
    ]);
    // STL by extension, binary: twelve triangles in millimetres.
    let v = p.ok(&["export", "p", "--out", "p.stl"]);
    assert_eq!(
        (&v["format"], &v["unit"], &v["ascii"]),
        (&json!("stl"), &json!("mm"), &json!(false))
    );
    assert_eq!(v["mesh"]["chord"]["value"], "0.01 mm");
    assert_eq!(v["products"][0]["triangles"], 12);
    let bytes = fs::read(p.direct.join("p.stl")).unwrap();
    assert_eq!(bytes, fs::read(p.daemon.join("p.stl")).unwrap());
    assert_eq!(bytes.len(), 84 + 50 * 12);
    assert!(bytes.starts_with(b"ryucad "));
    // ASCII in centimetres, by name, with the mesh options.
    let v = p.ok(&[
        "export",
        "p",
        "--out",
        "p.txt",
        "--format",
        "stl",
        "--ascii",
        "--unit",
        "cm",
        "--chord",
        "0.1 mm",
        "--angle",
        "30 deg",
        "--max-edge",
        "5 mm",
    ]);
    assert_eq!(v["mesh"]["max_edge"]["value"], "5 mm");
    let text = fs::read_to_string(p.direct.join("p.txt")).unwrap();
    assert!(text.starts_with("solid p/b\n"), "{text}");
    assert!(text.contains("vertex 1 2 0.5\n"), "{text}");
    // Options another format takes are refused before anything is written.
    for args in [
        &["export", "p", "--out", "x.step", "--chord", "0.1 mm"][..],
        &["export", "p", "--out", "x.stl", "--schema", "ap214"],
        &["export", "p", "--out", "x.stl", "--chord", "2 * 1 mm"],
        &["export", "p", "--out", "x.stl", "--angle", "120 deg"],
    ] {
        p.fails(args, "invalid_param", 1);
    }
    assert!(!p.direct.join("x.stl").exists() && !p.direct.join("x.step").exists());
    // 3MF by extension, in metres, its creation date the time stamp.
    let v = p.ok(&[
        "export",
        "p",
        "--out",
        "p.3mf",
        "--unit",
        "m",
        "--time-stamp",
        "2026-10-28T00:00:00",
    ]);
    assert_eq!((&v["format"], &v["unit"]), (&json!("3mf"), &json!("m")));
    let bytes = fs::read(p.direct.join("p.3mf")).unwrap();
    assert_eq!(bytes, fs::read(p.daemon.join("p.3mf")).unwrap());
    assert!(bytes.starts_with(b"PK\x03\x04"));
    p.fails(
        &["export", "p", "--out", "x.3mf", "--ascii"],
        "invalid_param",
        1,
    );
}

#[test]
fn usd_exports_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "p"]);
    p.ok(&[
        "feature",
        "add",
        "p",
        "cylinder",
        "--id",
        "c",
        "--param",
        "radius=5",
        "--param",
        "height=20",
    ]);
    // usda by extension: a BrepArray and a mesh, written by the daemon.
    let v = p.ok(&[
        "export",
        "p",
        "--out",
        "p.usda",
        "--time-stamp",
        "2026-10-29T00:00:00",
    ]);
    assert_eq!(
        (&v["format"], &v["unit"], &v["brep"]),
        (&json!("usda"), &json!("mm"), &json!(true))
    );
    let text = fs::read_to_string(p.direct.join("p.usda")).unwrap();
    assert_eq!(text, fs::read_to_string(p.daemon.join("p.usda")).unwrap());
    assert!(text.starts_with("#usda 1.0\n"));
    assert!(text.contains("def BrepArray \"brep\"") && text.contains("def Mesh \"mesh\""));
    // B-rep only, by name, in metres with a pipe tolerance of its own.
    let v = p.ok(&[
        "export",
        "p",
        "--out",
        "p.txt",
        "--format",
        "usda",
        "--no-mesh",
        "--unit",
        "m",
        "--pipe-tolerance",
        "0.001 mm",
        // Fixed: the two ways run a second apart may write two times.
        "--time-stamp",
        "2026-10-29T00:00:00",
    ]);
    assert_eq!(v["pipe_tolerance"]["value"], "0.001 mm");
    let text = fs::read_to_string(p.direct.join("p.txt")).unwrap();
    assert!(!text.contains("def Mesh") && text.contains("metersPerUnit = 1\n"));
    // Neither, or options that don't apply, are refused before anything is
    // written.
    for args in [
        &["export", "p", "--out", "x.usda", "--no-mesh", "--no-brep"][..],
        &[
            "export",
            "p",
            "--out",
            "x.usda",
            "--no-mesh",
            "--chord",
            "1 mm",
        ],
        &["export", "p", "--out", "x.usda", "--ascii"],
        &["export", "p", "--out", "x.stl", "--no-brep"],
        &["export", "p", "--out", "x.usdz", "--ascii"],
    ] {
        p.fails(args, "invalid_param", 1);
    }
    assert!(!p.direct.join("x.usda").exists() && !p.direct.join("x.stl").exists());
    // The binary encodings by extension, `.usd` as usdc: the same bytes
    // both ways, and the usdz holding the usdc.
    let mut usdc = Vec::new();
    for (file, format) in [("p.usdc", "usdc"), ("p.usd", "usdc"), ("p.usdz", "usdz")] {
        let v = p.ok(&[
            "export",
            "p",
            "--out",
            file,
            "--time-stamp",
            "2026-10-29T00:00:00",
        ]);
        assert_eq!(v["format"], format, "{file}");
        let bytes = fs::read(p.direct.join(file)).unwrap();
        assert_eq!(bytes, fs::read(p.daemon.join(file)).unwrap(), "{file}");
        if format == "usdc" {
            assert_eq!(&bytes[..8], b"PXR-USDC");
            usdc = bytes;
        } else {
            assert_eq!(&bytes[30..36], b"p.usdc");
            assert_eq!(&bytes[64..64 + usdc.len()], &usdc[..]);
        }
    }
}

#[test]
fn imported_assemblies_and_updates_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    let occt = Path::new(env!("CARGO_MANIFEST_DIR")).join("../ryustep/tests/data/occt");
    let beside = p.direct.parent().unwrap();
    let text = fs::read_to_string(occt.join("assembly.stp")).unwrap();
    fs::write(beside.join("asm.stp"), &text).unwrap();
    // XDE's assembly: a block placed twice and a pin.
    let made = p.ok(&["import", "--solid", "../asm.stp"]);
    let parts: Vec<(&str, &str)> = made["parts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| (x["part"].as_str().unwrap(), x["kind"].as_str().unwrap()))
        .collect();
    assert_eq!(
        parts,
        [("assembly", "assembly"), ("block", "part"), ("pin", "part")]
    );
    let tree = p.ok(&["assembly", "tree", "assembly"]);
    assert_eq!(tree["instances"].as_array().unwrap().len(), 3, "{tree}");
    // The pin moved 10 mm in a new version: a dry run says so and writes
    // nothing; the update moves it.
    let moved = text.replace(
        "#24 = CARTESIAN_POINT('',(0.,50.,0.));",
        "#24 = CARTESIAN_POINT('',(0.,60.,0.));",
    );
    assert_ne!(moved, text);
    fs::write(beside.join("asm2.stp"), &moved).unwrap();
    let dry = p.ok(&[
        "import",
        "--solid",
        "../asm2.stp",
        "--update",
        "imports/asm.step",
        "--dry-run",
    ]);
    assert_eq!(
        (&dry["update"], &dry["dry_run"]),
        (&json!(true), &json!(true))
    );
    let pose = |p: &Pair| {
        let v = p.ok(&["feature", "show", "assembly", "3"]);
        v["pose"]["origin_m"].clone()
    };
    assert_eq!(pose(&p), json!([0, 0.05, 0]));
    p.ok(&[
        "import",
        "--solid",
        "../asm2.stp",
        "--update",
        "imports/asm.step",
    ]);
    assert_eq!(pose(&p), json!([0, 0.06, 0]));
    // Undone through the daemon (undo needs one), in one step: the bytes,
    // the hashes and the pose.
    let (code, v) = p.run_in(&p.daemon, "", &["undo"]);
    assert_eq!(code, 0, "{v}");
    let (_, v) = p.run_in(&p.daemon, "", &["feature", "show", "assembly", "3"]);
    assert_eq!(v["result"]["pose"]["origin_m"], json!([0, 0.05, 0]));
    assert_eq!(
        fs::read_to_string(p.daemon.join("imports/asm.step")).unwrap(),
        text
    );
    p.fails(
        &[
            "import",
            "--solid",
            "../asm2.stp",
            "--update",
            "imports/nothing.step",
        ],
        "not_found",
        1,
    );
}

#[test]
fn boms_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    // One project ID both ways, so properties' writes answer alike.
    p.write(
        "ryucad.json",
        "{\n  \"default_unit\": \"mm\",\n  \"format\": 2,\n  \"kind\": \"ryucad.project\",\n  \"project\": \"0123456789abcdef0123456789abcdef\"\n}\n",
    );
    for part in ["bolt", "tube"] {
        p.ok(&["part", "create", part]);
        p.ok(&[
            "feature", "add", part, "box", "--id", "b", "--param", "x=1", "--param", "y=1",
            "--param", "z=1",
        ]);
    }
    p.ok(&["props", "set", "bolt", "number=100", "name=Bolt, M4"]);
    p.ok(&[
        "props",
        "set",
        "tube",
        "number=300",
        "uom=m",
        "amount=600 mm",
    ]);
    p.ok(&["part", "create", "frame", "--assembly"]);
    for (id, of) in [("b1", "bolt"), ("b2", "bolt"), ("t1", "tube")] {
        p.ok(&[
            "feature", "add", "frame", "instance", "--id", id, "--of", of,
        ]);
    }
    let v = p.ok(&["bom"]);
    assert_eq!((&v["schema"], &v["root"]), (&json!(1), &json!("frame")));
    assert_eq!(v["tree"]["children"][0]["quantity"]["count"], 2);
    let v = p.ok(&["bom", "frame", "--flat"]);
    assert_eq!(v["flat"][1]["quantity"]["text"], "0.6 m");
    let v = p.ok(&["bom", "--out", "out/bom.csv"]);
    assert_eq!(v["out"], "out/bom.csv");
    assert!(v.get("csv").is_none());
    let csv = fs::read_to_string(p.direct.join("out/bom.csv")).unwrap();
    assert_eq!(
        csv,
        fs::read_to_string(p.daemon.join("out/bom.csv")).unwrap()
    );
    assert_eq!(
        csv,
        "level,item,number,name,part,revision,quantity,uom,make_buy,material,description\n\
         1,1,100,\"Bolt, M4\",bolt,working,2,each,make,,\n\
         2,2,300,,tube,working,0.6,m,make,,\n"
    );
    // ryucad 50.D: the workbook, by its .xlsx suffix or --format xlsx,
    // written where --out says; the same bytes in process and by a daemon.
    let v = p.ok(&["bom", "--out", "out/bom.xlsx"]);
    assert!(v["out"].as_str().unwrap().ends_with("bom.xlsx"), "{v}");
    assert!(v["bytes"].as_u64().unwrap() > 0, "{v}");
    let book = fs::read(p.direct.join("out/bom.xlsx")).unwrap();
    assert_eq!(book, fs::read(p.daemon.join("out/bom.xlsx")).unwrap());
    let sheets: std::collections::BTreeMap<String, Vec<u8>> =
        ryupdm::package::zip::read(&book, 1 << 24, &[])
            .unwrap()
            .into_iter()
            .collect();
    let indented = String::from_utf8(sheets["xl/worksheets/sheet1.xml"].clone()).unwrap();
    assert!(indented.contains("<t>Bolt, M4</t>"), "{indented}");
    assert!(indented.contains("<v>0.6</v>"), "{indented}");
    p.ok(&["bom", "frame", "--format", "xlsx", "--out", "out/b2.XLSX"]);
    assert_eq!(fs::read(p.direct.join("out/b2.XLSX")).unwrap(), book);
    p.fails(&["bom", "--format", "xlsx"], "usage", 2);
    p.fails(
        &["bom", "--flat", "--out", "out/flat.xlsx"],
        "invalid_param",
        1,
    );
    // Item numbers: set together, refused when they would clash, compacted,
    // and each change undone whole.
    let v = p.ok(&["bom", "renumber", "frame", "bolt=5", "tube=1"]);
    assert_eq!(v["items"], json!({"bolt": 5, "tube": 1}));
    let v = p.ok(&["bom", "--format", "csv"]);
    assert!(v["csv"].as_str().unwrap().contains("\n5,5,100,"), "{v}");
    p.fails(
        &["bom", "renumber", "frame", "bolt=1"],
        "bom_item_duplicate",
        1,
    );
    p.fails(&["bom", "renumber", "frame", "nut=3"], "not_found", 1);
    p.fails(&["bom", "renumber", "frame", "bolt=x"], "invalid_param", 1);
    p.fails(&["bom", "renumber", "bolt", "bolt=1"], "wrong_part_kind", 1);
    p.fails(
        &["bom", "renumber", "frame", "--compact", "bolt=1"],
        "usage",
        2,
    );
    let v = p.ok(&["bom", "renumber", "frame", "--compact"]);
    assert_eq!(v["items"], json!({"tube": 1, "bolt": 2}));
    let (code, v) = p.run_in(&p.daemon, "", &["undo"]);
    assert_eq!(code, 0, "{v}");
    let list: Value =
        serde_json::from_str(&fs::read_to_string(p.daemon.join("parts/frame/part.json")).unwrap())
            .unwrap();
    assert_eq!(list["items"], json!({"bolt": 5, "tube": 1}));
    let v = p.ok(&["where-used", "bolt", "--direct"]);
    assert_eq!(v["working"][0]["count"], 2);
    p.fails(&["bom", "diff"], "not_a_git_repo", 1);
    p.fails(&["bom", "--format", "xml"], "invalid_param", 1);
    p.fails(
        &["bom", "--out", "out/x.csv", "--format", "json"],
        "invalid_param",
        1,
    );
    p.fails(&["where-used", "nope!"], "invalid_id", 1);
}

/// Runs ryucad in process in `dir`, as a library's own agent would, and
/// returns its answer.
fn alone(dir: &Path, args: &[&str]) -> Value {
    let out = Command::cargo_bin("ryucad")
        .unwrap()
        .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
        .current_dir(dir)
        .args(args)
        .env("RYUCAD_NO_DAEMON", "1")
        .env("RYUCAD_CONFIG_DIR", dir.with_extension("config"))
        .env("RYUCAD_CACHE_DIR", dir.with_extension("cache"))
        .output()
        .unwrap();
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["ok"], true, "{args:?}: {v}");
    v["result"].clone()
}

#[test]
fn dependencies_from_the_cli() {
    // A library: its bracket released as A, official on main.
    let lib = tempfile::tempdir().unwrap();
    let l = lib.path().join("fasteners");
    fs::create_dir(&l).unwrap();
    git(&l, &["init", "-q", "-b", "main"]);
    alone(&l, &["init", "--unit", "mm"]);
    alone(&l, &["part", "create", "bracket"]);
    alone(
        &l,
        &[
            "feature", "add", "bracket", "box", "--id", "b", "--param", "x=10", "--param", "y=10",
            "--param", "z=5",
        ],
    );
    alone(&l, &["props", "set", "bracket", "number=BR-1"]);
    git(&l, &["add", "."]);
    git(&l, &["commit", "-q", "-m", "bracket"]);
    alone(&l, &["release", "propose", "bracket"]);
    git(&l, &["add", "."]);
    git(&l, &["commit", "-q", "-m", "bracket A"]);
    let url = format!("file://{}", l.display());

    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    let added = p.ok(&["deps", "add", &url]);
    assert_eq!(added["dependency"]["name"], "fasteners", "{added}");
    p.fails(&["deps", "add", &url], "duplicate_id", 1);
    p.fails(&["deps", "add", "fasteners"], "dependency_invalid", 1);
    let parts = p.ok(&["deps", "parts", "fasteners"]);
    assert_eq!(parts["parts"][0]["of"], "fasteners:bracket", "{parts}");
    assert_eq!(parts["parts"][0]["labels"][0]["label"], "A", "{parts}");
    p.ok(&["part", "create", "frame", "--assembly"]);
    p.fails(
        &[
            "feature",
            "add",
            "frame",
            "instance",
            "--id",
            "b",
            "--of",
            "fasteners:bracket",
        ],
        "instance_foreign_working",
        1,
    );
    p.ok(&[
        "feature",
        "add",
        "frame",
        "instance",
        "--id",
        "b",
        "--of",
        "fasteners:bracket",
        "--rev",
        "A",
    ]);
    let r = p.ok(&["rebuild", "frame"]);
    assert_eq!(r["parts"][0]["features"][0]["ok"], true, "{r}");
    let list = p.ok(&["deps", "list"]);
    let labels = &list["dependencies"][0]["labels"];
    assert_eq!(labels[0]["label"], "A", "{list}");
    assert_eq!(
        labels[0]["instances"],
        json!([{"assembly": "frame", "instance": "b"}])
    );
    assert!(p.direct.join("ryucad.lock").is_file());
    assert_eq!(p.ok(&["deps", "outdated"])["outdated"], json!([]));
    // The library releases B: outdated once fetched, then moved.
    alone(&l, &["feature", "edit", "bracket", "b", "--param", "x=20"]);
    alone(&l, &["release", "propose", "bracket"]);
    git(&l, &["add", "."]);
    git(&l, &["commit", "-q", "-m", "bracket B"]);
    assert_eq!(p.ok(&["deps", "outdated"])["outdated"], json!([]));
    p.ok(&["deps", "fetch"]);
    let out = p.ok(&["deps", "outdated"]);
    assert_eq!(out["outdated"][0]["latest"], "B", "{out}");
    let dry = p.ok(&["deps", "update", "--dry-run"]);
    assert_eq!(dry["moved"][0]["to"], "B", "{dry}");
    let moved = p.ok(&["deps", "update", "--offline"]);
    assert_eq!(moved["moved"][0]["from"], "A", "{moved}");
    p.fails(&["deps", "remove", "fasteners"], "has_dependents", 1);
    // In a session, the move is one undoable change, lock and all.
    let (code, v) = p.run_in(&p.daemon, "", &["undo"]);
    assert_eq!((code, &v["ok"]), (0, &json!(true)), "{v}");
    let (_, v) = p.run_in(&p.daemon, "", &["deps", "outdated"]);
    assert_eq!(v["result"]["outdated"][0]["label"], "A", "{v}");
    let lock = fs::read_to_string(p.daemon.join("ryucad.lock")).unwrap();
    assert!(lock.contains("bracket/A"), "{lock}");
}

#[test]
fn structure_across_projects_from_the_cli() {
    // The library of dependencies_from_the_cli: its bracket released as A.
    let lib = tempfile::tempdir().unwrap();
    let l = lib.path().join("fasteners");
    fs::create_dir(&l).unwrap();
    git(&l, &["init", "-q", "-b", "main"]);
    alone(&l, &["init", "--unit", "mm"]);
    alone(&l, &["part", "create", "bracket"]);
    alone(
        &l,
        &[
            "feature", "add", "bracket", "box", "--id", "b", "--param", "x=10", "--param", "y=10",
            "--param", "z=5",
        ],
    );
    alone(&l, &["props", "set", "bracket", "number=BR-1"]);
    git(&l, &["add", "."]);
    git(&l, &["commit", "-q", "-m", "bracket"]);
    alone(&l, &["release", "propose", "bracket"]);
    git(&l, &["add", "."]);
    git(&l, &["commit", "-q", "-m", "bracket A"]);
    let url = format!("file://{}", l.display());

    // A product in a repository of its own (each copy its own), placing
    // two brackets.
    let p = Pair::new();
    for root in [&p.direct, &p.daemon] {
        git(root, &["init", "-q", "-b", "main"]);
    }
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["deps", "add", &url]);
    p.ok(&["part", "create", "frame", "--assembly"]);
    for id in ["b1", "b2"] {
        p.ok(&[
            "feature",
            "add",
            "frame",
            "instance",
            "--id",
            id,
            "--of",
            "fasteners:bracket",
            "--rev",
            "A",
        ]);
    }
    // The BOM follows the bracket into its project.
    let bom = p.ok(&["bom", "frame", "--flat"]);
    let row = &bom["flat"][0];
    assert_eq!(
        (&row["part"], &row["dependency"], &row["quantity"]["count"]),
        (&json!("bracket"), &json!("fasteners"), &json!(2)),
        "{bom}"
    );
    assert_eq!(row["properties"]["number"], "BR-1");
    let csv = p.ok(&["bom", "frame", "--flat", "--format", "csv"]);
    let csv = csv["csv"].as_str().unwrap();
    assert!(csv.lines().next().unwrap().ends_with(",project"), "{csv}");
    assert!(csv.lines().nth(1).unwrap().ends_with(",fasteners"), "{csv}");
    // Where-used of the library's part, and what the project places.
    let used = p.ok(&["where-used", "fasteners:bracket", "--no-dependents"]);
    assert_eq!(used["working"][0]["count"], 2, "{used}");
    let uses = p.ok(&["deps", "uses"]);
    assert_eq!(uses["working"][0]["places"][0]["count"], 2, "{uses}");
    let check = p.ok(&["check"]);
    assert!(
        check["findings"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["source"] != "deps"),
        "{check}"
    );
    // The library searches the product's checkout for its bracket.
    let direct = p.direct.display().to_string();
    let found = alone(&l, &["where-used", "bracket", "--in", &direct]);
    assert_eq!(found["working"][0]["folder"], json!(direct), "{found}");
    assert_eq!(found["working"][0]["count"], 2, "{found}");

    // A copy of the product takes an ID of its own, one undoable change.
    for root in [&p.direct, &p.daemon] {
        // A random ID each.
        let (code, v) = p.run_in(root, "", &["pdm", "init"]);
        assert_eq!(code, 0, "{v}");
        fs::write(root.join(".git/info/exclude"), "*.cache\n").unwrap();
        git(root, &["add", "."]);
        git(root, &["commit", "-q", "-m", "frame"]);
    }
    let manifest = |root: &Path| -> Value {
        serde_json::from_str(&fs::read_to_string(root.join("ryucad.json")).unwrap()).unwrap()
    };
    let before = manifest(&p.daemon)["project"].clone();
    let (code, v) = p.run_in(&p.daemon, "", &["pdm", "new-id"]);
    assert_eq!((code, &v["ok"]), (0, &json!(true)), "{v}");
    assert_eq!(v["result"]["forked_from"]["project"], before);
    assert_ne!(manifest(&p.daemon)["project"], before);
    let (code, v) = p.run_in(&p.daemon, "", &["undo"]);
    assert_eq!((code, &v["ok"]), (0, &json!(true)), "{v}");
    assert_eq!(manifest(&p.daemon)["project"], before);
    assert!(manifest(&p.daemon).get("forked_from").is_none());
}

#[test]
fn org_where_used_against_a_fake_service() {
    use fake_review::{Fake, json};
    let dir = tempfile::tempdir().unwrap();
    let empty = tempfile::tempdir().unwrap();
    let run = |args: &[&str], url: &str, token: Option<&str>| {
        let mut cmd = Command::cargo_bin("ryucad").unwrap();
        // No repository above the test's folder is found (#1004).
        cmd.env("GIT_CEILING_DIRECTORIES", std::env::temp_dir());
        cmd.current_dir(dir.path())
            .args(args)
            .env("RYUCAD_NO_DAEMON", "1")
            .env("RYUCAD_CACHE_DIR", empty.path().join("cache"))
            .env("RYUCAD_CONFIG_DIR", empty.path().join("config"))
            .env("RYUCAD_REVIEW_URL", url)
            .env_remove("RYUCAD_REVIEW_TOKEN")
            .env_remove("GH_TOKEN")
            .env_remove("GITHUB_TOKEN")
            .env("PATH", empty.path());
        if let Some(t) = token {
            cmd.env("RYUCAD_REVIEW_TOKEN", t);
        }
        let out = cmd.output().unwrap();
        (
            out.status.code().unwrap(),
            serde_json::from_slice::<Value>(&out.stdout).unwrap(),
        )
    };
    let (code, _) = run(&["init"], "http://127.0.0.1:9", None);
    assert_eq!(code, 0);
    // No ID yet: the service can't know the project.
    let (code, v) = run(
        &["where-used", "p", "--org"],
        "http://127.0.0.1:9",
        Some("tok"),
    );
    assert_eq!(
        (code, v["error"]["code"].as_str()),
        (1, Some("project_id_missing")),
        "{v}"
    );
    let (code, _) = run(&["pdm", "init"], "http://127.0.0.1:9", None);
    assert_eq!(code, 0);
    let manifest: Value =
        serde_json::from_str(&fs::read_to_string(dir.path().join("ryucad.json")).unwrap()).unwrap();
    let id = manifest["project"].as_str().unwrap().to_owned();
    let answer = json!({"schema": 1, "part": "p", "project": id, "working": [],
        "released": [{"repo": "acme/widget", "commit": "c".repeat(40), "assembly": "asm",
                      "label": "A", "state": "released", "count": 2, "uses": []}],
        "problems": []});
    let fake = Fake::start(vec![
        json(
            "GET",
            &format!("/api/v1/where-used?project={id}&part=p&label=A"),
            200,
            answer.clone(),
        ),
        json(
            "GET",
            &format!("/api/v1/where-used?project={id}&part=p&direct=true"),
            200,
            json!({"schema": 2}),
        ),
        json(
            "GET",
            &format!("/api/v1/where-used?project={id}&part=q"),
            403,
            json!({"error": {"code": "forbidden", "message": "no"}}),
        ),
    ]);
    let (code, v) = run(
        &["where-used", "p", "--org", "--label", "A"],
        &fake.url,
        Some("tok"),
    );
    assert_eq!((code, &v["result"]), (0, &answer), "{v}");
    let seen = fake.seen.lock().unwrap().clone();
    assert_eq!(seen[0].auth.as_deref(), Some("Bearer tok"));
    // Another schema, the service's refusals, no token, no service.
    let (code, v) = run(
        &["where-used", "p", "--org", "--direct"],
        &fake.url,
        Some("tok"),
    );
    assert_eq!(
        (code, v["error"]["code"].as_str()),
        (4, Some("review_failed")),
        "{v}"
    );
    let (code, v) = run(&["where-used", "q", "--org"], &fake.url, Some("tok"));
    assert_eq!(
        (code, v["error"]["code"].as_str()),
        (1, Some("review_forbidden")),
        "{v}"
    );
    let (code, v) = run(&["where-used", "p", "--org"], &fake.url, None);
    assert_eq!(
        (code, v["error"]["code"].as_str()),
        (1, Some("review_unauthenticated")),
        "{v}"
    );
    let (code, v) = run(
        &["where-used", "p", "--org"],
        "http://127.0.0.1:9",
        Some("tok"),
    );
    assert_eq!(
        (code, v["error"]["code"].as_str()),
        (4, Some("review_unreachable")),
        "{v}"
    );
    // --org asks no other folder.
    let (code, _) = run(
        &["where-used", "p", "--org", "--in", "x"],
        &fake.url,
        Some("tok"),
    );
    assert_eq!(code, 2);
}

/// Parts `p0`… each a box with a hole cut through it: a check of them all
/// takes a while in a debug build.
fn many_parts(p: &Pair, n: usize) {
    p.ok(&["init"]);
    for i in 0..n {
        let part = format!("p{i}");
        p.ok(&["part", "create", &part]);
        p.ok(&[
            "feature", "add", &part, "box", "--id", "b", "--param", "x=10", "--param", "y=20",
            "--param", "z=5",
        ]);
        p.ok(&[
            "feature",
            "add",
            &part,
            "cylinder",
            "--id",
            "c",
            "--param",
            "radius=2",
            "--param",
            "height=30",
            "--operation",
            "cut",
            "--target",
            "b",
        ]);
    }
}

/// `--progress` prints a long request's progress on stderr (a line a
/// second, and its end); stdout is the one envelope, the same both ways.
/// `ryucad cancel` of a token nothing runs cancels nothing.
#[test]
fn progress_goes_to_stderr_both_ways() {
    let p = Pair::new();
    many_parts(&p, 3);
    let plain = p.ok(&["rebuild"]);
    for root in [&p.direct, &p.daemon] {
        let out = p
            .spawned(root, &["--progress", "rebuild"])
            .wait_with_output()
            .unwrap();
        let err = String::from_utf8(out.stderr).unwrap();
        assert!(err.lines().any(|l| l == "rebuild: 3/3 parts (p2)"), "{err}");
        let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(doc["ok"], true);
        assert_eq!(doc["result"]["parts"], plain["parts"]);
    }
    let r = p.ok(&["cancel", "nothing-runs"]);
    assert_eq!(r, json!({"cancelled": false, "token": "nothing-runs"}));
}

/// Ctrl+C stops a long request at its next boundary, both ways, and where
/// it ran here because no daemon could be reached (#2587): the envelope
/// says `cancelled` with its counts and the CLI exits 4; asked again, the
/// request answers as one never cancelled.
#[cfg(unix)]
#[test]
fn ctrl_c_cancels_a_long_request_both_ways() {
    use std::io::BufRead;
    let p = Pair::new();
    many_parts(&p, 24);
    let expected = p.ok(&["check"]);
    for (root, reached) in [(&p.direct, true), (&p.daemon, true), (&p.daemon, false)] {
        let mut cmd = p.piped(root, &["--progress", "check"]);
        if !reached {
            // A runtime folder that can't be created: no daemon is possible.
            cmd.env("RYUCAD_RUNTIME_DIR", root.join("ryucad.json").join("run"));
        }
        let mut child = cmd.spawn().unwrap();
        // Its first progress line: it is running, with its handler in.
        let mut err = std::io::BufReader::new(child.stderr.take().unwrap());
        let mut line = String::new();
        while err.read_line(&mut line).unwrap() > 0 && !line.contains(" parts (") {
            line.clear();
        }
        assert!(line.contains(" parts ("), "{line}");
        let pid = i32::try_from(child.id()).unwrap();
        // SAFETY: a signal to a child this test spawned.
        assert_eq!(unsafe { libc::kill(pid, libc::SIGINT) }, 0);
        let out = child.wait_with_output().unwrap();
        assert_eq!(out.status.code(), Some(4), "{root:?} {reached}");
        let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(doc["error"]["code"], "cancelled", "{doc}");
        assert!(doc["error"]["details"]["total"].as_u64().is_some(), "{doc}");
        let (code, again) = p.run_in(root, "", &["check"]);
        assert_eq!(code, 0);
        assert_eq!(again["result"], expected, "{root:?}");
    }
}

/// A command held at a point of its request (`ryu_session`'s
/// `TEST_PAUSE_VAR`), and what its stderr says from there.
#[cfg(unix)]
struct Held {
    child: std::process::Child,
    err: std::io::BufReader<std::process::ChildStderr>,
    hold: PathBuf,
}

#[cfg(unix)]
impl Held {
    /// `cmd` once it is `at` (`check`, its first boundary, or `write`).
    fn at(at: &str, mut cmd: std::process::Command, hold: PathBuf) -> Held {
        cmd.env("RYU_SESSION_TEST_PAUSE", format!("{at}:{}", hold.display()));
        if at == "write" {
            // The wait for a cancel is over long before the write is.
            cmd.env("RYU_SESSION_TEST_CANCEL_WAIT", "1");
        }
        let mut child = cmd
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        while !hold.exists() {
            assert!(child.try_wait().unwrap().is_none(), "it never got to {at}");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let err = std::io::BufReader::new(child.stderr.take().unwrap());
        Held { child, err, hold }
    }

    fn interrupt(&self) {
        // SAFETY: a signal to a child this test spawned.
        let sent = unsafe { libc::kill(i32::try_from(self.child.id()).unwrap(), libc::SIGINT) };
        assert_eq!(sent, 0);
    }

    /// Reads stderr up to a line with `text`.
    fn says(&mut self, text: &str) {
        use std::io::BufRead;
        let mut all = String::new();
        while !all.contains(text) {
            assert!(
                self.err.read_line(&mut all).unwrap() > 0,
                "no {text:?} in {all:?}"
            );
        }
    }

    /// Its exit code and answer, let go.
    fn ends(self) -> (i32, Value) {
        let _ = fs::remove_file(&self.hold);
        let out = self.child.wait_with_output().unwrap();
        let v = serde_json::from_slice(&out.stdout).unwrap_or_default();
        (out.status.code().unwrap(), v)
    }
}

/// #2587: Ctrl+C on a batch run in the CLI's own process, asked for with
/// `--no-daemon` or because no daemon could be reached. Before it writes it
/// is cancelled and the project is as it was; once it writes it is waited
/// for and finishes whole; a second Ctrl+C stops it.
#[cfg(unix)]
#[test]
fn ctrl_c_on_a_batch_run_in_process() {
    for fell_back in [false, true] {
        let p = Pair::new();
        p.ok(&["init"]);
        let ops = json!([
            {"method": "part.create", "params": {"part": "a"}},
            {"method": "part.create", "params": {"part": "b"}},
        ]);
        p.write("ops.json", &ops.to_string());
        let before = files(&p.direct);
        let hold = p.run.with_file_name("hold");
        let held = |at: &str| {
            let mut cmd = p.piped(&p.direct, &["batch", "ops.json"]);
            if fell_back {
                // A runtime folder that can't be created.
                cmd.env_remove("RYUCAD_NO_DAEMON")
                    .env("RYUCAD_RUNTIME_DIR", p.direct.join("ryucad.json/run"));
            }
            Held::at(at, cmd, hold.clone())
        };
        let h = held("check");
        h.interrupt();
        // It goes on by itself once cancelled.
        let out = h.child.wait_with_output().unwrap();
        let v: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(
            (out.status.code(), &v["error"]["code"]),
            (Some(4), &json!("cancelled"))
        );
        assert_eq!(files(&p.direct), before);
        fs::remove_file(&hold).unwrap();

        let mut h = held("write");
        h.interrupt();
        h.says("waiting for it to finish");
        h.interrupt();
        h.says("some files may have been changed; `ryucad doctor`");
        assert_eq!(h.child.wait().unwrap().code(), Some(130));
        fs::remove_file(&hold).unwrap();

        let mut h = held("write");
        h.interrupt();
        h.says("waiting for it to finish");
        let (code, v) = h.ends();
        assert_eq!((code, &v["ok"]), (0, &json!(true)), "{v}");
        assert_eq!(
            v["warnings"].as_array().unwrap().len(),
            usize::from(fell_back),
            "{v}"
        );
        // What the same batch leaves when nothing interrupts it.
        assert_eq!(p.run_in(&p.daemon, "", &["batch", "ops.json"]).0, 0);
        assert_eq!(files(&p.direct), files(&p.daemon));
        assert_ne!(files(&p.direct), before);
    }
}

/// #2768: Ctrl+C before the daemon has registered the batch still cancels
/// it: the CLI asks again until the daemon has it.
#[cfg(unix)]
#[test]
fn ctrl_c_before_the_daemon_has_the_batch_cancels_it() {
    let p = Pair::new();
    p.ok(&["init"]);
    let ops = json!([{"method": "part.create", "params": {"part": "a"}}]);
    p.write("ops.json", &ops.to_string());
    let before = files(&p.daemon);
    let hold = p.run.with_file_name("hold");
    // The daemon the batch starts is the one held.
    p.run_in(&p.daemon, "", &["daemon", "stop"]);
    let mut cmd = p.piped(&p.daemon, &["batch", "ops.json"]);
    cmd.env("RYU_SESSION_TEST_CANCEL_WAIT", "20000");
    // Held at its first boundary too, until a cancel has come.
    let mut h = Held::at("start+check", cmd, hold);
    h.interrupt();
    // Time for the first cancel to find nothing. On a machine too slow for
    // that, the first finds the batch, and the answer is the same.
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(h.child.try_wait().unwrap().is_none(), "it gave up");
    let (code, v) = h.ends();
    assert_eq!((code, &v["error"]["code"]), (4, &json!("cancelled")), "{v}");
    // The batch's own answer, not the CLI's once it has waited for one.
    assert_eq!(v["error"]["details"]["answered"], Value::Null, "{v}");
    assert_eq!(files(&p.daemon), before);
}

/// Every file under `root`, by its path.
#[cfg(unix)]
fn files(root: &Path) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
    let mut out = std::collections::BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                stack.push(p);
            } else {
                out.insert(
                    p.strip_prefix(root).unwrap().to_owned(),
                    fs::read(&p).unwrap(),
                );
            }
        }
    }
    out
}

/// #382: Git's credential helpers, which gix runs as children of ryucad,
/// are told never to prompt (Git Credential Manager's sign-in window with
/// nobody there, a terminal prompt in a daemon), and a fetch refused for
/// want of credentials says how to sign in.
#[cfg(unix)]
#[test]
fn credential_helpers_are_told_not_to_prompt() {
    use std::io::{Read, Write};
    // A server that asks every request for credentials.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for mut s in listener.incoming().flatten() {
            let mut buf = [0u8; 4096];
            let _ = s.read(&mut buf);
            let _ = s.write_all(
                b"HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"x\"\r\n\
                  Content-Length: 0\r\nConnection: close\r\n\r\n",
            );
        }
    });
    let t = tempfile::tempdir().unwrap();
    // A credential helper that writes down its environment and knows nothing.
    let helper = t.path().join("git-credential-env");
    ryu_doc::testing::write_program(&helper, "#!/bin/sh\nenv > \"$0.out\"\nexit 0\n");
    let root = t.path().join("p");
    fs::create_dir(&root).unwrap();
    let path = format!("{}:{}", t.path().display(), std::env::var("PATH").unwrap());
    let run = |args: &[&str]| {
        Command::cargo_bin("ryucad")
            .unwrap()
            .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
            .current_dir(&root)
            .args(args)
            .env("RYUCAD_NO_DAEMON", "1")
            .env("RYUCAD_CONFIG_DIR", t.path().join("config"))
            .env("RYUCAD_CACHE_DIR", t.path().join("cache"))
            .env("RYUCAD_DEPS_DIR", t.path().join("deps"))
            .env("PATH", &path)
            .env("GIT_CONFIG_COUNT", "1")
            .env("GIT_CONFIG_KEY_0", "credential.helper")
            .env("GIT_CONFIG_VALUE_0", "env")
            .env_remove("GCM_INTERACTIVE")
            .env_remove("GIT_TERMINAL_PROMPT")
            .output()
            .unwrap()
    };
    assert!(run(&["init", "--unit", "mm"]).status.success());
    let url = format!("http://127.0.0.1:{port}/lib.git");
    let out = run(&["deps", "add", &url]);
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(out.status.code(), Some(4), "{v}");
    assert_eq!(v["error"]["code"], "dependency_fetch_failed", "{v}");
    let env =
        fs::read_to_string(t.path().join("git-credential-env.out")).expect("the helper was asked");
    assert!(env.contains("GCM_INTERACTIVE=never"), "{env}");
    assert!(env.contains("GIT_TERMINAL_PROMPT=0"), "{env}");
    let message = v["error"]["message"].as_str().unwrap();
    assert!(message.contains(&format!("git ls-remote {url}")), "{v}");
}

/// #2689: a header the user's Git configuration holds goes to the server
/// a dependency is fetched from, and a refusal doesn't repeat it.
#[test]
fn a_fetch_sends_the_users_git_header_and_never_tells_it() {
    use std::io::{BufRead, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (send, heads) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let lines = std::io::BufReader::new(stream.try_clone().unwrap()).lines();
            let head = lines.map_while(|l| l.ok().filter(|l| !l.is_empty()));
            let _ = send.send(head.collect::<Vec<_>>().join("\n"));
            let _ = stream.write_all(
                b"HTTP/1.1 503 Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
        }
    });
    let t = tempfile::tempdir().unwrap();
    let config = t.path().join("gitconfig");
    let header = "extraHeader = \"X-Token: s3cret\"";
    fs::write(&config, format!("[http \"{base}/\"]\n\t{header}\n")).unwrap();
    let root = t.path().join("p");
    fs::create_dir(&root).unwrap();
    let run = |args: &[&str]| {
        Command::cargo_bin("ryucad")
            .unwrap()
            .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
            .current_dir(&root)
            .args(args)
            .env("RYUCAD_NO_DAEMON", "1")
            .env("RYUCAD_CONFIG_DIR", t.path().join("config"))
            .env("RYUCAD_CACHE_DIR", t.path().join("cache"))
            .env("RYUCAD_DEPS_DIR", t.path().join("deps"))
            .env("GIT_CONFIG_GLOBAL", &config)
            .output()
            .unwrap()
    };
    assert!(run(&["init", "--unit", "mm"]).status.success());
    let out = run(&["deps", "add", &format!("{base}/lib.git")]);
    let said = String::from_utf8_lossy(&out.stdout) + std::str::from_utf8(&out.stderr).unwrap();
    assert_eq!(out.status.code(), Some(4), "{said}");
    assert!(said.contains("the server answered HTTP 503"), "{said}");
    assert!(!said.contains("s3cret"), "{said}");
    let head = heads.try_recv().unwrap().to_lowercase();
    assert!(head.contains("x-token: s3cret"), "{head}");
    // The project's own repository holds one, as a CI checkout's does.
    fs::remove_file(&config).unwrap();
    git(&root, &["init", "-q"]);
    let key = format!("http.{base}/.extraHeader");
    git(&root, &["config", &key, "X-Own: s3cret"]);
    let out = run(&["deps", "add", &format!("{base}/lib.git")]);
    let said = String::from_utf8_lossy(&out.stdout) + std::str::from_utf8(&out.stderr).unwrap();
    assert!(!said.contains("s3cret"), "{said}");
    let head = heads.try_recv().unwrap().to_lowercase();
    assert!(head.contains("x-own: s3cret"), "{head}");
}

/// #2186: a failed fetch says what the server answered, and a token in its
/// URL is in neither command's output nor the daemon's log and records.
#[test]
fn a_failed_fetch_tells_no_token_and_logs_none() {
    use std::io::{BufRead, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut head = std::io::BufReader::new(stream.try_clone().unwrap()).lines();
            while head.next().is_some_and(|l| l.is_ok_and(|l| !l.is_empty())) {}
            let _ = stream.write_all(
                b"HTTP/1.1 503 Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
        }
    });
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    let deps_add = |root: &Path, url: &str| {
        let out = p
            .piped(root, &["deps", "add", url])
            .env("RYUCAD_DEPS_DIR", root.with_extension("deps"))
            .output()
            .unwrap();
        let said = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(!said.contains("s3cret"), "{said}");
        (out.status.code(), said)
    };
    for root in [&p.direct, &p.daemon] {
        let host = format!("127.0.0.1:{port}");
        let (code, said) = deps_add(root, &format!("http://{host}/lib.git?token=s3cret"));
        assert_eq!(code, Some(4), "{said}");
        assert!(said.contains("the server answered HTTP 503"), "{said}");
        assert!(
            said.contains(&format!("http://{host}/lib.git?***")),
            "{said}"
        );
        // A password is refused before any fetch, and not repeated.
        let (code, said) = deps_add(root, &format!("http://me:s3cret@{host}/lib.git"));
        assert_eq!(code, Some(1), "{said}");
        assert!(said.contains("dependency_invalid"), "{said}");
    }
    // What the daemon keeps beside its socket, its log among it.
    let mut logs = 0;
    for f in fs::read_dir(&p.run).unwrap() {
        let f = f.unwrap().path();
        logs += usize::from(f.extension().is_some_and(|e| e == "log"));
        if f.is_file() {
            let bytes = fs::read(&f).unwrap();
            let text = String::from_utf8_lossy(&bytes);
            assert!(!text.contains("s3cret"), "{}: {text}", f.display());
        }
    }
    assert!(logs > 0, "the daemon has a log in {}", p.run.display());
}

/// #2687: a password in an address is refused when it is added, however it
/// is written, before anything is fetched, and is never repeated; what
/// holds none is taken (each fetch then fails here: nothing answers).
#[test]
fn an_address_with_a_password_is_refused() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    let say = |root: &Path, args: &[&str]| {
        let out = p
            .piped(root, args)
            .env("RYUCAD_DEPS_DIR", root.with_extension("deps"))
            .env("GIT_SSH_COMMAND", "no-such-ssh")
            .output()
            .unwrap();
        let said = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(!said.contains("s3cret"), "{args:?}: {said}");
        (out.status.code(), said)
    };
    let add = |root: &Path, url: &str| say(root, &["deps", "add", url]);
    for url in [
        "https://me:s3cret@git.example.invalid/lib.git",
        "https://me:s3cret@git.example.invalid:8443/lib.git",
        "https://me:s3cret%2F%40@git.example.invalid/lib.git",
        "https://me:s3cret/s3cret@git.example.invalid/lib.git",
        "https://me:s3cret s3cret@git.example.invalid/lib.git",
        "https://s3cret:@git.example.invalid/lib.git",
        "ssh://me:s3cret@git.example.invalid/lib.git",
        "me:s3cret@git.example.invalid:lib.git",
    ] {
        for root in [&p.direct, &p.daemon] {
            let (code, said) = add(root, url);
            assert_eq!(code, Some(1), "{said}");
            assert!(said.contains("dependency_invalid"), "{said}");
            assert!(said.contains("Git's stored login"), "{said}");
            let kept = fs::read_to_string(root.join("ryucad.json")).unwrap();
            assert!(!kept.contains("s3cret"), "{kept}");
        }
    }
    let port = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    for url in [
        &format!("http://me@127.0.0.1:{port}/lib.git"),
        "ssh://git@git.example.invalid:2222/lib.git",
        "git@git.example.invalid:lib.git",
    ] {
        for root in [&p.direct, &p.daemon] {
            let (code, said) = add(root, url);
            assert_eq!(code, Some(4), "{said}");
            assert!(said.contains("dependency_fetch_failed"), "{said}");
        }
    }
    // Mistyped, so read as something else: `say` holds what is echoed.
    for url in [
        "me:s3cret@git.example.invalid/path",
        "me:p/s3cret@git.example.invalid:path",
        "me:p\\s3cret@git.example.invalid:path",
        ":s3cret@git.example.invalid:path",
        "s3cret@git.example.invalid/path",
        "me@example.invalid:s3cret@git.example.invalid:path",
        "ssh://me%3As3cret@git.example.invalid/x",
        "https:/me:s3cret@git.example.invalid/x",
        "https:me:s3cret@git.example.invalid/x",
        "https:///me:s3cret@git.example.invalid/x",
        "htps://s3cret@git.example.invalid/x?token=s3cret",
        "git.example.invalid/x?token=s3cret",
    ] {
        for root in [&p.direct, &p.daemon] {
            let (code, said) = add(root, url);
            assert_ne!(code, Some(0), "{said}");
            assert!(said.contains("***"), "{said}");
        }
    }
}

/// #2687: a project already holding a credential in an address opens and
/// works; `check` warns, naming the field; and no answer, line on stderr
/// or daemon's log shows the credential.
#[test]
fn a_credential_already_in_a_project_is_warned_of_and_masked() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    let say = |root: &Path, args: &[&str]| {
        let out = p
            .piped(root, args)
            .env("RYUCAD_DEPS_DIR", root.with_extension("deps"))
            .env("GIT_SSH_COMMAND", "no-such-ssh")
            .output()
            .unwrap();
        let said = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(!said.contains("s3cret"), "{args:?}: {said}");
        (out.status.code(), said)
    };
    let (web, ssh) = ("1".repeat(32), "2".repeat(32));
    for root in [&p.direct, &p.daemon] {
        let at = root.join("ryucad.json");
        let mut m: Value = serde_json::from_slice(&fs::read(&at).unwrap()).unwrap();
        m["dependencies"] = json!({
            web.as_str(): {"name": "web", "path": "", "url": "http://s3cret-user@127.0.0.1:1/a.git"},
            ssh.as_str(): {"name": "ssh", "path": "", "url": "ssh://git:s3cret@git.example.invalid/a.git"},
        });
        fs::write(&at, serde_json::to_string_pretty(&m).unwrap()).unwrap();
        let (code, said) = say(root, &["deps", "list"]);
        assert_eq!(code, Some(0), "{said}");
        assert!(said.contains("http://***@127.0.0.1:1/a.git"), "{said}");
        assert!(
            said.contains("ssh://git:***@git.example.invalid/a.git"),
            "{said}"
        );
        let (code, said) = say(root, &["check"]);
        assert_eq!(code, Some(0), "{said}");
        for id in [&web, &ssh] {
            assert!(said.contains(&format!("/dependencies/{id}/url")), "{said}");
        }
        assert_eq!(
            said.matches("\"dependency_url_credential\"").count(),
            2,
            "{said}"
        );
        // Its progress, where a terminal or an agent asks for it, and its error.
        let (code, said) = say(root, &["deps", "fetch", "--progress"]);
        assert_eq!(code, Some(4), "{said}");
        let (code, said) = say(root, &["part", "create", "a"]);
        assert_eq!(code, Some(0), "{said}");
        let (code, said) = say(root, &["git", "textconv", "ryucad.json"]);
        assert_eq!(code, Some(0), "{said}");
        assert!(said.contains("ssh://git:***@"), "{said}");
        // The file keeps what the fetch needs.
        assert!(fs::read_to_string(&at).unwrap().contains("s3cret-user@"));
    }
    let mut logs = 0;
    for f in fs::read_dir(&p.run).unwrap() {
        let f = f.unwrap().path();
        logs += usize::from(f.extension().is_some_and(|e| e == "log"));
        if f.is_file() {
            let text = String::from_utf8_lossy(&fs::read(&f).unwrap()).into_owned();
            assert!(!text.contains("s3cret"), "{}: {text}", f.display());
        }
    }
    assert!(logs > 0, "the daemon has a log in {}", p.run.display());
}

/// #2687: while an address is in conflict, its three sides' credentials
/// are in no `git diff` and no answer, whatever form they have; nor when
/// the manifest holds Git's own conflict markers.
#[test]
fn a_conflict_over_an_address_shows_no_sides_credential() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.git(&["init", "-q", "-b", "main"]);
    p.ok(&["git", "install"]);
    // Each side's own credential: a password, a user name, and a token in
    // a query, under a name `check` knows and under one it doesn't.
    let url = |form: usize, side: &str| {
        let s = format!("s3cret-{side}");
        match form {
            0 => format!("ssh://git:{s}@h.invalid/a.git"),
            1 => format!("https://{s}@h.invalid/a.git"),
            2 => format!("https://h.invalid/a.git?token={s}"),
            3 => format!("https://h.invalid/a.git?key={s}"),
            _ => format!("git:{s}@h.invalid:a.git"),
        }
    };
    let write = |side: &str| {
        for root in [&p.direct, &p.daemon] {
            let at = root.join("ryucad.json");
            let mut m: Value = serde_json::from_slice(&fs::read(&at).unwrap()).unwrap();
            m["dependencies"] = (0..5)
                .map(|i| {
                    let d = json!({"name": format!("d{i}"), "path": "", "url": url(i, side)});
                    (format!("{i}").repeat(32), d)
                })
                .collect::<serde_json::Map<_, _>>()
                .into();
            fs::write(&at, serde_json::to_string_pretty(&m).unwrap() + "\n").unwrap();
        }
        p.git(&["add", "-A"]);
        p.git(&["commit", "-q", "-m", side]);
    };
    write("base");
    p.git(&["checkout", "-q", "-b", "theirs"]);
    write("theirs");
    p.git(&["checkout", "-q", "main"]);
    write("ours");
    for root in [&p.direct, &p.daemon] {
        let merged = ryupdm::git_env::isolated()
            .args(["-c", "user.name=Test", "-c", "user.email=t@example.com"])
            .args(["merge", "--no-edit", "theirs"])
            .current_dir(root)
            .output()
            .unwrap();
        assert_eq!(merged.status.code(), Some(1));
        let kept = fs::read_to_string(root.join("ryucad.json")).unwrap();
        for side in ["base", "ours", "theirs"] {
            assert!(
                kept.matches(&format!("s3cret-{side}")).count() >= 5,
                "{kept}"
            );
        }
        for args in [
            &["diff"][..],
            &["diff", "HEAD"],
            &["diff", "--base"],
            &["diff", "--ours"],
            &["diff", "--theirs"],
            &["log", "-p", "--all"],
        ] {
            let said = git(root, args);
            assert!(said.contains("credential hidden"), "{args:?}: {said}");
            assert!(!said.contains("s3cret"), "{args:?}: {said}");
        }
        for args in [
            &["merge", "status"][..],
            &["merge", "status", "--pretty"],
            &["check"],
            &["doctor"],
            &["diff"],
            &["deps", "list"],
            &["git", "textconv", "ryucad.json"],
        ] {
            let out = p.piped(root, args).output().unwrap();
            let said = format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            assert!(!said.contains("s3cret"), "{args:?}: {said}");
            if args[0] == "merge" {
                assert_eq!(out.status.code(), Some(0), "{said}");
                assert!(said.matches("h.invalid").count() >= 15, "{args:?}: {said}");
            }
        }
        let marked = kept.replacen('{', "{\n<<<<<<< ours", 1);
        fs::write(root.join("ryucad.json"), marked).unwrap();
        let said = git(root, &["diff"]);
        assert!(
            said.contains("credential hidden") && !said.contains("s3cret"),
            "{said}"
        );
    }
}

#[test]
fn annotations_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "p"]);
    p.ok(&[
        "feature", "add", "p", "box", "--id", "b", "--param", "x=40", "--param", "y=20", "--param",
        "z=10",
    ]);
    let body = p.ok(&["inspect", "p"])["bodies"][0].clone();
    let face = format!("p/b/{}", body["faces"][0]["name"].as_str().unwrap());
    let c = p.ok(&[
        "annotations",
        "add",
        &face,
        "--comment",
        "Move this face 5 mm",
        "--point",
        "1,2,10",
    ]);
    let comment = c["annotation"]["id"].as_str().unwrap().to_owned();
    assert_eq!(
        c["annotation"]["pins"][0]["point_m"],
        json!([0.001, 0.002, 0.01])
    );
    // Three proposals, stacked: each stands on the one before.
    let req = |y: u32| {
        json!({"method": "feature.edit", "params": {"part": "p", "id": "b", "params": {"y": y}}})
            .to_string()
    };
    let a = p.ok(&[
        "annotations",
        "propose",
        "--request",
        &req(25),
        "--comment",
        "wider",
    ]);
    let b = p.ok(&[
        "annotations",
        "propose",
        "--request",
        &req(30),
        "--pin",
        &face,
    ]);
    let r = p.ok(&["annotations", "propose", "--request", &req(35), "--rough"]);
    let (a, b, r) = (
        a["annotation"]["id"].as_str().unwrap().to_owned(),
        b["annotation"]["id"].as_str().unwrap().to_owned(),
        r["annotation"]["id"].as_str().unwrap().to_owned(),
    );
    assert_eq!(
        p.ok(&["annotations", "show", &b])["annotation"]["change"]["after"],
        json!([a])
    );
    let list = p.ok(&["annotations", "list", "--open"]);
    assert_eq!(list["annotations"].as_array().unwrap().len(), 4);
    // A proposal is a revision: diff and render it.
    let rev = format!("annotation:{a}");
    let d = p.ok(&["diff", "--from", "working", "--to", &rev, "--model"]);
    assert_eq!(d["parts"]["p"]["features"]["b"]["status"], "changed", "{d}");
    p.ok(&[
        "render",
        "p",
        "--rev",
        &rev,
        "--compare",
        "working",
        "--out",
        "a.png",
        "--size",
        "160x120",
    ]);
    // Apply the middle one: its chain first.
    let v = p.ok(&["annotations", "apply", &b]);
    assert_eq!(v["applied"], json!([a, b]));
    // One undoable change: undone, the model and both annotations are
    // back; redone, the daemon's project is the other's again.
    let (code, v) = p.run_in(&p.daemon, "", &["undo"]);
    assert_eq!(code, 0, "{v}");
    let (_, f) = p.run_in(&p.daemon, "", &["feature", "show", "p", "b"]);
    assert_eq!(f["result"]["params"]["y"]["value"], "20 mm", "{f}");
    let (_, l) = p.run_in(&p.daemon, "", &["annotations", "list", "--status", "done"]);
    assert_eq!(l["result"]["annotations"], json!([]), "{l}");
    let (code, v) = p.run_in(&p.daemon, "", &["redo"]);
    assert_eq!(code, 0, "{v}");
    // The last no longer applies once the model moves under it.
    p.ok(&["feature", "edit", "p", "b", "--param", "z=12"]);
    let e = p.fails(&["annotations", "apply", &r], "annotation_stale", 1);
    assert_eq!(e["details"]["files"][0]["path"], "parts/p/features/b.json");
    // Two agents can't both claim one.
    p.ok(&["--as", "a1", "annotations", "claim", &comment]);
    p.fails(
        &["--as", "a2", "annotations", "claim", &comment],
        "annotation_claimed",
        1,
    );
    p.ok(&[
        "--as",
        "a1",
        "annotations",
        "reply",
        &comment,
        "Moved it 5 mm.",
    ]);
    p.ok(&[
        "--as",
        "a1",
        "annotations",
        "resolve",
        &comment,
        "--note",
        "done",
    ]);
    p.ok(&["annotations", "reopen", &comment]);
    p.fails(&["annotations", "reject", &r], "usage", 2);
    p.ok(&[
        "annotations",
        "reject",
        &r,
        "--reason",
        "Stale: I made the edit myself",
    ]);
    let shown = p.ok(&["annotations", "show", &comment]);
    assert_eq!(shown["annotation"]["replies"].as_object().unwrap().len(), 2);
    assert_eq!(
        p.ok(&["annotations", "list", "--status", "rejected"])["annotations"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn redlines_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "p"]);
    p.ok(&[
        "feature", "add", "p", "box", "--id", "b", "--param", "x=40", "--param", "y=20", "--param",
        "z=5",
    ]);
    p.ok(&[
        "feature",
        "add",
        "p",
        "cylinder",
        "--id",
        "boss",
        "--param",
        "radius=4",
        "--param",
        "height=6",
        "--origin",
        "30,10,5",
        "--operation",
        "join",
        "--target",
        "b",
    ]);
    p.ok(&[
        "view",
        "save",
        "p",
        "corner",
        "--eye",
        "120,-100,90",
        "--target",
        "20,10,2.5",
        "--up",
        "0,0,1",
        "--ortho",
        "60 mm",
    ]);
    // By shorthand: an arrow from the boss's top towards the slab, and a note.
    let a = p.ok(&[
        "annotations",
        "add",
        "--comment",
        "move the boss here",
        "--model",
        "p",
        "--of",
        "corner",
        "--arrow",
        "7,4:-14,5",
        "--text",
        "15,15=2 mm",
    ]);
    let id = a["annotation"]["id"].as_str().unwrap().to_owned();
    assert_eq!(
        a["annotation"]["marks"]["kinds"],
        serde_json::json!(["arrow", "text"])
    );
    assert_eq!(a["marks"][0]["kind"], "arrow");
    // By JSON, from a file, with a touch of its own.
    let body = p.ok(&["inspect", "p"])["bodies"][0].clone();
    let face = format!("p/b/{}", body["faces"][0]["name"].as_str().unwrap());
    let marks = serde_json::json!({"part": "p", "list": [
        {"kind": "rectangle", "in": "view", "xy_m": [[-0.01, -0.01], [0.01, 0.01]]},
        {"kind": "line", "in": "view", "xy_m": [[0, 0], [0.005, 0]], "touches": [{"at": "end", "ref": face}]}]});
    p.write("marks.json", &marks.to_string());
    let b = p.ok(&[
        "annotations",
        "add",
        "--comment",
        "these",
        "--marks",
        "@marks.json",
        "--of",
        "corner",
    ]);
    let id2 = b["annotation"]["id"].as_str().unwrap().to_owned();
    assert_eq!(b["marks"][1]["touches"][0]["ref"], face.as_str());
    // Shown in words.
    let s = p.ok(&["annotations", "show", &id]);
    assert_eq!(s["marks"][0]["touches"][0]["at"], "tail");
    assert_eq!(s["marks"][1]["text"], "2 mm");
    assert!(
        s["marks"][0]["length"]["value"]
            .as_str()
            .unwrap()
            .ends_with(" mm")
    );
    // Rendered: the files are the same both ways.
    p.ok(&[
        "render",
        "--annotation",
        &id,
        "--out",
        "a.png",
        "--size",
        "400x300",
    ]);
    assert_eq!(
        fs::read(p.direct.join("a.png")).unwrap(),
        fs::read(p.daemon.join("a.png")).unwrap()
    );
    p.fails(
        &[
            "render",
            "--annotation",
            &id,
            "--eye",
            "1,1,1",
            "--out",
            "b.png",
        ],
        "usage",
        2,
    );
    // Edited, then taken away.
    let e = p.ok(&[
        "annotations",
        "edit",
        &id2,
        "--model",
        "p",
        "--line",
        "0,0:5,5",
    ]);
    assert_eq!(e["annotation"]["marks"]["count"], 1);
    let e = p.ok(&["annotations", "edit", &id2, "--no-marks"]);
    assert!(e["annotation"].get("marks").is_none());
    let file: serde_json::Value = serde_json::from_slice(
        &fs::read(p.direct.join(format!("annotations/{id2}.json"))).unwrap(),
    )
    .unwrap();
    assert_eq!(file["format"], 1, "no marks: format 1 again");
    // Outdated once what a touch names is gone, then resolved.
    p.ok(&["feature", "delete", "p", "boss"]);
    let l = p.ok(&["annotations", "list"]);
    let ours = l["annotations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == id.as_str())
        .unwrap()
        .clone();
    assert_eq!(ours["outdated"], true);
    assert_eq!(ours["outdated_marks"][0]["at"], "tail");
    p.ok(&["annotations", "resolve", &id, "--note", "moved"]);
    p.ok(&[
        "render",
        "--annotation",
        &id,
        "--out",
        "c.png",
        "--size",
        "400x300",
    ]);
    assert_ne!(
        fs::read(p.direct.join("a.png")).unwrap(),
        fs::read(p.direct.join("c.png")).unwrap(),
        "resolved: its marks fade"
    );
    // A shorthand that doesn't read.
    p.fails(
        &[
            "annotations",
            "add",
            "--comment",
            "x",
            "--model",
            "p",
            "--of",
            "corner",
            "--arrow",
            "1,2",
        ],
        "invalid_param",
        1,
    );
}

#[test]
fn modes_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    // Through the daemon an agent's mode is set and shown; in process
    // there is no live session to hold it.
    let (code, v) = p.run_in(&p.daemon, "", &["mode", "annotate"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["result"]["mode"], "annotate");
    let (code, v) = p.run_in(&p.direct, "", &["mode", "annotate"]);
    assert_eq!(code, 1, "{v}");
    assert_eq!(v["error"]["code"], "no_live_session");
    // An agent's mode refuses nothing.
    let (code, v) = p.run_in(&p.daemon, "", &["mode", "view"]);
    assert_eq!(code, 0, "{v}");
    let (code, v) = p.run_in(&p.daemon, "", &["part", "create", "q"]);
    assert_eq!(code, 0, "{v}");
}

#[test]
fn blend_edits_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "box"]);
    p.ok(&[
        "feature", "add", "box", "box", "--id", "base", "--param", "x=40", "--param", "y=30",
        "--param", "z=20",
    ]);
    let base = p.ok(&["inspect", "box", "base"])["bodies"][0].clone();
    let every: Vec<String> = base["edges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| format!("box/base/{}", e["name"].as_str().unwrap()))
        .collect();
    let mut args = vec![
        "feature", "add", "box", "fillet", "--id", "round", "--radius", "3",
    ];
    for e in &every {
        args.extend(["--edge", e.as_str()]);
    }
    p.ok(&args);
    // What a delete would take, then the delete.
    let listed = p.ok(&["blends", "box", "--below", "3.5mm"]);
    assert_eq!(listed["blends"].as_array().unwrap().len(), 12, "{listed}");
    let r = p.ok(&[
        "feature",
        "add",
        "box",
        "delete_blend",
        "--id",
        "flat",
        "--below",
        "3.5mm",
    ]);
    assert_eq!(r["feature"]["below"]["value"], "3.5 mm", "{r}");
    // Partial, and back (plan 23.D): written as partial: true at format
    // 27, then taken away, at format 20 again.
    p.ok(&["feature", "edit", "box", "flat", "--partial"]);
    let flat = p.daemon.join("parts/box/features/flat.json");
    let text = fs::read_to_string(&flat).unwrap();
    assert!(
        text.contains("\"partial\": true") && text.contains("\"format\": 27"),
        "{text}"
    );
    p.ok(&["feature", "edit", "box", "flat", "--partial", "false"]);
    let text = fs::read_to_string(&flat).unwrap();
    assert!(
        !text.contains("partial") && text.contains("\"format\": 20"),
        "{text}"
    );
    // The daemon logged both: undo makes it partial again, redo takes it
    // away again.
    let (code, v) = p.run_in(&p.daemon, "", &["undo"]);
    assert_eq!(code, 0, "{v}");
    let text = fs::read_to_string(&flat).unwrap();
    assert!(text.contains("\"partial\": true"), "{text}");
    let (code, v) = p.run_in(&p.daemon, "", &["redo"]);
    assert_eq!(code, 0, "{v}");
    let text = fs::read_to_string(&flat).unwrap();
    assert!(!text.contains("partial"), "{text}");
    // A resize of one fillet, by its flags; then made a chamfer.
    let face = listed["blends"][0]["faces"][0].as_str().unwrap().to_owned();
    p.ok(&["feature", "edit", "box", "flat", "--below", "1mm"]);
    let r = p.ok(&[
        "feature",
        "add",
        "box",
        "resize_blend",
        "--id",
        "bigger",
        "--radius",
        "4mm",
        "--face",
        &face,
    ]);
    assert_eq!(r["feature"]["groups"][0]["radius"]["value"], "4 mm", "{r}");
    p.ok_failing(
        &[
            "feature", "edit", "box", "bigger", "--form", "equal", "--d", "2mm",
        ],
        "box",
        "bigger",
        "can't be made again",
    );
    let shown = p.ok(&["feature", "show", "box", "bigger"]);
    assert_eq!(shown["groups"][0]["form"], "equal", "{shown}");
    assert!(shown["groups"][0].get("radius").is_none(), "{shown}");
    // A bad tolerance is the protocol's invalid_param.
    p.fails(
        &["feature", "edit", "box", "flat", "--tolerance", "1mm"],
        "invalid_param",
        1,
    );
    // The daemon logged both: undo takes the resize's file away, redo puts
    // it back.
    let bigger = p.daemon.join("parts/box/features/bigger.json");
    assert!(bigger.exists());
    for _ in 0..2 {
        let (code, v) = p.run_in(&p.daemon, "", &["undo"]);
        assert_eq!(code, 0, "{v}");
    }
    assert!(!bigger.exists());
    let (code, v) = p.run_in(&p.daemon, "", &["redo"]);
    assert_eq!(code, 0, "{v}");
    assert!(bigger.exists());
}

#[test]
fn colours_in_and_out_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../ryustep/tests/data/styles");
    let beside = p.direct.parent().unwrap();
    fs::copy(data.join("painted_assembly.stp"), beside.join("rack.stp")).unwrap();
    let made = p.ok(&["import", "--solid", "../rack.stp"]);
    let rack = made["parts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["kind"] == "assembly")
        .and_then(|x| x["part"].as_str())
        .unwrap()
        .to_owned();
    // In: the file's styles are interpreted, and drawn.
    let appearance = made["transfer"]["categories"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["category"] == "appearance")
        .cloned()
        .unwrap();
    assert!(
        appearance["interpreted"]["count"].as_u64().unwrap() > 0,
        "{appearance}"
    );
    let colours = |p: &Pair| -> Vec<String> {
        let v = p.ok(&["appearance", &rack]);
        let mut c: Vec<String> = v["solids"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x["colour"].as_str().unwrap_or("").to_owned())
            .collect();
        c.sort();
        c
    };
    assert_eq!(colours(&p), ["#0000ff", "#00ff00", "#ff0000"]);
    // The assembly's file colours off, and on again.
    p.ok(&["colour", &rack, "--no-file-styles"]);
    assert_eq!(colours(&p), ["#0000ff", "#ff0000", "#ff0000"]);
    p.ok(&["colour", &rack, "--file-styles"]);
    assert_eq!(colours(&p), ["#0000ff", "#00ff00", "#ff0000"]);
    // Out: the export carries them; --no-appearance leaves them out.
    let export = |out: &str, extra: &[&str]| {
        let mut args = vec![
            "export",
            rack.as_str(),
            "--out",
            out,
            "--time-stamp",
            "2026-11-11T00:00:00",
        ];
        args.extend(extra);
        let (code, v) = p.both_from("", &args);
        assert_eq!((code, &v["ok"]), (0, &Value::Bool(true)), "{v}");
        v
    };
    export("../out.step", &[]);
    let written = fs::read_to_string(beside.join("out.step")).unwrap();
    // The rack's green block, one usage deep: a style by context.
    assert!(written.contains("PRESENTATION_STYLE_BY_CONTEXT"));
    assert!(written.contains("SURFACE_STYLE_TRANSPARENT"));
    let v = export("../plain.step", &["--no-appearance"]);
    assert!(
        !fs::read_to_string(beside.join("plain.step"))
            .unwrap()
            .contains("STYLED_ITEM")
    );
    assert!(
        v["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|w| w.as_str())
            .any(|w| w.starts_with("export_metadata_omitted"))
    );
}

#[test]
fn inserts_and_deletes_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    // One ID for both projects, so the two ways write the same records.
    p.write(
        "ryucad.json",
        "{\n  \"default_unit\": \"mm\",\n  \"format\": 2,\n  \"kind\": \"ryucad.project\",\n  \"project\": \"0123456789abcdef0123456789abcdef\"\n}\n",
    );
    p.ok(&["part", "create", "pcb"]);
    p.ok(&[
        "feature", "add", "pcb", "box", "--id", "board", "--param", "x=40", "--param", "y=30",
        "--param", "z=1.6",
    ]);
    p.ok(&["props", "set", "pcb", "number=100-0001"]);
    p.git(&["init", "-q", "-b", "main"]);
    p.git(&["add", "."]);
    p.git(&["commit", "-q", "-m", "start"]);
    p.ok(&["release", "propose", "pcb"]);
    p.git(&["add", "."]);
    p.git(&["commit", "-q", "-m", "pcb A"]);
    p.ok(&["part", "create", "enclosure"]);
    p.ok(&[
        "feature",
        "add",
        "enclosure",
        "box",
        "--id",
        "shell",
        "--param",
        "x=44",
        "--param",
        "y=34",
        "--param",
        "z=10",
        "--origin",
        "-2,-2,-2",
    ]);
    let v = p.ok(&[
        "feature",
        "add",
        "enclosure",
        "insert",
        "--id",
        "board",
        "--of",
        "pcb",
        "--origin",
        "0,0,1",
    ]);
    assert_eq!(v["feature"]["rev"], json!({"label": "A"}), "{v}");
    assert_eq!(v["took"]["why"], "newest_official_label");
    let i = p.ok(&["inspect", "enclosure", "board"]);
    assert_eq!(i["insert"]["count"], 1, "{i}");
    // A newer release: check warns, update moves the pin.
    p.ok(&["feature", "edit", "pcb", "board", "--param", "x=50"]);
    p.git(&["add", "."]);
    p.git(&["commit", "-q", "-m", "wider"]);
    p.ok(&["release", "propose", "pcb"]);
    p.git(&["add", "."]);
    p.git(&["commit", "-q", "-m", "pcb B"]);
    let (_, c) = p.both_from("", &["check", "enclosure"]);
    assert!(c.to_string().contains("insert_behind"), "{c}");
    let d = p.ok(&["insert", "update", "enclosure", "board", "--dry-run"]);
    assert_eq!(d["solids"]["changed"], json!(["board/board"]), "{d}");
    p.ok(&["insert", "update", "enclosure", "board"]);
    // The daemon logged it: undo puts A back, and the update moves it again.
    let (code, v) = p.run_in(&p.daemon, "", &["undo"]);
    assert_eq!(code, 0, "{v}");
    let (code, v) = p.run_in(&p.daemon, "", &["insert", "update", "enclosure", "board"]);
    assert_eq!(
        (code, &v["result"]["to"]),
        (0, &json!({"label": "B"})),
        "{v}"
    );
    p.ok(&[
        "feature",
        "add",
        "enclosure",
        "delete_body",
        "--id",
        "drop-board",
        "--solid",
        "board",
    ]);
    let model = p.ok(&["inspect", "enclosure"]);
    assert_eq!(model["bodies"].as_array().unwrap().len(), 1, "{model}");
    let e = p.fails(
        &[
            "feature",
            "add",
            "enclosure",
            "box",
            "--operation",
            "join",
            "--target",
            "board/board",
            "--param",
            "x=1",
            "--param",
            "y=1",
            "--param",
            "z=1",
        ],
        "body_deleted",
        1,
    );
    assert_eq!(e["details"]["by"], "drop-board");
    // Textconv names the pin.
    let out = Command::cargo_bin("ryucad")
        .unwrap()
        .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
        .current_dir(&p.direct)
        .args(["git", "textconv", "parts/enclosure/features/board.json"])
        .env("RYUCAD_NO_DAEMON", "1")
        .output()
        .unwrap();
    let t = String::from_utf8(out.stdout).unwrap();
    assert!(t.contains("insert = pcb @ label B"), "{t}");
}

#[test]
fn properties_in_and_out_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    // Both projects get one ID, so the two ways answer alike.
    let id = "0123456789abcdef0123456789abcdef";
    p.write(
        "ryucad.json",
        &format!(
            "{{\n  \"default_unit\": \"mm\",\n  \"format\": 2,\n  \"kind\": \"ryucad.project\",\n  \"project\": \"{id}\"\n}}\n"
        ),
    );
    p.ok(&["pdm", "init"]);
    p.ok(&[
        "pdm",
        "configure",
        "--property",
        r#"supplier={"type":"string"}"#,
        "--property",
        r#"wall_thickness={"type":"quantity","dim":"length"}"#,
    ]);
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../ryustep/tests/data/properties");
    let beside = p.direct.parent().unwrap();
    fs::copy(data.join("vendor.stp"), beside.join("vendor.stp")).unwrap();
    // In: declared attributes become properties, the material too; the
    // library is left alone and the command to add it is given.
    let (code, envelope) = p.both_from("", &["import", "--solid", "../vendor.stp"]);
    assert_eq!(
        (code, &envelope["ok"]),
        (0, &Value::Bool(true)),
        "{envelope}"
    );
    let made = &envelope["result"];
    let part = made["parts"][0]["part"].as_str().unwrap().to_owned();
    let warned: Vec<&str> = envelope["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|w| w.as_str())
        .collect();
    assert!(
        warned
            .iter()
            .any(|w| w.starts_with("import_material_unknown:")
                && w.contains("ryucad materials set 6061-T6")),
        "{warned:?}"
    );
    let shown = p.ok(&["props", "show", &part]);
    let value = |name: &str| {
        shown["properties"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["name"] == name)
            .and_then(|x| x.get("value").cloned())
    };
    assert_eq!(value("supplier"), Some(json!("ACME Metals")));
    assert_eq!(value("wall_thickness"), Some(json!("2.5 mm")));
    assert_eq!(value("material"), Some(json!("6061-T6")));
    let file: Vec<&str> = shown["file"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["name"].as_str().unwrap())
        .collect();
    assert!(file.contains(&"Batch Size"), "{file:?}");
    // The command the warning gave works.
    p.ok(&["materials", "set", "6061-T6", "--density", "2700 kg/m^3"]);
    // Out: the export carries them; --no-properties leaves them out.
    let export = |out: &str, extra: &[&str]| {
        let mut args = vec![
            "export",
            part.as_str(),
            "--out",
            out,
            "--time-stamp",
            "2026-11-11T00:00:00",
        ];
        args.extend(extra);
        let (code, v) = p.both_from("", &args);
        assert_eq!((code, &v["ok"]), (0, &Value::Bool(true)), "{v}");
        v
    };
    export("../out.step", &[]);
    let written = fs::read_to_string(beside.join("out.step")).unwrap();
    assert!(written.contains("MATERIAL_DESIGNATION('6061-T6'"));
    assert!(written.contains("'user defined attributes'"));
    let v = export("../plain.step", &["--no-properties"]);
    let plain = fs::read_to_string(beside.join("plain.step")).unwrap();
    assert!(!plain.contains("MATERIAL_DESIGNATION") && !plain.contains("user defined attributes"));
    assert!(
        v["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|w| w.as_str())
            .any(|w| w.starts_with("export_metadata_omitted"))
    );
}

#[test]
fn a_sweep_from_the_cli_three_ways() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    let (top, foot) = plate_and_bolt(&p);
    p.ok(&[
        "feature",
        "add",
        "frame",
        "mate",
        "--id",
        "m1",
        "--form",
        "revolute",
        "--a",
        &top,
        "--a-offset",
        r#"{"origin": ["20 mm", "10 mm", "0 mm"]}"#,
        "--b",
        &foot,
        "--b-offset",
        r#"{"flip": true}"#,
    ]);
    let short = p.ok(&[
        "assembly",
        "sweep",
        "frame",
        "--mate",
        "m1",
        "--from",
        "-3deg",
        "--to",
        "3deg",
        "--steps",
        "7",
        "--interference",
    ]);
    assert_eq!(short["steps"].as_array().unwrap().len(), 7, "{short}");
    assert_eq!(short["first_collision"], serde_json::Value::Null, "{short}");
    let inline = p.ok(&[
        "assembly",
        "sweep",
        "frame",
        "--drives",
        r#"[{"mate": "m1", "angle": {"from": "-3 deg", "to": "3 deg"}}]"#,
        "--steps",
        "7",
        "--interference",
    ]);
    assert_eq!(inline["steps"], short["steps"]);
    p.ok(&[
        "motion",
        "save",
        "frame",
        "turn",
        "--drives",
        r#"[{"mate": "m1", "angle": {"from": "-3 deg", "to": "3 deg"}}]"#,
        "--steps",
        "7",
    ]);
    let saved = p.ok(&[
        "assembly",
        "sweep",
        "frame",
        "turn",
        "--interference",
        "--poses",
    ]);
    assert_eq!(saved["motion"], "turn");
    assert!(saved["steps"][3]["poses"]["pin"].is_object(), "{saved}");
    p.fails(
        &["assembly", "sweep", "frame", "gone"],
        "motion_not_found",
        1,
    );
}

#[test]
fn sweep_clearance_leaves_out_mated_pairs_from_the_cli_both_ways() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    let (top, foot) = plate_and_bolt(&p);
    p.ok(&[
        "feature",
        "add",
        "frame",
        "mate",
        "--id",
        "m1",
        "--form",
        "revolute",
        "--a",
        &top,
        "--a-offset",
        r#"{"origin": ["20 mm", "10 mm", "0 mm"]}"#,
        "--b",
        &foot,
        "--b-offset",
        r#"{"flip": true}"#,
    ]);
    let sweep = |extra: &[&str]| {
        let mut args = vec![
            "assembly",
            "sweep",
            "frame",
            "--mate",
            "m1",
            "--from",
            "0deg",
            "--to",
            "90deg",
            "--steps",
            "3",
            "--clearance",
            "--below",
            "10",
        ];
        args.extend_from_slice(extra);
        p.ok(&args)
    };
    let pair = |v: &serde_json::Value| -> std::collections::BTreeSet<String> {
        v.as_array()
            .into_iter()
            .flatten()
            .map(|x| x.as_str().unwrap().to_owned())
            .collect()
    };
    let rested: std::collections::BTreeSet<String> = ["frame/base/slab", "frame/pin/shank"]
        .into_iter()
        .map(str::to_owned)
        .collect();
    let gone = |st: &serde_json::Value| {
        st["clearance"].is_null() && st["contacts"] == serde_json::json!([])
    };
    // The bolt standing on the plate is the revolute's pair: left out.
    let v = sweep(&[]);
    for st in v["steps"].as_array().unwrap() {
        assert!(gone(st), "{st}");
        assert!(st["reach"]["m"].is_number(), "{st}");
    }
    assert_eq!(v["min_clearance"], serde_json::Value::Null, "{v}");
    // --mated puts it back, at 0.
    let m = sweep(&["--mated"]);
    for st in m["steps"].as_array().unwrap() {
        let back = st["contacts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| pair(c) == rested)
            || (pair(&st["clearance"]["pair"]) == rested
                && st["clearance"]["distance"]["m"].as_f64().unwrap() < 1e-9);
        assert!(back, "{st}");
    }
    // --exclude pin drops it even with --mated.
    let e = sweep(&["--mated", "--exclude", "pin"]);
    assert!(e["steps"].as_array().unwrap().iter().all(gone), "{e}");
    p.fails(
        &[
            "assembly",
            "sweep",
            "frame",
            "--mate",
            "m1",
            "--from",
            "0deg",
            "--to",
            "90deg",
            "--clearance",
            "--exclude",
            "nope",
        ],
        "not_found",
        1,
    );
    // The standalone command takes --exclude too.
    let c = p.ok(&["clearance", "frame", "--exclude", "pin"]);
    assert_eq!(c["clearances"], serde_json::json!([]), "{c}");
}

#[test]
fn a_motion_against_a_stop_from_the_cli_both_ways_with_undo() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    let (top, foot) = plate_and_bolt(&p);
    p.ok(&[
        "feature",
        "add",
        "frame",
        "mate",
        "--id",
        "m1",
        "--form",
        "revolute",
        "--a",
        &top,
        "--a-offset",
        r#"{"origin": ["20 mm", "10 mm", "0 mm"]}"#,
        "--b",
        &foot,
        "--b-offset",
        r#"{"flip": true}"#,
    ]);
    p.ok(&[
        "feature",
        "edit",
        "frame",
        "m1",
        "--angle-min",
        "-6deg",
        "--angle-max",
        "6deg",
    ]);
    let saved = p.ok(&[
        "motion",
        "save",
        "frame",
        "swing",
        "--drives",
        r#"[{"mate": "m1", "angle": {"from": "0 deg", "to": "10 deg"}}]"#,
        "--steps",
        "11",
    ]);
    assert_eq!(saved["warnings"][0]["code"], "motion_past_limit", "{saved}");
    // A sweep lifts its `motion_past_limit` warning into the envelope.
    let (code, env) = p.both_from("", &["assembly", "sweep", "frame", "swing"]);
    assert_eq!(code, 0, "{env}");
    assert!(
        env["warnings"][0]
            .as_str()
            .is_some_and(|w| w.contains("past its max stop")),
        "{env}"
    );
    let swept = env["result"].clone();
    assert_eq!(swept["first_blocked"]["index"], 7, "{swept}");
    assert_eq!(swept["first_blocked"]["limit"]["at"], "max");
    let deg = swept["first_blocked"]["stop"]["values"]["m1"]["angle_deg"]
        .as_f64()
        .unwrap();
    assert!(deg > 6.0 && deg < 6.01, "{deg}");
    let report = p.ok(&["check", "frame"]);
    assert_eq!(report["passed"], true, "{report}");
    let codes: Vec<&str> = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|f| f["code"].as_str())
        .collect();
    assert!(
        codes.contains(&"motion_blocked") && codes.contains(&"motion_past_limit"),
        "{codes:?}"
    );
    // Deleted both ways; undone in the daemon, the file comes back there.
    p.ok(&["motion", "delete", "frame", "swing"]);
    let (code, v) = p.run_in(&p.daemon, "", &["undo"]);
    assert_eq!(code, 0, "{v}");
    assert!(p.daemon.join("parts/frame/motions/swing.json").exists());
    assert!(!p.direct.join("parts/frame/motions/swing.json").exists());
    let (code, v) = p.run_in(&p.daemon, "", &["motion", "list", "frame"]);
    assert_eq!(code, 0, "{v}");
}

/// Design 525: plain `check` leaves interference out and notes where it
/// went; `check --interference` reports it, with no note.
#[test]
fn check_runs_interference_only_when_asked() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "bolt"]);
    p.ok(&[
        "feature",
        "add",
        "bolt",
        "cylinder",
        "--id",
        "shank",
        "--param",
        "radius=3",
        "--param",
        "height=20",
    ]);
    p.ok(&["part", "create", "frame", "--assembly"]);
    p.ok(&[
        "feature", "add", "frame", "instance", "--id", "b1", "--of", "bolt", "--fixed",
    ]);
    // 4 mm from the first: the two shanks, 3 mm in radius, overlap.
    p.ok(&[
        "feature", "add", "frame", "instance", "--id", "b2", "--of", "bolt", "--origin", "4,0,0",
    ]);
    let codes = |v: &Value| -> Vec<String> {
        v["findings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["code"].as_str().unwrap().to_owned())
            .collect()
    };
    let plain = p.ok(&["check"]);
    assert_eq!(plain["passed"], true, "{plain}");
    let found = codes(&plain);
    assert!(!found.iter().any(|c| c == "instances_interfere"), "{plain}");
    let note = plain["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["code"] == "interference_not_checked")
        .unwrap_or_else(|| panic!("{plain}"));
    assert_eq!(
        (
            &note["part"],
            &note["severity"],
            &note["details"]["command"]
        ),
        (
            &json!("frame"),
            &json!("info"),
            &json!("ryucad interference frame")
        )
    );
    let asked = p.ok(&["check", "--interference"]);
    assert_eq!(asked["passed"], true, "{asked}");
    assert!(
        !codes(&asked)
            .iter()
            .any(|c| c == "interference_not_checked"),
        "{asked}"
    );
    let pair = asked["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["code"] == "instances_interfere")
        .unwrap_or_else(|| panic!("{asked}"));
    assert_eq!(
        (&pair["a"], &pair["b"]),
        (&json!("frame/b1/shank"), &json!("frame/b2/shank"))
    );
}

#[test]
fn hole_geometry_flags() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "p"]);
    p.ok(&[
        "feature", "add", "p", "box", "--id", "b", "--param", "x=20", "--param", "y=10", "--param",
        "z=5",
    ]);
    p.ok(&[
        "feature", "add", "p", "sketch", "--id", "s", "--origin", "0,0,5",
    ]);
    let ops = r#"[
        {"op": "add", "type": "point", "at": [5, 5]},
        {"op": "add", "type": "fix", "a": "p1"}
    ]"#;
    p.ok(&["sketch", "edit", "p", "s", ops]);
    let v = p.ok(&[
        "feature",
        "add",
        "p",
        "hole",
        "--id",
        "h",
        "--sketch",
        "s",
        "--point",
        "p1",
        "--diameter",
        "2",
        "--form",
        "counterdrill",
        "--counterdrill-diameter",
        "4",
        "--counterdrill-depth",
        "1",
        "--near-diameter",
        "5",
        "--depth",
        "through_next",
        "--far-counterbore-diameter",
        "3",
        "--far-counterbore-depth",
        "0.5",
    ]);
    // add and edit answer with the hole's report.
    assert_eq!(
        v["feature"]["spec"],
        "DIA 2 THRU NEXT, CDRILL 4 1 DEEP, NEAR 5, FAR CBORE 3 0.5 DEEP"
    );
    let v = p.ok(&[
        "feature", "edit", "p", "h", "--depth", "tip:3", "--bottom", "118", "--no-far",
    ]);
    assert_eq!(v["feature"]["depth"]["tip"]["value"], "3 mm");
    assert!(v["feature"].get("far").is_none());
    p.ok(&[
        "feature", "edit", "p", "h", "--depth", "2", "--bottom", "ball",
    ]);
    // show gives the file's own fields.
    let v = p.ok(&["feature", "show", "p", "h"]);
    assert_eq!(v["bottom"], "ball");
    // Both far kinds at once is usage.
    p.fails(
        &[
            "feature",
            "edit",
            "p",
            "h",
            "--far-countersink-diameter",
            "3",
            "--far-counterbore-diameter",
            "3",
        ],
        "usage",
        2,
    );
}

#[test]
fn standards_list_external_classes() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    let m10 = p.ok(&["standards", "threads", "iso_metric", "M10"]);
    let classes = m10["classes"].as_array().unwrap();
    let g6 = classes.iter().find(|c| c["class"] == "6g").unwrap();
    assert_eq!(g6["side"], "external");
    assert_eq!(
        g6["major"],
        json!([
            {"value": "9.732 mm", "source": "formula: ISO 965-1"},
            {"value": "9.968 mm", "source": "formula: ISO 965-1"}
        ])
    );
    let h6 = classes.iter().find(|c| c["class"] == "6H").unwrap();
    assert_eq!(h6["side"], "internal");
    // Unified lists its internal classes only.
    let q = p.ok(&["standards", "threads", "unc", "1/4"]);
    assert!(
        q["classes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["side"] == "internal")
    );
}

#[test]
fn cosmetic_threads_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "p"]);
    p.ok(&[
        "feature",
        "add",
        "p",
        "cylinder",
        "--id",
        "shaft",
        "--param",
        "radius=4.95",
        "--param",
        "height=20",
    ]);
    let shown = p.ok(&["inspect", "p", "shaft"]);
    // The shaft's side, its cylinder, by name.
    let faces = shown["bodies"][0]["faces"].as_array().unwrap();
    let side = faces
        .iter()
        .find(|f| f["surface"]["type"] == "cylinder")
        .unwrap_or_else(|| panic!("{shown}"));
    let side = format!("p/shaft/{}", side["name"].as_str().unwrap());
    let v = p.ok(&[
        "feature",
        "add",
        "p",
        "cosmetic_thread",
        "--id",
        "t",
        "--face",
        &side,
        "--thread",
        "iso_metric:M10",
        "--class",
        "6g",
    ]);
    assert_eq!(v["feature"]["thread"]["class"], "6g");
    assert_eq!(v["feature"]["faces"], serde_json::json!([side]));
    let types = p.ok(&["feature", "types", "cosmetic_thread"]);
    assert!(types.to_string().contains("thread_depth"), "{types}");
}

#[test]
fn holes_check_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "p"]);
    p.ok(&[
        "feature", "add", "p", "box", "--id", "b", "--param", "x=20", "--param", "y=10", "--param",
        "z=5",
    ]);
    p.ok(&[
        "feature", "add", "p", "sketch", "--id", "s", "--origin", "0,0,5",
    ]);
    let ops = r#"[{"op": "add", "type": "point", "at": [10, 5]},
                  {"op": "add", "type": "fix", "a": "p1"}]"#;
    p.ok(&["sketch", "edit", "p", "s", ops]);
    p.ok(&[
        "feature",
        "add",
        "p",
        "hole",
        "--id",
        "h",
        "--sketch",
        "s",
        "--diameter",
        "2",
        "--depth",
        "through_all",
    ]);
    let v = p.ok(&["holes", "p", "--check"]);
    assert_eq!(v["passed"], true, "{v}");
    assert_eq!(v["checked"], 1);
    // The options only with --check.
    p.fails(&["holes", "p", "--edge-factor", "2"], "usage", 2);
}

#[test]
fn mfg_check_and_profiles_from_the_cli_both_ways() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "p"]);
    p.ok(&[
        "feature", "add", "p", "box", "--id", "b", "--param", "x=20", "--param", "y=10", "--param",
        "z=5",
    ]);
    let v = p.ok(&["mfg", "check", "p"]);
    assert_eq!(v["findings"][0]["code"], "mfg_intent_missing");
    let v = p.ok(&[
        "mfg",
        "check",
        "p",
        "--process",
        "cnc",
        "--profile",
        "jlccnc",
    ]);
    assert_eq!(v["verdict"], "clear", "{v}");
    assert_eq!(p.ok(&["mfg", "check"])["unstated"]["count"], 1);
    p.fails(&["mfg", "check", "--process", "cnc"], "usage", 2);
    p.fails(
        &["mfg", "check", "p", "--profile", "acme"],
        "invalid_param",
        1,
    );
    let v = p.ok(&["mfg", "profiles", "jlccnc"]);
    assert_eq!(v["file"]["name"], "jlccnc");
}

#[test]
fn following_instance_patterns_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "lid"]);
    p.ok(&[
        "feature", "add", "lid", "box", "--id", "plate", "--param", "x=60", "--param", "y=40",
        "--param", "z=5", "--origin", "0,0,-5",
    ]);
    p.ok(&[
        "feature", "add", "lid", "sketch", "--id", "layout", "--plane", "xy",
    ]);
    p.ok(&[
        "sketch",
        "edit",
        "lid",
        "layout",
        r#"[{"op": "add", "id": "p1", "type": "point", "at": [5, 5]},
        {"op": "add", "id": "p3", "type": "point", "at": [25, 5]},
        {"op": "add", "id": "p4", "type": "point", "at": [45, 5]}]"#,
    ]);
    p.ok(&["part", "create", "screw"]);
    p.ok(&[
        "feature", "add", "screw", "cylinder", "--id", "shank", "--param", "radius=1", "--param",
        "height=6",
    ]);
    p.ok(&["part", "create", "pack", "--assembly"]);
    p.ok(&[
        "feature", "add", "pack", "instance", "--id", "lid", "--of", "lid",
    ]);
    p.ok(&[
        "feature", "add", "pack", "instance", "--id", "screw-0", "--of", "screw", "--origin",
        "25,5,0",
    ]);
    let v = p.ok(&[
        "feature",
        "add",
        "pack",
        "instance_pattern",
        "--id",
        "screws",
        "--instance",
        "screw-0",
        "--form",
        "points",
        "--on",
        "pack/lid/layout",
        "--from",
        "p3",
        "--point",
        "p1",
        "--point",
        "p3",
        "--point",
        "p4",
    ]);
    assert_eq!(v["feature"]["on"]["text"], "pack/lid/layout");
    let r = p.ok(&["rebuild", "pack"]);
    let f = r["parts"][0]["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["id"] == "screws")
        .unwrap();
    let keys: Vec<&str> = f["copies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["copy"].as_str().unwrap())
        .collect();
    assert_eq!(keys, ["screws:p1", "screws:p4"]);
    assert_eq!(f["driver"], "lid/layout");
}

/// `ryucad part ensure` (plan 31.C), both ways: created, then unchanged;
/// a feature left out is deleted; a missing id is refused with its
/// pointer; `batch --prune` deletes what no ensure named; through the
/// daemon one `undo` takes the prune back.
#[test]
fn ensure_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.write(
        "plate.json",
        r#"{"params": {"w": "40 mm"}, "features": [
        {"id": "slab", "type": "box", "params": {"x": "w", "y": 20, "z": 5}},
        {"id": "knob", "type": "sphere", "params": {"radius": 2}}]}"#,
    );
    let v = p.ok(&["part", "ensure", "plate", "--from", "plate.json"]);
    assert_eq!(
        (v["status"].clone(), v["params"].clone()),
        (json!("created"), json!("created")),
        "{v}"
    );
    assert_eq!(v["features"], json!({"slab": "created", "knob": "created"}));
    let again = p.ok(&["part", "ensure", "plate", "--from", "plate.json"]);
    assert_eq!(again["status"], "unchanged", "{again}");
    p.write(
        "slab.json",
        r#"{"params": {"w": "40 mm"}, "features": [
        {"id": "slab", "type": "box", "params": {"x": "w", "y": 20, "z": 5}}]}"#,
    );
    let v = p.ok(&["part", "ensure", "plate", "--from", "slab.json"]);
    assert_eq!(
        v["features"],
        json!({"slab": "unchanged", "knob": "deleted"}),
        "{v}"
    );
    p.write("noid.json", r#"{"features": [{"type": "box"}]}"#);
    let e = p.fails(
        &["part", "ensure", "plate", "--from", "noid.json"],
        "invalid_param",
        1,
    );
    assert_eq!(e["details"]["pointer"], "/features/0/id", "{e}");
    p.write("other.json", r#"{"part": "bolt", "features": []}"#);
    p.fails(
        &["part", "ensure", "plate", "--from", "other.json"],
        "usage",
        2,
    );
    p.ok(&["part", "create", "spare"]);
    p.write(
        "pruned.json",
        r#"{"ops": [{"method": "part.ensure", "params": {"part": "plate",
        "params": {"w": "40 mm"}, "features": [
        {"id": "slab", "type": "box", "params": {"x": "w", "y": 20, "z": 5}}]}}]}"#,
    );
    let v = p.ok(&["batch", "pruned.json", "--prune"]);
    assert_eq!(v["parts"]["spare"]["status"], "deleted", "{v}");
    let (code, u) = p.run_in(&p.daemon, "", &["undo"]);
    assert_eq!(code, 0, "{u}");
    let list = p.run_in(&p.daemon, "", &["part", "list"]).1;
    assert!(list.to_string().contains("\"spare\""), "{list}");
}

/// An ensure through a stdio session, both ways: created, then unchanged
/// with nothing written.
#[test]
fn ensure_through_a_stdio_session() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    let line = r#"{"jsonrpc":"2.0","id":ID,"method":"batch","params":{"ops":[{"method":"part.ensure","params":{"part":"p","features":[{"id":"b","type":"box","params":{"x":"10","y":"20","z":"5"}}]}}],"rebuild":false}}"#;
    let (one, two) = (line.replace("ID", "1"), line.replace("ID", "2"));
    let lines = [one.as_str(), two.as_str()];
    let (a_code, a) = p.script(&p.direct, "", &lines);
    let (b_code, b) = p.script(&p.daemon, "", &lines);
    assert_eq!((a_code, b_code), (0, 0));
    assert_eq!(a, b, "in process vs daemon");
    assert_eq!(
        a[0].0["result"]["ops"][0]["result"]["status"], "created",
        "{}",
        a[0].0
    );
    assert_eq!(
        a[1].0["result"]["parts"]["p"]["status"], "unchanged",
        "{}",
        a[1].0
    );
    assert_eq!(a[1].0["result"]["written"], 0);
}

/// `errors` lists every code with its exit code, title and declared keys,
/// from the build itself: no project, the same both ways (design 698).
#[test]
fn errors_lists_every_code_and_its_keys() {
    let p = Pair::new();
    let all = p.ok(&["errors"]);
    let codes = all["codes"].as_array().unwrap();
    assert!(codes.len() > 300, "{}", codes.len());
    let nf = codes.iter().find(|c| c["code"] == "not_found").unwrap();
    assert_eq!((&nf["exit"], &nf["declared"]), (&json!(1), &json!(true)));
    assert!(
        nf["keys"]
            .as_array()
            .unwrap()
            .iter()
            .any(|k| k["name"] == "ref" && k["alias_of"] == "reference"),
        "{nf}"
    );
    assert!(
        all["common"]
            .as_array()
            .unwrap()
            .iter()
            .any(|k| k["name"] == "pointer")
    );
    let one = p.ok(&["errors", "usage"]);
    assert_eq!(
        (&one["codes"][0]["exit"], &one["codes"][0]["title"]),
        (&json!(2), &json!("Bad arguments"))
    );
    let e = p.fails(&["errors", "nope"], "invalid_param", 1);
    assert_eq!(e["details"]["param"], "code");
}

/// 35.D: picks, modes and options from the CLI; a spec run again; shown
/// and hidden in a session.
#[test]
fn measure_modes_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init"]);
    p.ok(&["part", "create", "p"]);
    p.ok(&[
        "feature", "add", "p", "box", "--id", "b", "--param", "x=10", "--param", "y=10", "--param",
        "z=10",
    ]);
    let r = p.ok(&["measure", "@0,0,0", "@3,4,12"]);
    assert_eq!(
        (r["rule"].as_str(), &r["distance"]["value"]),
        (Some("points"), &Value::from("13 mm"))
    );
    assert_eq!(r["components"]["dz"]["value"], "12 mm");
    let r = p.ok(&[
        "measure",
        "@0,0,0",
        "@3,4,12",
        "--mode",
        "projected",
        "--onto",
        "z",
        "--in-plane",
    ]);
    assert_eq!(r["distance"]["value"], "5 mm");
    let r = p.ok(&[
        "measure",
        "p/b",
        "@20,0,0",
        "--mode",
        "max",
        "--precision",
        "2",
    ]);
    let spec = r["spec"].clone();
    let file = p.direct.join("spec.json");
    fs::write(&file, spec.to_string()).unwrap();
    let again = p.ok(&["measure", "--spec", file.to_str().unwrap()]);
    assert_eq!(again["distance"], r["distance"]);
    p.fails(
        &["measure", "@0,0,0", "@1,1,1", "--mode", "widest"],
        "usage",
        2,
    );
    p.fails(&["measure", "p/b", "--mode", "along"], "invalid_param", 1);
    // Shown, then hidden: a session's.
    let (code, v) = p.run_in(&p.daemon, "", &["measure", "@0,0,0", "@3,4,12", "--show"]);
    assert_eq!(code, 0, "{v}");
    let (code, v) = p.run_in(&p.daemon, "", &["measure", "hide"]);
    assert_eq!(code, 0, "{v}");
}

/// 35.E: a measurement saved from the CLI, listed, edited and deleted.
#[test]
fn saved_measurements_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init"]);
    p.ok(&["part", "create", "p"]);
    p.ok(&[
        "feature", "add", "p", "box", "--id", "b", "--param", "x=10", "--param", "y=10", "--param",
        "z=10",
    ]);
    let r = p.ok(&[
        "measures", "save", "p/b", "@20,0,0", "--name", "Gap", "--min", "5", "--max", "15",
    ]);
    assert_eq!(r["measure"]["status"], "pass", "{r}");
    let id = r["measure"]["id"].as_str().unwrap().to_owned();
    let l = p.ok(&["measures", "list"]);
    assert_eq!(l["measures"][0]["name"], "Gap");
    let r = p.ok(&["measures", "edit", &id, "--max", "8"]);
    assert_eq!(r["measure"]["status"], "fail");
    // A limit given alone keeps the other: still at least 5.
    let r = p.ok(&["measures", "edit", &id, "--no-max"]);
    assert_eq!(r["measure"]["range"], json!({"min": "5"}));
    let r = p.ok(&["measures", "edit", &id, "--max", "15"]);
    assert_eq!(r["measure"]["range"], json!({"min": "5", "max": "15"}));
    let r = p.ok(&["measures", "edit", &id, "--no-range"]);
    assert_eq!(r["measure"]["status"], "measured");
    p.ok(&["measures", "get", &id]);
    p.ok(&["measures", "delete", &id]);
    p.fails(&["measures", "get", &id], "measure_not_found", 1);
    p.fails(
        &["measures", "save", "--name", "Nothing"],
        "invalid_param",
        1,
    );
}

/// 35.F: uncertainty marks from the CLI, in process and through the
/// daemon: made with a write and on their own, listed by kind, claimed,
/// confirmed by a saved measurement that passes and never by one that
/// fails, rejected; --assume refused where it can't mark.
#[test]
fn marks_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init"]);
    p.ok(&["part", "create", "p"]);
    p.ok(&[
        "feature", "add", "p", "box", "--id", "b", "--param", "x=10", "--param", "y=10", "--param",
        "z=10",
    ]);
    let e = p.ok(&[
        "feature",
        "edit",
        "p",
        "b",
        "--param",
        "z=12",
        "--assume",
        "12 mm is a guess",
        "--confirm",
        "the lid's drawing",
        "--assume-field",
        "/params/z",
    ]);
    let first = e["assumed"][0].as_str().unwrap().to_owned();
    p.ok(&["param", "set", "p", "wall=2"]);
    let m = p.ok(&[
        "assume",
        "param:p/wall",
        "feature:p/b#/params/x",
        "--comment",
        "2 mm walls",
        "--confirm",
        "a molder's rule",
    ]);
    let second = m["annotation"]["id"].as_str().unwrap().to_owned();
    assert_eq!(
        m["annotation"]["pins"],
        json!([{"param": "wall", "part": "p"}, {"feature": "p/b", "field": "/params/x"}])
    );
    let marks = p.ok(&["annotations", "list", "--kind", "assumption", "--open"]);
    assert_eq!(marks["annotations"].as_array().unwrap().len(), 2);
    let notes = p.ok(&["annotations", "list", "--kind", "note"]);
    assert!(notes["annotations"].as_array().unwrap().is_empty());
    p.ok(&["annotations", "claim", &first]);
    // The box's side is 10 mm from (20,0,0): Gap passes 5 to 15, Tight
    // fails at most 8.
    let gap = p.ok(&[
        "measures", "save", "p/b", "@20,0,0", "--name", "Gap", "--min", "5", "--max", "15",
    ])["measure"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let tight = p.ok(&[
        "measures", "save", "p/b", "@20,0,0", "--name", "Tight", "--max", "8",
    ])["measure"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let e = p.fails(
        &[
            "annotations",
            "resolve",
            &first,
            "--verdict",
            "confirmed",
            "--evidence",
            &format!("measure:{tight}"),
        ],
        "measure_check_failed",
        1,
    );
    assert_eq!(e["details"]["status"], "fail");
    let r = p.ok(&[
        "annotations",
        "resolve",
        &first,
        "--verdict",
        "confirmed",
        "--evidence",
        &format!("measure:{gap}"),
    ]);
    assert_eq!(
        r["annotation"]["resolution"]["evidence"],
        json!({"measure": gap})
    );
    let r = p.ok(&[
        "annotations",
        "reject",
        &second,
        "--reason",
        "the walls are 3 mm",
    ]);
    assert_eq!(r["annotation"]["status"], "rejected");
    p.fails(
        &["part", "create", "q", "--assume", "x", "--confirm", "y"],
        "invalid_param",
        1,
    );
    p.fails(
        &[
            "feature", "edit", "p", "b", "--param", "z=13", "--assume", "x",
        ],
        "usage",
        2,
    );
    p.fails(&["assume", "feature:p/b", "--comment", "x"], "usage", 2);
    p.fails(&["version", "--assume", "x", "--confirm", "y"], "usage", 2);
}

/// 35.E: a saved measurement added to a drawing as a dimension.
#[test]
fn a_saved_measurement_becomes_a_drawing_dimension() {
    let p = Pair::new();
    p.ok(&["init"]);
    p.ok(&["part", "create", "p"]);
    p.ok(&[
        "feature", "add", "p", "box", "--id", "b", "--param", "x=40", "--param", "y=20", "--param",
        "z=10",
    ]);
    // A drawing with a front view, in both projects.
    let file = json!({"format": 1, "kind": "ryucad.drawing", "name": "Block",
        "sheets": {"s1": {"name": "Sheet 1", "size": "ansi_b"}},
        "views": {"v1": {"type": "base", "sheet": "s1", "orient": "front", "scale": "1:1"}}});
    for root in [&p.direct, &p.daemon] {
        let at = root.join("parts/p/drawings");
        fs::create_dir_all(&at).unwrap();
        fs::write(at.join("d.json"), ryucad::doc::canonical::to_string(&file)).unwrap();
    }
    let body = p.ok(&["inspect", "p"])["bodies"][0].clone();
    let xs: Vec<String> = body["faces"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| format!("p/b/{}", f["name"].as_str().unwrap()))
        .filter(|f| {
            let v = p.ok(&["measure", f]);
            v["shape"]["normal"][0]
                .as_f64()
                .is_some_and(|x| x.abs() > 0.5)
        })
        .collect();
    let id = p.ok(&["measures", "save", &xs[0], &xs[1]])["measure"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    p.ok(&[
        "drawing",
        "dim",
        "add",
        "p",
        "d",
        "--view",
        "v1",
        "--measure",
        &id,
    ]);
    let drawn = fs::read_to_string(p.direct.join("parts/p/drawings/d.json")).unwrap();
    assert!(drawn.contains("\"linear\""), "{drawn}");
    assert!(!drawn.contains("measure"), "a copy, not a link: {drawn}");
    p.fails(
        &[
            "drawing",
            "dim",
            "add",
            "p",
            "d",
            "--view",
            "v1",
            "--measure",
            "zzzzzzzzzz",
        ],
        "measure_not_found",
        1,
    );
}

/// 35.F: `ryucad assume --help` and `ryucad annotations --help` give the
/// etiquette, marks' paragraph and all.
#[test]
fn assume_help_gives_the_etiquette() {
    for args in [["assume", "--help"], ["annotations", "--help"]] {
        let out = Command::cargo_bin("ryucad")
            .unwrap()
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}");
        let text = String::from_utf8(out.stdout).unwrap();
        assert!(
            text.contains("Uncertainty marks say what you have not confirmed"),
            "{text}"
        );
    }
}

/// `ryucad envelope` (ryueda 9.C): written, checked and made again, alike
/// in process and through the daemon.
#[test]
fn an_envelope_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "plate"]);
    p.ok(&[
        "feature", "add", "plate", "box", "--id", "b", "--param", "x=32", "--param", "y=26",
        "--param", "z=1.6",
    ]);
    let body = p.ok(&["inspect", "plate", "b"])["bodies"][0].clone();
    let top = named(&body, "faces", |f| {
        let sign = if f["reversed"] == true { -1.0 } else { 1.0 };
        f["surface"]["type"] == "plane"
            && f["surface"]["frame"]["z"][2].as_f64().unwrap() * sign > 0.5
    });
    let face = format!("plate/b/{top}");
    let v = p.ok(&["envelope", "plate", "--face", &face, "--out", "e.json"]);
    assert!(
        v.get("document").is_none(),
        "the text goes to the file: {v}"
    );
    assert_eq!(v["counts"]["circles"], 0);
    for root in [&p.direct, &p.daemon] {
        let d = ryu_mcad::envelope::read(&fs::read(root.join("e.json")).unwrap()).unwrap();
        assert_eq!(d.outline.contour.edges.len(), 4);
    }
    assert_eq!(p.ok(&["envelope", "--check", "e.json"])["current"], true);
    p.ok(&["envelope", "--again", "e.json", "--out", "f.json"]);
    for root in [&p.direct, &p.daemon] {
        assert_eq!(
            fs::read(root.join("e.json")).unwrap(),
            fs::read(root.join("f.json")).unwrap()
        );
    }
    p.ok(&["feature", "edit", "plate", "b", "--param", "y=30"]);
    let e = p.fails(&["envelope", "--check", "e.json"], "envelope_stale", 1);
    assert!(
        !e["details"]["differs"].as_array().unwrap().is_empty(),
        "{e}"
    );
}

#[test]
fn coordinate_systems_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "bracket"]);
    p.ok(&[
        "feature", "add", "bracket", "box", "--id", "base", "--param", "x=20", "--param", "y=10",
        "--param", "z=5",
    ]);
    // At the origin, z up, x along y: --origin, --z and --x as references.
    let r = p.ok(&[
        "feature",
        "add",
        "bracket",
        "coordinate_system",
        "--id",
        "cs1",
        "--by",
        "axes",
        "--origin",
        "origin",
        "--z",
        "z",
        "--x",
        "y",
    ]);
    assert_eq!(r["feature"]["z"], "z", "{r}");
    // 10 mm up it, turned a quarter about its z then 15° about its x.
    let r = p.ok(&[
        "feature",
        "add",
        "bracket",
        "coordinate_system",
        "--id",
        "cs2",
        "--by",
        "offset",
        "--from",
        "bracket/cs1",
        "--translate",
        "0,0,10mm",
        "--rotate",
        "z=90deg",
        "--rotate",
        "x=15deg",
    ]);
    assert_eq!(r["feature"]["rotate"][1]["about"], "x", "{r}");
    assert_eq!(r["feature"]["translate"][2]["value"], "10 mm", "{r}");
    // Three points: the origin, cs2's origin above it, and a point along x.
    p.ok(&[
        "feature",
        "add",
        "bracket",
        "point",
        "--id",
        "q1",
        "--by",
        "coordinates",
        "--coordinates",
        "5,0,0",
    ]);
    p.ok(&[
        "feature",
        "add",
        "bracket",
        "coordinate_system",
        "--id",
        "cs3",
        "--by",
        "points",
        "--origin",
        "origin",
        "--on-x",
        "bracket/cs2",
        "--in-xy",
        "bracket/q1",
    ]);
    // Measured in one: a free point's coordinates.
    let m = p.ok(&["measure", "--frame", "bracket/cs1", "@3mm,4mm,0"]);
    assert_eq!(m["coordinates"]["x"]["value"], "4 mm", "{m}");
    assert_eq!(m["coordinates"]["y"]["value"], "-3 mm", "{m}");
    // Its turns taken away.
    let r = p.ok(&["feature", "edit", "bracket", "cs2", "--no-rotate"]);
    assert!(r["feature"].get("rotate").is_none(), "{r}");
}

#[test]
fn docs_print_markdown_and_name_their_topics() {
    let dir = tempfile::tempdir().unwrap();
    let docs = |args: &[&str]| {
        let out = Command::cargo_bin("ryucad")
            .unwrap()
            .current_dir(dir.path())
            .arg("docs")
            .args(args)
            .output()
            .unwrap();
        (
            out.status.code().unwrap(),
            String::from_utf8(out.stdout).unwrap(),
        )
    };
    // The list: every skill with its description, then its references.
    let (code, list) = docs(&[]);
    assert_eq!(code, 0);
    assert!(list.starts_with("# ryucad "), "{list}");
    assert!(list.contains("## ryucad-start"), "{list}");
    assert!(list.contains("`ryucad-parts/holes`"), "{list}");
    assert!(list.contains("ryucad skills install"), "{list}");
    // A skill by its short name, a reference by its own, rendered.
    let (code, start) = docs(&["start"]);
    assert_eq!(code, 0);
    assert!(start.contains("name: ryucad-start"), "{start}");
    assert!(!start.contains("{{"), "{start}");
    let (code, holes) = docs(&["holes"]);
    assert_eq!(code, 0);
    assert!(holes.starts_with("# Holes"), "{holes}");
    let (code, agents) = docs(&["agents-md"]);
    assert_eq!(code, 0);
    assert!(agents.contains("ryucad docs"), "{agents}");
    // `errors` is in two skills: not_found names both.
    let (code, two) = docs(&["errors"]);
    assert_eq!(code, 1, "{two}");
    let v: Value = serde_json::from_str(&two).unwrap();
    assert_eq!(
        v["error"]["details"]["candidates"]
            .as_array()
            .unwrap()
            .len(),
        2,
        "{v}"
    );
    // An unknown topic is the envelope's not_found, naming the topics.
    let (code, bad) = docs(&["nothing-here"]);
    assert_eq!(code, 1);
    let v: Value = serde_json::from_str(&bad).unwrap();
    assert_eq!(v["error"]["code"], "not_found");
    assert_eq!(v["error"]["details"]["topic"], "nothing-here");
    let known = v["error"]["details"]["known"].as_array().unwrap();
    assert!(known.iter().any(|t| t == "ryucad-start"), "{v}");
}

#[test]
fn skills_install_where_asked_and_list_their_state() {
    let dir = tempfile::tempdir().unwrap();
    let claude = dir.path().join("claude");
    let run = |args: &[&str]| {
        let out = Command::cargo_bin("ryucad")
            .unwrap()
            .current_dir(dir.path())
            .env("CLAUDE_CONFIG_DIR", &claude)
            .args(args)
            .output()
            .unwrap();
        let v: Value = serde_json::from_slice(&out.stdout).unwrap();
        (out.status.code().unwrap(), v)
    };
    let (_, v) = run(&["skills", "list"]);
    let states = v["result"]["installed"].as_array().unwrap();
    assert_eq!(states.len(), 6, "{v}");
    assert!(states.iter().all(|s| s["state"] == "missing"), "{v}");
    // A foreign folder of a shipped name is left alone, with a warning.
    let skills = claude.join("skills");
    fs::create_dir_all(skills.join("ryucad-start")).unwrap();
    fs::write(skills.join("ryucad-start/SKILL.md"), "mine").unwrap();
    let (code, v) = run(&["skills", "install"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["result"]["skipped"][0]["name"], "ryucad-start", "{v}");
    assert!(
        v["warnings"][0].as_str().unwrap().contains("ryucad-start"),
        "{v}"
    );
    assert_eq!(
        fs::read_to_string(skills.join("ryucad-start/SKILL.md")).unwrap(),
        "mine"
    );
    assert!(skills.join("ryucad-parts/.ryucad-skill").is_file());
    // Into --dir (relative to the folder it runs in): every skill, stamped
    // and marked.
    let (_, v) = run(&["skills", "install", "--dir", "other"]);
    assert_eq!(v["result"]["installed"].as_array().unwrap().len(), 6, "{v}");
    let other = dir.path().join("other");
    let md = fs::read_to_string(other.join("ryucad-start/SKILL.md")).unwrap();
    assert!(
        md.contains(&format!(
            "ryucad-version: \"{}\"",
            env!("CARGO_PKG_VERSION")
        )),
        "{md}"
    );
    assert!(other.join("ryucad-start/.ryucad-skill").is_file());
    let (_, v) = run(&["skills", "list"]);
    let state = |n: &str| {
        v["result"]["installed"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["name"] == n)
            .unwrap()["state"]
            .clone()
    };
    assert_eq!(state("ryucad-start"), "foreign", "{v}");
    assert_eq!(state("ryucad-parts"), "installed", "{v}");
}

#[test]
fn doctor_warns_of_skills_another_version_installed() {
    let p = Pair::new();
    p.ok(&["init"]);
    assert_eq!(p.ok(&["doctor"])["healthy"], true);
    let skill = p.run.with_file_name("claude").join("skills/ryucad-start");
    fs::create_dir_all(&skill).unwrap();
    fs::write(skill.join(".ryucad-skill"), "ryucad 0.0.1-old abc\n").unwrap();
    let (code, v) = p.both_from("", &["doctor"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(
        v["result"]["healthy"], true,
        "a user's skills are not the project's health"
    );
    let w = v["warnings"][0].as_str().unwrap();
    assert!(
        w.starts_with("skills_stale:") && w.contains("ryucad skills install"),
        "{w}"
    );
}

/// #1944 (design 1685): `--allow-no-effect` reaches feature add's and
/// edit's requests, and without it no such key is sent.
#[test]
fn allow_no_effect_reaches_the_request() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "plate"]);
    let add = |extra: &[&str]| {
        let mut args = vec![
            "--print-request",
            "feature",
            "add",
            "plate",
            "box",
            "--id",
            "base",
            "--param",
            "x=4",
        ];
        args.extend_from_slice(extra);
        p.ok(&args)
    };
    assert_eq!(
        add(&["--allow-no-effect"])["params"]["allow_no_effect"],
        true
    );
    assert!(add(&[])["params"].get("allow_no_effect").is_none());
    let edit = |extra: &[&str]| {
        let mut args = vec![
            "--print-request",
            "feature",
            "edit",
            "plate",
            "base",
            "--param",
            "x=2",
        ];
        args.extend_from_slice(extra);
        p.ok(&args)
    };
    assert_eq!(
        edit(&["--allow-no-effect"])["params"]["allow_no_effect"],
        true
    );
    assert!(edit(&[])["params"].get("allow_no_effect").is_none());
}

#[test]
fn print_request_is_the_op_a_batch_takes() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.ok(&["part", "create", "plate"]);
    let op = p.ok(&[
        "--print-request",
        "feature",
        "add",
        "plate",
        "box",
        "--id",
        "base",
        "--param",
        "x=40",
        "--param",
        "y=30",
        "--param",
        "z=6",
    ]);
    assert_eq!(op["method"], "feature.add", "{op}");
    assert_eq!(op["params"]["part"], "plate", "{op}");
    // Nothing was sent.
    assert_eq!(p.ok(&["feature", "list", "plate"])["features"], json!([]));
    // The op is one a batch runs.
    p.write("ops.json", &json!([op]).to_string());
    let done = p.ok(&["batch", "ops.json"]);
    assert_eq!(done["parts"]["plate"]["status"], "updated", "{done}");
    assert_eq!(
        p.ok(&["feature", "list", "plate"])["features"][0]["id"],
        "base"
    );
    // A command that runs here sends nothing to print.
    let e = p.fails(&["--print-request", "version"], "usage", 2);
    assert!(
        e["message"].as_str().unwrap().contains("sends no request"),
        "{e}"
    );
}

/// #1196: ryucad's JSON flags read `@FILE` relative to `-C`'s folder
/// and `-` from stdin, sending what the inline JSON sends; a text value
/// from a file or stdin loses its line ending; stdin is read once.
#[test]
fn json_flags_read_files_and_stdin() {
    let dir = tempfile::tempdir().unwrap();
    let sub = dir.path().join("sub");
    fs::create_dir(&sub).unwrap();
    let drives = r#"[{"mate": "hinge", "angle": {"from": "-6 deg", "to": "6 deg"}}]"#;
    fs::write(sub.join("drives.json"), drives).unwrap();
    let print = |args: &[&str], stdin: &str| -> Value {
        let out = Command::cargo_bin("ryucad")
            .unwrap()
            .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
            .env("RYUCAD_NO_DAEMON", "1")
            .env("RYUCAD_RUNTIME_DIR", dir.path().join("run"))
            .env("RYUCAD_CONFIG_DIR", dir.path().join("config"))
            .current_dir(dir.path())
            .args(args)
            .write_stdin(stdin)
            .output()
            .unwrap();
        serde_json::from_slice(&out.stdout).unwrap()
    };
    let save = [
        "--print-request",
        "motion",
        "save",
        "arm",
        "swing",
        "--drives",
    ];
    let inline = print(&[&save[..], &[drives]].concat(), "");
    assert_eq!(inline["result"]["method"], "motion.save", "{inline}");
    let file = print(&[&["-C", "sub"][..], &save, &["@drives.json"]].concat(), "");
    assert_eq!(file, inline);
    let piped = print(&[&save[..], &["-"]].concat(), drives);
    assert_eq!(piped, inline);
    // Relative to -C's folder, not the process's: not found without it.
    let e = print(&[&save[..], &["@drives.json"]].concat(), "");
    assert_eq!(e["error"]["code"], "io", "{e}");
    // A value that isn't JSON is its text, line ending dropped; JSON is JSON.
    let id = "parts/p/features/b.json#/params/x";
    let resolve = ["--print-request", "merge", "resolve", id, "--value", "-"];
    let v = print(&resolve, "13 mm\n");
    assert_eq!(
        v["result"]["params"]["resolutions"][0]["value"], "13 mm",
        "{v}"
    );
    let v = print(&resolve, "{\"a\": 1}\n");
    assert_eq!(
        v["result"]["params"]["resolutions"][0]["value"],
        json!({"a": 1}),
        "{v}"
    );
    // Stdin once a command.
    let e = print(
        &[
            "--print-request",
            "assembly",
            "solve",
            "arm",
            "--mate",
            "-",
            "--mate",
            "-",
        ],
        r#"{"form": "revolute"}"#,
    );
    assert_eq!(e["error"]["code"], "invalid_param", "{e}");
}

#[test]
fn init_writes_agents_md_and_keeps_what_is_there() {
    let p = Pair::new();
    let r = p.ok(&["init", "--unit", "mm"]);
    assert_eq!(
        (r["agents_md"].as_str(), r["claude_md"].as_str()),
        (Some("written"), Some("written")),
        "{r}"
    );
    let agents = fs::read_to_string(p.direct.join("AGENTS.md")).unwrap();
    assert!(agents.contains("ryucad docs"), "{agents}");
    assert!(agents.contains(env!("CARGO_PKG_VERSION")), "{agents}");
    assert_eq!(
        fs::read_to_string(p.direct.join("CLAUDE.md")).unwrap(),
        "@AGENTS.md\n"
    );
    // A folder with its own AGENTS.md keeps it.
    let q = Pair::new();
    q.write("AGENTS.md", "ours\n");
    let r = q.ok(&["init", "--unit", "mm"]);
    assert_eq!(r["agents_md"], "kept", "{r}");
    assert_eq!(
        fs::read_to_string(q.direct.join("AGENTS.md")).unwrap(),
        "ours\n"
    );
    // --no-agents-md writes neither.
    let s = Pair::new();
    let r = s.ok(&["init", "--no-agents-md"]);
    assert_eq!(
        (r["agents_md"].as_str(), r["claude_md"].as_str()),
        (Some("left_out"), Some("left_out"))
    );
    assert!(!s.direct.join("AGENTS.md").exists());
    assert!(!s.direct.join("CLAUDE.md").exists());
}

/// The committed JLCMC fixture pages, served at a local address for the
/// length of the test (ryucad 46.E).
fn jlcmc_site() -> String {
    use std::io::{BufRead, BufReader, Read, Write};
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/jlcmc");
    let file = |n: &str| std::fs::read(dir.join(n)).unwrap();
    let products = String::from_utf8(file("products-sitemap1.xml")).unwrap();
    // A slug's path as the site takes it: `/` in a slug as %2F.
    let mut pages: Vec<(String, String, Vec<u8>)> = vec![
        (
            "GET".into(),
            "/sitemap-index.xml".into(),
            file("sitemap-index.xml"),
        ),
        (
            "GET".into(),
            "/products/sitemap1.xml".into(),
            file("products-sitemap1.xml"),
        ),
        (
            "POST".into(),
            "/api/overseasFaPlatform/product/serial/attr/option/list".into(),
            file("edla-page2.json"),
        ),
    ];
    for (code, name) in [
        ("EDLA", "edla.html"),
        ("HGYG", "hgyg.html"),
        ("TPAA", "tpaa.html"),
    ] {
        let loc = products
            .split("<loc>")
            .find(|l| l.contains(&format!("/{code}/")))
            .unwrap();
        let loc = &loc[..loc.find("</loc>").unwrap()];
        let rest = loc.strip_prefix("https://jlcmc.com/product/s/").unwrap();
        let mut parts = rest.splitn(3, '/');
        let (cat, c, slug) = (
            parts.next().unwrap(),
            parts.next().unwrap(),
            parts.next().unwrap(),
        );
        let slug: String = slug
            .bytes()
            .map(|b| {
                if b.is_ascii_alphanumeric() || b"-._~()+,!*'".contains(&b) {
                    (b as char).to_string()
                } else {
                    format!("%{b:02X}")
                }
            })
            .collect();
        pages.push((
            "GET".into(),
            format!("/product/s/{cat}/{c}/{slug}"),
            file(name),
        ));
    }
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut line = String::new();
            let _ = r.read_line(&mut line);
            let mut w = line.split_whitespace();
            let (m, p) = (
                w.next().unwrap_or("").to_owned(),
                w.next().unwrap_or("").to_owned(),
            );
            let mut n = 0usize;
            loop {
                let mut h = String::new();
                if r.read_line(&mut h).is_err() || h.trim().is_empty() {
                    break;
                }
                if let Some((k, v)) = h.split_once(':')
                    && k.eq_ignore_ascii_case("content-length")
                {
                    n = v.trim().parse().unwrap_or(0);
                }
            }
            let mut body = vec![0; n];
            let _ = r.read_exact(&mut body);
            let found = pages
                .iter()
                .find(|(pm, pp, _)| *pm == m && *pp == p)
                .map(|x| x.2.clone());
            let (status, body) = match found {
                Some(b) => ("200 OK", b),
                None => ("404 Not Found", b"no".to_vec()),
            };
            let _ = write!(
                s,
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = s.write_all(&body);
        }
    });
    base
}

/// ryucad 46.E: the catalogue from the CLI, the same in process and
/// through the daemon: sync (from the fixture site), sources, search, show.
#[test]
fn the_catalogue_is_synced_searched_and_shown_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    let base = jlcmc_site();
    let v = p.ok(&[
        "components",
        "sync",
        "--from",
        &base,
        "--series",
        "HGYG",
        "--series",
        "EDLA",
    ]);
    assert_eq!(v["synced"].as_array().unwrap().len(), 2, "{v}");
    // Series never synced here (EDLG, EDLJ, TPAA, EMJM) are warned of,
    // as messages in the answer's warnings.
    let warned = |args: &[&str]| -> Value {
        let (code, v) = p.both_from("", args);
        assert_eq!((code, &v["ok"]), (0, &json!(true)), "{args:?}: {v}");
        let w = v["warnings"].as_array().unwrap();
        assert!(
            w.iter()
                .any(|m| m.as_str().unwrap().contains("ryucad components sync")),
            "{v}"
        );
        v["result"].clone()
    };
    let v = warned(&["components", "sources"]);
    assert_eq!(
        v["sources"][0]["synced"].as_array().unwrap().len(),
        2,
        "{v}"
    );
    let v = warned(&["components", "search", "--family", "rubber_mount"]);
    assert_eq!(v["hits"][0]["mpn"], "HGYG-Z-2015-M6-L18");
    assert_eq!(v["hits"][0]["price"]["breaks"][0]["unit"], "0.3122");
    let v = warned(&["components", "search", "--thread", "M3", "--length", "10mm"]);
    assert_eq!(v["hits"][0]["mpn"], "EDLA-S1-M3-L10");
    let v = warned(&[
        "components",
        "search",
        "length>=8mm",
        "series=EDLA",
        "--limit",
        "2",
    ]);
    assert_eq!(
        (v["total"].as_u64(), v["hits"].as_array().unwrap().len()),
        (Some(4), 2)
    );
    // A synced series alone: no warning.
    let v = p.ok(&["components", "show", "HGYG-Z-2015-M6-L18"]);
    assert_eq!(v["missing"], json!(["bore_depth"]));
    p.fails(&["components", "search", "thread>M3"], "invalid_param", 1);
    p.fails(&["components", "show", "DSBA-12-50"], "not_found", 1);
    // The address is hidden in help: tests and mirrors only.
    let out = Command::cargo_bin("ryucad")
        .unwrap()
        .args(["components", "sync", "--help"])
        .output()
        .unwrap();
    assert!(!String::from_utf8_lossy(&out.stdout).contains("--from"));
}

/// ryucad 46.E's acceptance (design 1404): sync, search, place three by
/// part number, the BOM priced; the cache deleted, the project rebuilds
/// and checks the same and its BOM is unchanged.
#[test]
fn the_catalogue_acceptance_runs_offline() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.write(
        "components.json",
        r#"{"format":1,"kind":"ryucad.components","series":{
            "EDLA":{"family":"socket_head_screw","sizes":{"M3":{"head_diameter":"5.5 mm","head_height":"3 mm","socket_across_flats":"2.5 mm","socket_depth":"1.3 mm"}}},
            "TPAA":{"family":"slot_t_nut","sizes":{"N-6-M3":{"width":"10 mm","length":"10 mm","height":"4 mm","shoulder_width":"6 mm","shoulder_height":"1.5 mm"}}},
            "HGYG":{"family":"rubber_mount","sizes":{"2015-M6":{"bore_depth":"6 mm"}}}}}"#,
    );
    // A component part's properties give the project an ID: one for
    // both, so the two ways answer alike.
    p.write(
        "ryucad.json",
        "{\n  \"default_unit\": \"mm\",\n  \"format\": 2,\n  \"kind\": \"ryucad.project\",\n  \"project\": \"0123456789abcdef0123456789abcdef\"\n}\n",
    );
    p.ok(&["part", "create", "frame", "--assembly"]);
    let base = jlcmc_site();
    p.ok(&[
        "components",
        "sync",
        "--from",
        &base,
        "--series",
        "EDLA",
        "--series",
        "TPAA",
        "--series",
        "HGYG",
    ]);
    let (_, found) = p.both_from(
        "",
        &[
            "components",
            "search",
            "--family",
            "rubber_mount",
            "--diameter",
            "20mm",
        ],
    );
    assert_eq!(
        found["result"]["hits"][0]["mpn"], "HGYG-Z-2015-M6-L18",
        "{found}"
    );
    for (mpn, x) in [
        ("EDLA-S1-M3-L8", "0"),
        ("TPAA-N-6-M3", "20mm"),
        ("HGYG-Z-2015-M6-L18", "40mm"),
    ] {
        p.ok(&[
            "components",
            "place",
            mpn,
            "--into",
            "frame",
            "--origin",
            &format!("{x},0,0"),
        ]);
    }
    let priced = p.ok(&["bom", "frame", "--flat", "--prices"]);
    let mpns: Vec<&str> = priced["flat"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r["mpn"].as_str())
        .collect();
    assert_eq!(mpns.len(), 3, "{priced}");
    assert!(
        priced["flat"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["mpn"].is_string())
            .all(|r| r["supplier"] == "JLCMC")
    );
    assert_eq!(priced["prices"]["total"], json!({"USD": "0.3341"}));
    let before = p.ok(&["bom", "frame", "--flat"]);
    p.ok(&["rebuild"]);
    // The cache gone (both machines'): the project needs none of it.
    for root in [&p.direct, &p.daemon] {
        let _ = fs::remove_dir_all(root.with_extension("cache").join("components"));
    }
    p.ok(&["rebuild"]);
    let (code, checked) = p.both_from("", &["check"]);
    assert_eq!(code, 0, "{checked}");
    assert_eq!(p.ok(&["bom", "frame", "--flat"]), before);
    let unpriced = p.ok(&["bom", "frame", "--flat", "--prices"]);
    assert_eq!(unpriced["prices"]["missing"], 3);
}

/// ryucad 46.E against the live site: one series synced into a cache of
/// its own, searched and shown. Ignored unless RYUCAD_COMPONENTS_LIVE=1:
/// it reaches jlcmc.com (two sitemaps and one page, a second apart).
#[test]
#[ignore]
fn the_catalogue_reads_jlcmc_live() {
    if std::env::var("RYUCAD_COMPONENTS_LIVE").as_deref() != Ok("1") {
        eprintln!("RYUCAD_COMPONENTS_LIVE=1 to run it");
        return;
    }
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    let (code, v) = p.run_in(&p.direct, "", &["components", "sync", "--series", "HGYG"]);
    assert_eq!(code, 0, "{v}");
    assert!(
        v["result"]["synced"][0]["models"].as_u64().unwrap() >= 2,
        "{v}"
    );
    let (_, v) = p.run_in(&p.direct, "", &["components", "show", "HGYG-Z-2015-M6-L18"]);
    assert_eq!(v["result"]["family"], "rubber_mount", "{v}");
    assert!(v["result"]["price"]["breaks"][0]["unit"].is_string(), "{v}");
}

/// ryucad 46.D: bought parts placed, updated and listed from the CLI.
/// `top` (counterbored for an ISO 4762 M3) on `base` (M3 tapped 6
/// deep), instances `t` and `b` of assembly `frame`, in both projects.
fn fastener_frame(p: &Pair) {
    p.ok(&["init", "--unit", "mm"]);
    for (id, z, spec) in [
        ("top", "5", "CBORE ISO4762 M3 THRU"),
        ("base", "10", "M3x0.5-6H 6 DEEP, DRILL 8 DEEP 118DEG"),
    ] {
        p.ok(&["part", "create", id]);
        p.ok(&[
            "feature",
            "add",
            id,
            "box",
            "--id",
            "b",
            "--param",
            "x=20",
            "--param",
            "y=20",
            "--param",
            &format!("z={z}"),
        ]);
        p.ok(&[
            "feature",
            "add",
            id,
            "point",
            "--id",
            "c",
            "--by",
            "coordinates",
            "--coordinates",
            &format!("10mm,10mm,{z}mm"),
        ]);
        p.ok(&[
            "feature",
            "add",
            id,
            "hole",
            "--id",
            "h",
            "--spec",
            spec,
            "--target",
            "b",
            "--at",
            &format!("{id}/c"),
        ]);
    }
    p.ok(&["part", "create", "frame", "--assembly"]);
    p.ok(&[
        "feature", "add", "frame", "instance", "--id", "b", "--of", "base", "--fixed",
    ]);
    p.ok(&[
        "feature", "add", "frame", "instance", "--id", "t", "--of", "top", "--origin", "0,0,10",
    ]);
}

#[test]
fn fastener_joints_and_their_check_from_the_cli() {
    let p = Pair::new();
    fastener_frame(&p);
    let v = p.ok(&["fasteners", "frame"]);
    assert_eq!(v["count"], 1, "{v}");
    assert_eq!(v["joints"][0]["id"], "frame/t/top/h/a");
    let v = p.ok(&["fasteners", "check", "frame"]);
    assert_eq!(v["findings"][0]["code"], "hole_unfastened", "{v}");
    let v = p.ok(&["check", "--fasteners"]);
    assert!(v.to_string().contains("hole_unfastened"), "{v}");
    p.fails(&["fasteners", "top"], "wrong_part_kind", 1);
    p.fails(
        &["fasteners", "frame", "--protrusion", "0"],
        "invalid_param",
        1,
    );
}

/// ryucad 50.B: what the check finds placed from the CLI, as an agent
/// would: dry run, place, check, undo, and the check's own fix.
#[test]
fn fasteners_placed_from_the_cli() {
    let p = Pair::new();
    fastener_frame(&p);
    p.write(
        "components.json",
        r#"{"format":2,"kind":"ryucad.components","series":{"ACME":{"family":"socket_head_screw","sizes":{"M3":{"thread":"iso_metric:M3","lengths":["6 mm","8 mm","10 mm"],"head_diameter":"5.5 mm","head_height":"3 mm","socket_across_flats":"2.5 mm","socket_depth":"1.3 mm"}}}}}"#,
    );
    // A placed screw's properties give the project an ID: one for both,
    // so the two ways answer alike.
    p.write(
        "ryucad.json",
        "{\n  \"default_unit\": \"mm\",\n  \"format\": 2,\n  \"kind\": \"ryucad.project\",\n  \"project\": \"0123456789abcdef0123456789abcdef\"\n}\n",
    );
    let v = p.ok(&["fasteners", "check", "frame"]);
    let found = &v["findings"][0];
    assert_eq!(found["code"], "hole_unfastened", "{v}");
    let fix = found["fixes"][0].clone();
    assert_eq!(fix["method"], "fasteners.place", "{v}");
    let joint = fix["params"]["joints"][0].as_str().unwrap().to_owned();
    let files = |root: &Path| -> Vec<(String, Vec<u8>)> {
        let mut out = Vec::new();
        let mut stack = vec![root.join("parts")];
        while let Some(d) = stack.pop() {
            for e in fs::read_dir(&d).unwrap() {
                let path = e.unwrap().path();
                if path.is_dir() {
                    stack.push(path);
                } else {
                    let rel = path
                        .strip_prefix(root)
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/");
                    out.push((rel, fs::read(&path).unwrap()));
                }
            }
        }
        out.sort();
        out
    };
    let before = files(&p.direct);
    let v = p.ok(&[
        "fasteners",
        "place",
        "frame",
        "--all",
        "--screw",
        "ACME",
        "--dry-run",
    ]);
    assert_eq!(v["placed"][0]["pieces"][0]["part"], "acme-m3-l6", "{v}");
    assert_eq!(files(&p.direct), before, "a dry run writes nothing");
    let v = p.ok(&["fasteners", "place", "frame", "--all", "--screw", "ACME"]);
    assert_eq!(v["placed"][0]["pieces"][0]["instance"], "h-screw", "{v}");
    let placed = files(&p.direct);
    assert_ne!(placed, before);
    let v = p.ok(&["fasteners", "check", "frame"]);
    assert_eq!(v["findings"], serde_json::json!([]), "{v}");
    // The daemon logged it as one change: one undo takes it all back.
    let (code, v) = p.run_in(&p.daemon, "", &["undo"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(files(&p.daemon), before);
    let (_, v) = p.run_in(&p.daemon, "", &["fasteners", "check", "frame"]);
    assert_eq!(v["result"]["findings"][0]["code"], "hole_unfastened", "{v}");
    // The check's fix, as its own command, writes what --all did.
    let (code, v) = p.run_in(
        &p.daemon,
        "",
        &["fasteners", "place", "frame", "--joint", &joint],
    );
    assert_eq!(code, 0, "{v}");
    assert_eq!(files(&p.daemon), placed);
}

#[test]
fn components_are_placed_from_the_cli() {
    let p = Pair::new();
    p.ok(&["init", "--unit", "mm"]);
    p.write(
        "components.json",
        r#"{"format":1,"kind":"ryucad.components","series":{"EDLA":{"family":"socket_head_screw","sizes":{"M3":{"head_diameter":"5.5 mm","head_height":"3 mm","socket_across_flats":"2.5 mm","socket_depth":"1.3 mm"}},"supplier":"JLCMC"}}}"#,
    );
    // A component part's properties give the project an ID: one for
    // both, so the two ways answer alike.
    p.write(
        "ryucad.json",
        "{\n  \"default_unit\": \"mm\",\n  \"format\": 2,\n  \"kind\": \"ryucad.project\",\n  \"project\": \"0123456789abcdef0123456789abcdef\"\n}\n",
    );
    p.ok(&["part", "create", "frame", "--assembly"]);
    // Missing data: the entry to add.
    let e = p.fails(
        &[
            "components",
            "place",
            "EDLA:M4",
            "--into",
            "frame",
            "--part",
            "m4",
        ],
        "invalid_param",
        1,
    );
    assert_eq!(e["details"]["reason"], "needs_component_data");
    assert_eq!(e["details"]["file"], "components.json");
    // A part number no decoder reads: both ways named.
    p.fails(
        &["components", "place", "DSBA-12-50", "--into", "frame"],
        "component_series_unsupported",
        1,
    );
    let v = p.ok(&[
        "components",
        "place",
        "EDLA-S1-M3-L8",
        "--into",
        "frame",
        "--series",
        "EDLA",
        "--size",
        "M3",
        "--dimension",
        "length=8mm",
        "--origin",
        "10mm,0,0",
    ]);
    assert_eq!(v["part"], "edla-s1-m3-l8");
    let b = p.ok(&["bom", "frame", "--flat"]);
    let row = b["flat"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["part"] == "edla-s1-m3-l8")
        .unwrap()
        .clone();
    assert_eq!(row["supplier"], "JLCMC");
    assert_eq!(row["mpn"], "EDLA-S1-M3-L8");
    assert_eq!(b["columns"].as_array().unwrap().last().unwrap(), "mpn");
    let u = p.ok(&[
        "components",
        "update",
        "edla-s1-m3-l8",
        "--dimension",
        "length=10mm",
    ]);
    assert_eq!(u["changed"], serde_json::json!(["length"]));
    let f = p.ok(&["components", "families"]);
    assert_eq!(f["families"].as_array().unwrap().len(), 8);
}

/// ryueda 19.F: `mesh --step` meshes a STEP file with no project,
/// flattened and placed as `import --flatten` makes it, its colours
/// answered as `appearance.get`'s solids.
#[test]
fn a_step_file_is_meshed_with_its_colours() {
    let p = Pair::new();
    let file = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../ryustep/tests/data/styles/painted_assembly.stp")
        .canonicalize()
        .unwrap();
    let out = p.run.with_extension("mesh");
    let (file, out_s) = (file.to_str().unwrap(), out.to_str().unwrap());
    let v = p.ok(&["mesh", "--step", file, "--out", out_s]);
    assert_eq!(
        (&v["bodies"], &v["encoding"]),
        (&json!(3), &json!("ryucad.mesh.1"))
    );
    let bodies = ryucad::mesh::decode(&fs::read(&out).unwrap()).unwrap();
    assert_eq!(bodies.len(), 3);
    assert!(
        bodies
            .iter()
            .all(|b| b.mesh.as_ref().is_ok_and(|m| !m.triangles.is_empty()))
    );
    let colours: Vec<_> = v["looks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["colour"].clone())
        .collect();
    assert_eq!(
        colours,
        [json!("#ff0000"), json!("#00ff00"), json!("#0000ff")]
    );
    assert_eq!(v["looks"][2]["opacity"], 0.5);
    // Compact, half the size or so; the same bodies.
    let v = p.ok(&["mesh", "--step", file, "--out", out_s, "--compact"]);
    assert_eq!(v["encoding"], "ryucad.mesh.2");
    assert_eq!(
        ryucad::mesh::decode(&fs::read(&out).unwrap())
            .unwrap()
            .len(),
        3
    );
}

#[test]
fn a_step_mesh_refuses_a_part_a_revision_and_a_file_that_is_not_step() {
    let p = Pair::new();
    p.write("not.step", "hello");
    p.fails(&["mesh", "p", "--step", "x.step", "--out", "x"], "usage", 2);
    p.fails(&["mesh", "--step", "x.step"], "usage", 2);
    p.fails(
        &["mesh", "--step", "not.step", "--out", "x", "--rev", "HEAD"],
        "usage",
        2,
    );
    p.fails(&["mesh", "--step", "missing.step", "--out", "x"], "io", 4);
    p.fails(
        &["mesh", "--step", "not.step", "--out", "x"],
        "step_unreadable",
        1,
    );
}
