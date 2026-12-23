//! The CLI as an agent sees it: run the binary, parse stdout as JSON.
//!
//! Every scenario runs twice, in two identical projects: once in process
//! (`RYUEDA_NO_DAEMON=1`) and once through the project's daemon. Both must
//! give the same JSON and the same exit code.

#[path = "support/altium_gen.rs"]
mod altium_gen;
#[path = "support/altium_project.rs"]
mod altium_project;
#[path = "support/breakout.rs"]
mod breakout;
#[path = "support/breakout_board.rs"]
mod breakout_board;
#[path = "support/breakout_sim.rs"]
mod breakout_sim;
#[path = "support/buck.rs"]
mod buck;
#[path = "support/buck_board.rs"]
mod buck_board;
#[path = "support/buck_bodies.rs"]
mod buck_bodies;
#[path = "support/buck_parts.rs"]
mod buck_parts;
#[path = "support/draw.rs"]
mod draw;
#[path = "support/enclosure_board.rs"]
mod enclosure_board;
#[path = "support/notch_board.rs"]
mod notch_board;
#[path = "support/review_round.rs"]
mod review_round;
#[path = "support/rp2040.rs"]
mod rp2040;
#[path = "support/rp2040_board.rs"]
mod rp2040_board;
#[path = "support/rp2040_parts.rs"]
mod rp2040_parts;
#[path = "support/rp2040_searched.rs"]
mod rp2040_searched;
#[path = "support/sallen_key.rs"]
mod sallen_key;
#[path = "support/usb_si.rs"]
mod usb_si;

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

/// `ryueda` with the variables that keep a test's daemons and settings
/// its own.
/// As a std `Command`: a watcher spawned on the test's thread and waited
/// for on another needs one (#1133); [`ryueda`] is assert_cmd's.
fn ryueda_std(run: &Path) -> std::process::Command {
    let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_ryueda"));
    // No repository above the test's folder is found (#1004).
    cmd.env("GIT_CEILING_DIRECTORIES", std::env::temp_dir());
    cmd.env("RYUEDA_RUNTIME_DIR", run)
        .env("RYUEDA_IDLE_TIMEOUT", "60")
        .env("RYUEDA_CONFIG_DIR", run.with_file_name("config"))
        // A parts cache of the test's own: no catalogue this machine holds.
        .env("RYUEDA_CACHE_DIR", run.with_file_name("cache"))
        // Random IDs a fixed sequence, the same in process and through a
        // daemon.
        .env("RYUEDA_ID_SEED", "cli")
        .env_remove("RYUEDA_NO_DAEMON")
        .env_remove("RYUEDA_PARTICIPANT");
    // No person's distributor keys or API: a scenario sets the fake's.
    for v in ryueda_parts::distributor::env_vars() {
        cmd.env_remove(v);
    }
    // No KiCad of this machine's: a scenario sets its own.
    for v in ryueda_parts::kicad::env_vars() {
        cmd.env_remove(v);
    }
    cmd.env(ryueda_parts::kicad::INSTALLS_VAR, "");
    cmd
}

/// [`ryueda_std`], as assert_cmd's `Command`.
fn ryueda(run: &Path) -> Command {
    Command::from_std(ryueda_std(run))
}

/// `root` in each spelling ryueda writes it: as given, and without the
/// `\\?\` that `canonicalize` puts before a Windows path (#1680: a
/// netlist's `.include` names the plain one).
fn root_spellings(root: &Path) -> [&str; 2] {
    let root = root.to_str().unwrap();
    [root, root.strip_prefix(r"\\?\").unwrap_or(root)]
}

fn parse(out: std::process::Output, root: &Path) -> (i32, Value) {
    let text = String::from_utf8(out.stdout).unwrap();
    let mut json = serde_json::from_str(&text).unwrap_or_else(|e| {
        panic!(
            "stdout is not JSON ({e}): {text}\nstderr: {}",
            String::from_utf8_lossy(&out.stderr)
        )
    });
    replace_root(&mut json, &root_spellings(root));
    (out.status.code().unwrap(), json)
}

/// Two identical folders, each a repository holding a project `board`
/// and a library project `passives`: one served in process, one by a
/// daemon.
struct Pair {
    _dir: tempfile::TempDir,
    direct: PathBuf,
    daemon: PathBuf,
    run: PathBuf,
    /// Variables every command, and so the daemon it starts, gets.
    env: Vec<(String, String)>,
}

impl Pair {
    fn new() -> Pair {
        let dir = tempfile::tempdir().unwrap();
        let (direct, daemon) = (dir.path().join("direct"), dir.path().join("daemon"));
        for d in [&direct, &daemon] {
            fs::create_dir_all(d.join(".git")).unwrap();
            fs::create_dir_all(d.join("board")).unwrap();
            fs::create_dir_all(d.join("passives")).unwrap();
        }
        Pair {
            direct: direct.canonicalize().unwrap(),
            daemon: daemon.canonicalize().unwrap(),
            run: dir.path().join("run"),
            _dir: dir,
            env: Vec::new(),
        }
    }

    /// [`Pair::new`] whose every command gets `env`.
    fn with_env(env: &[(&str, &str)]) -> Pair {
        let mut p = Pair::new();
        p.env = env
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        p
    }

    fn command_in(&self, top: &Path, sub: &str, args: &[&str]) -> Command {
        let mut cmd = ryueda(&self.run);
        cmd.current_dir(top.join(sub)).args(args);
        for (k, v) in &self.env {
            cmd.env(k, v);
        }
        if top == self.direct {
            cmd.env("RYUEDA_NO_DAEMON", "1");
        }
        cmd
    }

    fn run_in(&self, top: &Path, sub: &str, args: &[&str]) -> (i32, Value) {
        parse(self.command_in(top, sub, args).output().unwrap(), top)
    }

    /// Runs `args` in `sub` both ways and returns the common answer.
    fn both_in(&self, sub: &str, args: &[&str]) -> (i32, Value) {
        let a = self.run_in(&self.direct, sub, args);
        let b = self.run_in(&self.daemon, sub, args);
        assert_eq!(a, b, "{args:?}: in process vs daemon");
        a
    }

    fn ok_in(&self, sub: &str, args: &[&str]) -> Value {
        let (code, v) = self.both_in(sub, args);
        assert_eq!((code, &v["ok"]), (0, &json!(true)), "{args:?}: {v}");
        assert_eq!(v["warnings"], json!([]), "{args:?}");
        v["result"].clone()
    }

    fn ok(&self, args: &[&str]) -> Value {
        self.ok_in("board", args)
    }

    fn fails(&self, args: &[&str], code: &str, exit: i32) -> Value {
        let (c, v) = self.both_in("board", args);
        assert_eq!(
            (c, v["error"]["code"].as_str().unwrap()),
            (exit, code),
            "{args:?}: {v}"
        );
        v["error"].clone()
    }

    /// The person's own rules (ryueda 18.D): `rules` as the `lint.rules`
    /// preference, in the preferences every command of the pair reads.
    fn personal_rules(&self, rules: &str) {
        let dir = self.run.with_file_name("config");
        fs::create_dir_all(&dir).unwrap();
        let v = json!({"kind": "ryueda.preferences", "format": 1,
            "values": {"lint.rules": serde_json::from_str::<Value>(rules).unwrap()}});
        fs::write(dir.join("preferences.json"), v.to_string()).unwrap();
    }

    fn write(&self, rel: &str, text: &str) {
        for top in [&self.direct, &self.daemon] {
            let p = top.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        }
    }
}

impl Pair {
    /// How many times stage `stage` ran in one in-process run of `args`
    /// in `sub`, from its `RYUEDA_PROFILE=1` lines (#1757).
    fn stage_count(&self, sub: &str, args: &[&str], stage: &str) -> usize {
        let out = self
            .command_in(&self.direct, sub, args)
            .env("RYUEDA_PROFILE", "1")
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
        let want = format!("ryueda profile {stage} ");
        String::from_utf8_lossy(&out.stderr)
            .lines()
            .filter(|l| l.starts_with(&want))
            .count()
    }
}

impl Drop for Pair {
    fn drop(&mut self) {
        for d in ["board", "passives"] {
            let _ = ryueda(&self.run)
                .current_dir(self.daemon.join(d))
                .args(["daemon", "stop"])
                .output();
        }
    }
}

#[test]
fn open_starts_the_app_named_by_ryueda_app() {
    let dir = tempfile::tempdir().unwrap();
    let run = dir.path().join("run");
    std::fs::create_dir_all(&run).unwrap();
    // A stand-in app that writes the folder it was given.
    #[cfg(unix)]
    let app = {
        let p = dir.path().join("fake-app");
        std::fs::write(
            &p,
            format!(
                "#!/bin/sh\necho \"$1\" > '{}'\n",
                dir.path().join("opened").display()
            ),
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p
    };
    #[cfg(windows)]
    let app = {
        let p = dir.path().join("fake-app.cmd");
        std::fs::write(
            &p,
            format!("@echo %1> \"{}\"\r\n", dir.path().join("opened").display()),
        )
        .unwrap();
        p
    };
    let out = ryueda(&run)
        .current_dir(dir.path())
        .env("RYUEDA_APP", &app)
        .args(["open"])
        .output()
        .unwrap();
    let (code, v) = parse(out, dir.path());
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["result"]["opened"], "new");
    let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !dir.path().join("opened").is_file() {
        assert!(std::time::Instant::now() < end, "the app never ran");
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    // No app anywhere: app_not_installed, exit 4.
    let out = ryueda(&run)
        .current_dir(dir.path())
        .env("RYUEDA_APP", dir.path().join("nothing"))
        .env("PATH", "")
        .args(["open"])
        .output()
        .unwrap();
    let (code, v) = parse(out, dir.path());
    assert_eq!(code, 4, "{v}");
    assert_eq!(v["error"]["code"], "app_not_installed");
}

#[test]
fn version_names_ryueda() {
    let out = Command::cargo_bin("ryueda")
        .unwrap()
        .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
        .arg("version")
        .output()
        .unwrap();
    let (code, v) = parse(out, Path::new("/nowhere"));
    assert_eq!(
        (code, &v["ok"], &v["warnings"]),
        (0, &json!(true), &json!([]))
    );
    let r = &v["result"];
    for k in ["ryueda", "commit", "target", "protocol"] {
        assert!(r.get(k).is_some(), "{k}: {r}");
    }
    // ryueda 15.F: the skills this build ships.
    assert!(r["skills"]["count"].as_u64().unwrap() >= 1, "{r}");
    assert_eq!(r["skills"]["hash"].as_str().unwrap().len(), 12, "{r}");
    assert!(r.get("ryucad").is_none());
    let flag = Command::cargo_bin("ryueda")
        .unwrap()
        .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
        .arg("--version")
        .output()
        .unwrap();
    assert_eq!(parse(flag, Path::new("/nowhere")), (0, v));
}

#[test]
fn bad_arguments_are_a_usage_error_in_json() {
    let out = Command::cargo_bin("ryueda")
        .unwrap()
        .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
        .arg("no-such-command")
        .output()
        .unwrap();
    let (code, v) = parse(out, Path::new("/nowhere"));
    assert_eq!((code, &v["error"]["code"]), (2, &json!("usage")));
    // ryueda 15.F: the hint names the guide.
    assert!(
        v["error"]["details"]["hint"]
            .as_str()
            .unwrap()
            .contains("ryueda docs ryueda-start"),
        "{v}"
    );
}

/// `ryueda args` in `dir`, outside any project: its exit code and JSON.
fn outside(dir: &Path, args: &[&str]) -> (i32, Value) {
    let out = ryueda(&dir.join("run"))
        .current_dir(dir)
        .env("RYUEDA_NO_DAEMON", "1")
        .args(args)
        .output()
        .unwrap();
    parse(out, dir)
}

/// [`outside`]'s `result`, which must be there.
fn outside_ok(dir: &Path, args: &[&str]) -> Value {
    let (code, v) = outside(dir, args);
    assert_eq!((code, &v["ok"]), (0, &json!(true)), "{args:?}: {v}");
    v["result"].clone()
}

/// [`outside`]'s `error`, which must be there.
fn outside_err(dir: &Path, args: &[&str]) -> Value {
    let (code, v) = outside(dir, args);
    assert_ne!(code, 0, "{args:?}: {v}");
    v["error"].clone()
}

/// ryueda 15.C: `schema` answers a command's params, its JSON flags with
/// their examples and, where promised, its answer; `--all` every command.
#[test]
fn schema_answers_every_command() {
    let dir = tempfile::tempdir().unwrap();
    let s = outside_ok(dir.path(), &["schema", "board", "route"]);
    assert_eq!(s["command"], "board route");
    assert_eq!(s["method"], "board.route");
    assert_eq!(
        s["params"]["$schema"],
        "https://json-schema.org/draft/2020-12/schema"
    );
    assert!(s["flags"]["--ops"].is_object(), "{s}");
    assert!(
        s["examples"]["--ops"].is_array() || s["examples"]["--ops"].is_object(),
        "{s}"
    );
    assert!(s["answer"].is_object(), "a write's envelope");
    let s = outside_ok(dir.path(), &["schema", "net", "show"]);
    assert!(s.get("answer").is_none(), "{s}");
    let e = outside_err(dir.path(), &["schema", "board", "rout"]);
    assert_eq!(e["code"], "invalid_param");
    assert!(
        e["details"]["known"]
            .as_array()
            .unwrap()
            .iter()
            .any(|k| k == "board route")
    );
    let all = outside_ok(dir.path(), &["schema", "--all"]);
    let commands = all["commands"].as_array().unwrap();
    assert_eq!(commands.len(), ryueda::schema::COMMANDS.len());
    for c in commands {
        assert!(c["params"].is_object(), "{}", c["command"]);
    }
}

/// ryueda 15.C: `--help --json` answers the command tree: words, summary
/// and method; each flag's name, type, default, values, whether it
/// repeats and whether it takes @FILE and -, a JSON flag's schema by $ref.
#[test]
fn help_json_answers_the_tree() {
    let dir = tempfile::tempdir().unwrap();
    let tree = outside_ok(dir.path(), &["--help", "--json"]);
    assert_eq!(tree["command"], "");
    let board = tree["commands"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["command"] == "board")
        .unwrap();
    let route = board["commands"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["command"] == "board route")
        .unwrap();
    assert_eq!(route["method"], "board.route");
    assert!(route["summary"].as_str().unwrap().len() > 3);
    let ops = route["flags"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["name"] == "--ops")
        .unwrap();
    assert_eq!(ops["type"], "json");
    assert_eq!(ops["file"], true);
    assert_eq!(ops["$ref"], "ryueda schema board route#/flags/--ops");
    let one = outside_ok(dir.path(), &["board", "route", "--help", "--json"]);
    assert_eq!(one["command"], "board route");
    // A switch named json is a switch, not JSON.
    let query = outside_ok(dir.path(), &["query", "--help", "--json"]);
    let json = query["flags"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["name"] == "--json")
        .unwrap();
    assert_eq!(json["type"], "switch", "{json}");
    // `title-block put --json X` keeps its own flag.
    let e = outside_err(dir.path(), &["title-block", "put", "--json"]);
    assert_eq!(e["code"], "usage");
}

#[test]
fn projects_and_library_projects_from_the_cli() {
    let p = Pair::new();
    let made = p.run_in(&p.direct, "board", &["info"]);
    assert_eq!(
        (made.0, &made.1["error"]["code"]),
        (3, &json!("project_not_found"))
    );
    // Project IDs are random: the daemon's projects are copies.
    let (code, v) = p.run_in(&p.direct, "board", &["init"]);
    assert_eq!(
        (code, &v["result"]["project_kind"]),
        (0, &json!("design")),
        "{v}"
    );
    let (code, v) = p.run_in(
        &p.direct,
        "passives",
        &["init", "--library", "--unit", "in"],
    );
    assert_eq!(
        (code, &v["result"]["project_kind"]),
        (0, &json!("library")),
        "{v}"
    );
    let id = v["result"]["project"].as_str().unwrap().to_owned();
    assert_eq!(id.len(), 32);
    for d in ["board", "passives"] {
        for f in ["ryueda.json", ".gitattributes"] {
            let m = fs::read(p.direct.join(d).join(f)).unwrap();
            fs::write(p.daemon.join(d).join(f), m).unwrap();
        }
    }
    assert_ne!(
        p.run_in(&p.daemon, "board", &["info"]).1["result"]["project"],
        json!(id)
    );
    p.fails(&["init"], "project_exists", 1);
    // A ryueda project sits beside ryucad's, never in one.
    p.write("cad/ryucad.json", "{}");
    let (code, v) = p.both_in("cad", &["init"]);
    assert_eq!((code, &v["error"]["code"]), (1, &json!("project_exists")));
    let info = p.ok(&["info"]);
    // The root is a path on this machine, written as its OS writes paths
    // (as ryucad's is); paths within a project are `/`-separated everywhere.
    assert_eq!(
        info["root"],
        format!("<root>{}board", std::path::MAIN_SEPARATOR)
    );
    assert_eq!(info["default_unit"], "mm");
    assert_eq!(info["libraries"]["self"]["path"], "");
    let rev = info["revision"].as_str().unwrap().to_owned();
    // Aliases name library projects beside the project, and nothing else.
    p.fails(&["lib", "add", "self", "../passives"], "invalid_param", 1);
    p.fails(&["lib", "add", "x", "../nowhere"], "library_missing", 1);
    p.fails(&["lib", "add", "x", "/abs"], "library_missing", 1);
    p.fails(&["lib", "add", "x", "../board"], "library_missing", 1);
    p.fails(&["lib", "add", "Bad", "../passives"], "invalid_id", 1);
    let e = p.fails(
        &["lib", "add", "passives", "../passives", "--expect", "stale"],
        "conflict",
        1,
    );
    assert_eq!(e["details"]["actual"], json!(rev));
    let added = p.ok(&["lib", "add", "passives", "../passives", "--expect", &rev]);
    assert_eq!(added["library"]["path"], "../passives");
    assert_ne!(added["revision"], json!(rev));
    p.fails(
        &["lib", "add", "passives", "../passives"],
        "duplicate_id",
        1,
    );
    p.write("passives/library/symbols/broken.json", "{");
    let list = p.ok(&["lib", "list"]);
    let libs = list["libraries"].as_array().unwrap();
    assert_eq!(libs.len(), 2);
    assert_eq!(libs[0]["alias"], "passives");
    assert_eq!(libs[0]["symbols"], 1);
    assert_eq!(libs[0]["faults"][0]["code"], "invalid_json");
    assert_eq!(
        libs[0]["faults"][0]["details"]["path"],
        "../passives/library/symbols/broken.json"
    );
    assert_eq!(libs[1]["alias"], "self");
    // A library project names no libraries of its own.
    let (code, v) = p.both_in("passives", &["lib", "add", "board", "../board"]);
    assert_eq!((code, &v["error"]["code"]), (1, &json!("library_nested")));
    // The manifest is canonical, and names the alias by its path.
    let text = fs::read_to_string(p.direct.join("board/ryueda.json")).unwrap();
    assert!(
        text.contains(
            "\"libraries\": {\n    \"passives\": {\n      \"path\": \"../passives\"\n    }\n  },"
        ),
        "{text}"
    );
}

/// ryueda 15.A: design writes take --dry-run; a read refuses it, naming
/// why.
#[test]
fn design_writes_run_dry_and_reads_refuse_it() {
    let p = Pair::breakout();
    let files = |top: &Path| ryueda_files(&top.join("board"));
    let before = (files(&p.direct), files(&p.daemon));
    let entries = |p: &Pair| {
        let (_, h) = p.run_in(&p.daemon, "board", &["history", "--limit", "1000"]);
        h["result"]["entries"].as_array().unwrap().len()
    };
    let logged = entries(&p);
    let v = p.ok(&["net", "add", "breakout", "SPARE", "--dry-run"]);
    assert_eq!(v["dry_run"], json!(true), "{v}");
    assert_eq!((files(&p.direct), files(&p.daemon)), before);
    assert_eq!(entries(&p), logged, "a dry run logs nothing");
    let (code, e) = p.both_in("board", &["netlist", "--dry-run"]);
    assert_eq!(e["error"]["code"], json!("invalid_param"), "{e}");
    assert_ne!(code, 0);
    assert_eq!(e["error"]["details"]["flag"], json!("--dry-run"));
}

/// Every file under `root` and its bytes, `.git` left out.
fn ryueda_files(root: &Path) -> std::collections::BTreeMap<String, Vec<u8>> {
    let mut out = std::collections::BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.file_name().is_some_and(|n| n == ".git") {
                continue;
            }
            if p.is_dir() {
                stack.push(p);
            } else {
                out.insert(
                    p.strip_prefix(root)
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/"),
                    fs::read(&p).unwrap(),
                );
            }
        }
    }
    out
}

/// ryueda 15.A: `undo --dry-run` answers the files undo would put back,
/// and undoes nothing.
#[test]
fn undo_runs_dry() {
    let p = Pair::breakout();
    let run = |args: &[&str]| p.run_in(&p.daemon, "board", args);
    assert_eq!(run(&["net", "add", "breakout", "SPARE"]).0, 0);
    let before = ryueda_files(&p.daemon.join("board"));
    let (code, v) = run(&["undo", "--dry-run"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["result"]["dry_run"], json!(true));
    assert!(
        v["result"]["files"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["path"].as_str().unwrap().contains("nets/")),
        "{v}"
    );
    assert_eq!(ryueda_files(&p.daemon.join("board")), before);
    // Nothing was undone: the real undo still has its entry to take.
    let (code, u) = run(&["undo"]);
    assert_eq!(code, 0, "{u}");
    assert_ne!(ryueda_files(&p.daemon.join("board")), before);
}

/// ryueda 15.A: a library write that moves a board's DRC answers each
/// board's delta in `checks.boards`; any write answers `checks`.
#[test]
fn writes_answer_checks_for_every_board() {
    let p = Pair::breakout();
    p.ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
    ]);
    p.ok(&["board", "place", "main", "R1", "--at", "10,10"]);
    let v = p.ok(&[
        "footprint",
        "edit",
        "r_0402",
        "--description",
        "checked",
        "--dry-run",
    ]);
    let boards = v["checks"]["boards"].as_array().unwrap();
    assert_eq!(boards.len(), 1, "{v}");
    assert_eq!(boards[0]["board"], json!("board/main"));
    assert!(boards[0]["drc"]["errors"].is_number(), "{v}");
    let n = p.ok(&["rail", "add", "SPARE", "--id", "spare"]);
    assert!(n["checks"]["boards"].is_array(), "{n}");
}

/// ryueda 15.A: a dry design write answers each design's ERC delta.
#[test]
fn dry_design_writes_answer_the_erc_delta() {
    let p = Pair::breakout();
    let v = p.ok(&["disconnect", "breakout/r1/1", "--dry-run"]);
    let erc = v["checks"]["erc"].as_array().unwrap();
    assert_eq!(erc.len(), 1, "{v}");
    assert_eq!(erc[0]["design"], json!("board"));
    assert!(
        erc[0]["added"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["code"] == "pin_unconnected"),
        "{v}"
    );
    assert!(erc[0]["errors"].is_number(), "{v}");
    // A real write doesn't compute ERC.
    let w = p.ok(&["rail", "add", "SPARE", "--id", "spare"]);
    assert!(w["checks"].get("erc").is_none(), "{w}");
}

/// Every write ryueda has (`Request::mutates`), each run once with
/// --dry-run against one fixture (ryueda 15.A): a write whose fixture is
/// another test's names that test, which dry-runs the write's own words
/// (`lib pin … --dry-run`) in one statement.
enum Dry {
    Run(&'static [&'static str]),
    /// Another test, and the command words it dry-runs.
    Covered(&'static str, &'static [&'static str]),
    /// No fixture here reaches it; why its dry run is safe anyway.
    Structural(&'static str),
}

const WRITES: &[(&str, Dry)] = &[
    (
        "lib.add",
        Dry::Covered("lib_add_and_doctor_repair_run_dry", &["lib", "add"]),
    ),
    (
        "lib.pin",
        Dry::Covered(
            "a_design_places_a_sibling_librarys_components_by_label",
            &["lib", "pin"],
        ),
    ),
    (
        "lib.update",
        Dry::Covered(
            "a_library_in_another_repository_is_fetched_pinned_updated_and_refused_when_rewritten",
            &["lib", "update"],
        ),
    ),
    (
        "doctor.repair",
        Dry::Covered("lib_add_and_doctor_repair_run_dry", &["doctor", "--repair"]),
    ),
    (
        "merge.resolve",
        Dry::Covered(
            "merge_resolve_previews_its_boards_drc",
            &["merge", "resolve"],
        ),
    ),
    (
        "project.edit",
        Dry::Run(&["project", "edit", "--fit", "false"]),
    ),
    (
        "symbol.create",
        Dry::Run(&["symbol", "create", "Spare", "--id", "spare"]),
    ),
    (
        "symbol.edit",
        Dry::Run(&["symbol", "edit", "r", "--name", "Resistor"]),
    ),
    (
        "symbol.delete",
        Dry::Run(&["symbol", "delete", "spare_sym"]),
    ),
    (
        "footprint.create",
        Dry::Run(&["footprint", "create", "Spare", "--id", "spare"]),
    ),
    (
        "footprint.edit",
        Dry::Run(&["footprint", "edit", "r_0402", "--description", "d"]),
    ),
    (
        "footprint.delete",
        Dry::Run(&["footprint", "delete", "spare_fp"]),
    ),
    (
        "libcomp.create",
        Dry::Run(&[
            "libcomp",
            "create",
            "R 1k",
            "--symbol",
            "r",
            "--footprints",
            r#"[{"footprint": "r_0402"}]"#,
            "--prefix",
            "R",
            "--value",
            "1k",
        ]),
    ),
    (
        "libcomp.edit",
        Dry::Run(&["libcomp", "edit", "r_4k7", "--description", "d"]),
    ),
    (
        "libcomp.sim.set",
        Dry::Run(&["libcomp", "sim", "set", "r_4k7", "--builtin", "r"]),
    ),
    (
        "libcomp.sim.clear",
        Dry::Run(&["libcomp", "sim", "clear", "r_4k7"]),
    ),
    (
        "libcomp.si.set",
        Dry::Run(&[
            "libcomp", "si", "set", "r_4k7", "thru.s2p", "--port", "1:a", "--port", "2:b",
        ]),
    ),
    (
        "libcomp.si.clear",
        Dry::Run(&["libcomp", "si", "clear", "c_1u"]),
    ),
    (
        "libcomp.delete",
        Dry::Run(&["libcomp", "delete", "spare_lc"]),
    ),
    (
        "import.kicad",
        Dry::Covered("kicad_import_from_the_cli", &["import", "kicad"]),
    ),
    (
        "import.altium",
        Dry::Covered("altium_import_from_the_cli", &["import", "altium"]),
    ),
    (
        "import.forget",
        Dry::Covered(
            "importing_a_kicad_project_from_the_cli",
            &["import", "forget"],
        ),
    ),
    (
        "import.design",
        Dry::Covered(
            "importing_a_kicad_project_from_the_cli",
            &["import", "design"],
        ),
    ),
    (
        "import.update",
        Dry::Covered(
            "a_kicad_import_updates_keeping_our_edits",
            &["import", "update"],
        ),
    ),
    ("rail.add", Dry::Run(&["rail", "add", "SPARE"])),
    (
        "rail.edit",
        Dry::Run(&["rail", "edit", "vin", "--voltage", "6 V"]),
    ),
    (
        "tag",
        Dry::Run(&["tag", "r1", "--block", "breakout", "--add", "pullup"]),
    ),
    ("annotate", Dry::Run(&["annotate", "board"])),
    (
        "annotate.lock",
        Dry::Run(&["annotate", "lock", "R1", "--design", "board"]),
    ),
    (
        "annotate.unlock",
        Dry::Run(&["annotate", "unlock", "R1", "--design", "board"]),
    ),
    (
        "style.set",
        Dry::Run(&["style", "set", "r2", "--block", "breakout", "colour=accent"]),
    ),
    (
        "style.unset",
        Dry::Run(&["style", "unset", "r1", "--block", "breakout", "colour"]),
    ),
    (
        "style.rule",
        Dry::Run(&["style", "rule", "add", "kind=component", "colour=accent"]),
    ),
    (
        "style.palette",
        Dry::Run(&["style", "palette", "set", "accent", "#ff0000/#ff8888"]),
    ),
    ("rail.delete", Dry::Run(&["rail", "delete", "spare_rail"])),
    (
        "class.add",
        Dry::Run(&["class", "add", "Fast", "--id", "fast"]),
    ),
    (
        "class.edit",
        Dry::Run(&["class", "edit", "slow", "--description", "d"]),
    ),
    ("class.delete", Dry::Run(&["class", "delete", "slow"])),
    (
        "design.create",
        Dry::Run(&[
            "design", "create", "Two", "--root", "breakout", "--id", "two",
        ]),
    ),
    (
        "design.edit",
        Dry::Run(&["design", "edit", "board", "--name", "Board"]),
    ),
    (
        "design.delete",
        Dry::Run(&["design", "delete", "spare_design"]),
    ),
    (
        "preset.create",
        Dry::Run(&["preset", "create", "mine", "--from", "jlc-2l"]),
    ),
    (
        "preset.edit",
        Dry::Run(&["preset", "edit", "kept", "clearance_nm=200000"]),
    ),
    ("preset.delete", Dry::Run(&["preset", "delete", "kept"])),
    (
        "sim.create",
        Dry::Run(&[
            "sim", "create", "T", "--design", "board", "--ground", "rail:gnd", "--id", "t2",
        ]),
    ),
    (
        "sim.edit",
        Dry::Run(&["sim", "edit", "t1", "--name", "T one"]),
    ),
    ("sim.delete", Dry::Run(&["sim", "delete", "t1"])),
    (
        "review.record.add",
        Dry::Run(&["review", "record", "add", "--design", "board", "--id", "r2"]),
    ),
    (
        "review.record.finding",
        Dry::Run(&[
            "review",
            "record",
            "finding",
            "r1",
            "--code",
            "review_note",
            "--ref",
            "breakout/r2",
            "--message",
            "another",
        ]),
    ),
    (
        "review.record.close",
        Dry::Run(&["review", "record", "resolve", "r1", "{finding}"]),
    ),
    (
        "board.create",
        Dry::Run(&[
            "board", "create", "Two", "--design", "board", "--rect", "30,20", "--id", "two",
        ]),
    ),
    (
        "board.rules.set",
        Dry::Run(&["board", "rules", "set", "main", "clearance=0.2mm"]),
    ),
    (
        "board.rules.unset",
        Dry::Run(&["board", "rules", "unset", "main", "track_width"]),
    ),
    (
        "board.rules.add",
        Dry::Run(&[
            "board",
            "rules",
            "add",
            "main",
            "dry",
            "--scope",
            r#"{"part":"R2"}"#,
            "--priority",
            "6",
            "clearance=0.2mm",
        ]),
    ),
    (
        "board.rules.edit",
        Dry::Run(&["board", "rules", "edit", "main", "sr", "--priority", "7"]),
    ),
    (
        "board.rules.remove",
        Dry::Run(&["board", "rules", "remove", "main", "sr"]),
    ),
    (
        "board.rules.severity",
        Dry::Run(&["board", "rules", "severity", "main", "silk_ref_overlap=off"]),
    ),
    (
        "board.waive",
        Dry::Run(&["board", "waive", "main", "{board_finding}", "--reason", "r"]),
    ),
    (
        "board.waive_import",
        Dry::Covered(
            "the_sources_carried_findings_are_waived_from_the_import",
            &["board", "waive", "--from-import"],
        ),
    ),
    (
        "board.group.move",
        Dry::Run(&["board", "group", "move", "main", "sense", "--by", "1,0"]),
    ),
    (
        "board.keepout.add",
        Dry::Run(&[
            "board",
            "keepout",
            "add",
            "main",
            "--rect",
            "1,15,3,18",
            "--keep",
            "tracks",
        ]),
    ),
    (
        "board.si.channel.add",
        Dry::Run(&[
            "board", "si", "channel", "add", "main", "--net", "{net}", "--from", "R1/2", "--to",
            "R2/2",
        ]),
    ),
    (
        "board.si.channel.edit",
        Dry::Run(&[
            "board",
            "si",
            "channel",
            "edit",
            "main",
            "c1",
            "--to-termination",
            "75ohm",
        ]),
    ),
    (
        "board.si.channel.delete",
        Dry::Run(&["board", "si", "channel", "delete", "main", "c1"]),
    ),
    (
        "board.text.add",
        Dry::Run(&[
            "board", "text", "add", "main", "--layer", "silk.top", "--at", "5,5", "--text", "HI",
        ]),
    ),
    (
        "board.drawing.add",
        Dry::Run(&["board", "drawing", "add", "main", "--ops", "{drawing_ops}"]),
    ),
    (
        "board.drawing.edit",
        Dry::Run(&[
            "board",
            "drawing",
            "edit",
            "main",
            "{drawing}",
            "--ops",
            r#"{"text": "HO"}"#,
        ]),
    ),
    (
        "board.drawing.delete",
        Dry::Run(&["board", "drawing", "delete", "main", "{drawing}"]),
    ),
    (
        "board.document.create",
        Dry::Covered(
            "the_bucks_fabrication_document_from_the_cli",
            &["board", "document", "create"],
        ),
    ),
    (
        "board.document.edit",
        Dry::Covered(
            "the_bucks_fabrication_document_from_the_cli",
            &["board", "document", "edit"],
        ),
    ),
    (
        "board.document.layout",
        Dry::Covered(
            "the_bucks_fabrication_document_from_the_cli",
            &["board", "document", "layout"],
        ),
    ),
    (
        "board.document.rename",
        Dry::Covered(
            "the_bucks_fabrication_document_from_the_cli",
            &["board", "document", "rename"],
        ),
    ),
    (
        "board.document.delete",
        Dry::Covered(
            "the_bucks_fabrication_document_from_the_cli",
            &["board", "document", "delete"],
        ),
    ),
    (
        "board.keepout.edit",
        Dry::Run(&["board", "keepout", "edit", "main", "k1", "--keep", "vias"]),
    ),
    (
        "board.keepout.delete",
        Dry::Run(&["board", "keepout", "delete", "main", "k1"]),
    ),
    (
        "board.room.add",
        Dry::Run(&[
            "board",
            "room",
            "add",
            "main",
            "--rect",
            "1,1,5,5",
            "--parts",
            r#"{"part": "U*"}"#,
        ]),
    ),
    (
        "board.room.edit",
        Dry::Run(&["board", "room", "edit", "main", "r1", "--strict"]),
    ),
    (
        "board.room.delete",
        Dry::Run(&["board", "room", "delete", "main", "r1"]),
    ),
    (
        "board.pour.add",
        Dry::Run(&[
            "board", "pour", "add", "main", "--net", "rail:gnd", "--layer", "top", "--whole",
        ]),
    ),
    (
        "board.pour.edit",
        Dry::Run(&["board", "pour", "edit", "main", "p1", "--priority", "2"]),
    ),
    (
        "board.pour.delete",
        Dry::Run(&["board", "pour", "delete", "main", "p1"]),
    ),
    (
        "board.group.flip",
        Dry::Run(&["board", "group", "flip", "main", "sense"]),
    ),
    (
        "board.edit",
        Dry::Run(&["board", "edit", "main", "--name", "Main board"]),
    ),
    (
        "board.envelope.apply",
        Dry::Run(&["board", "envelope", "apply", "main", "{envelope}"]),
    ),
    (
        "board.envelope.detach",
        Dry::Run(&["board", "envelope", "detach", "env"]),
    ),
    ("board.delete", Dry::Run(&["board", "delete", "main"])),
    (
        "board.place",
        Dry::Run(&["board", "place", "main", "C1", "--at", "5,15"]),
    ),
    (
        "board.unplace",
        Dry::Run(&["board", "unplace", "main", "R2"]),
    ),
    (
        "board.route",
        Dry::Run(&[
            "board",
            "route",
            "main",
            "--net",
            "{net}",
            "--from",
            "R1/2",
            "--to",
            "via/v1",
            "--through",
            "18,16",
        ]),
    ),
    (
        "board.pair",
        Dry::Covered(
            "a_pair_is_routed_coupled_with_its_fan_outs",
            &["board", "pair"],
        ),
    ),
    (
        "board.tune",
        Dry::Structural(
            "needs a net routed pad to pad, which the breakout's nets aren't here; tune certifies through routecmd::certify, which commits as every write does, so the dry run previews it (determinism's board.route.tune covers the write)",
        ),
    ),
    (
        "board.track.drag",
        Dry::Run(&["board", "track", "drag", "main", "t1", "--by", "0,1"]),
    ),
    (
        "board.via.move",
        Dry::Run(&["board", "via", "move", "main", "v1", "--to", "25,16"]),
    ),
    (
        "board.track.add",
        Dry::Run(&[
            "board", "track", "add", "main", "--net", "{net}", "--layer", "bottom", "--path",
            "12,2", "14,2",
        ]),
    ),
    (
        "board.track.edit",
        Dry::Run(&["board", "track", "edit", "main", "t1", "--width", "0.3mm"]),
    ),
    (
        "board.track.delete",
        Dry::Run(&["board", "track", "delete", "main", "t1"]),
    ),
    (
        "board.via.add",
        Dry::Run(&[
            "board", "via", "add", "main", "--net", "{net}", "--at", "26,3",
        ]),
    ),
    (
        "board.via.edit",
        Dry::Run(&["board", "via", "edit", "main", "v1", "--lock"]),
    ),
    (
        "board.via.delete",
        Dry::Run(&["board", "via", "delete", "main", "v1"]),
    ),
    (
        "board.hole.add",
        Dry::Run(&[
            "board", "hole", "add", "main", "--at", "28,3", "--drill", "1mm",
        ]),
    ),
    (
        "board.hole.delete",
        Dry::Run(&["board", "hole", "delete", "main", "h1"]),
    ),
    (
        "block.create",
        Dry::Run(&["block", "create", "Spare", "--id", "spare"]),
    ),
    (
        "block.edit",
        Dry::Run(&["block", "edit", "sensor", "--description", "d"]),
    ),
    (
        "block.delete",
        Dry::Run(&["block", "delete", "spare_block2"]),
    ),
    (
        "harness.create",
        Dry::Run(&[
            "harness", "create", "spi", "--name", "SPI", "--member", "SCK:net",
        ]),
    ),
    (
        "harness.edit",
        Dry::Covered("harness_commands", &["harness", "edit"]),
    ),
    (
        "harness.remove",
        Dry::Covered("harness_commands", &["harness", "remove"]),
    ),
    (
        "component.add",
        Dry::Run(&["component", "add", "breakout", "--of", "r_4k7"]),
    ),
    (
        "component.edit",
        Dry::Run(&["component", "edit", "breakout/r1", "--value", "10k"]),
    ),
    (
        "component.delete",
        Dry::Run(&["component", "delete", "breakout/r2"]),
    ),
    (
        "connect",
        Dry::Run(&["connect", "breakout/r1/1", "rail:gnd"]),
    ),
    ("disconnect", Dry::Run(&["disconnect", "breakout/r1/1"])),
    ("nc", Dry::Run(&["nc", "breakout/r1/1"])),
    ("net.add", Dry::Run(&["net", "add", "breakout", "SPARE"])),
    (
        "net.edit",
        Dry::Run(&["net", "edit", "{block_net}", "--class", "slow"]),
    ),
    (
        "net.rename",
        Dry::Run(&["net", "rename", "{block_net}", "SDA2"]),
    ),
    ("net.join", Dry::Run(&["net", "join", "{spare_net}", "scl"])),
    ("net.delete", Dry::Run(&["net", "delete", "{spare_net}"])),
    (
        "instance.add",
        Dry::Run(&["instance", "add", "breakout", "--of", "spare_block"]),
    ),
    (
        "instance.edit",
        Dry::Run(&["instance", "edit", "{instance}", "--suffix", "_B"]),
    ),
    (
        "instance.delete",
        Dry::Run(&["instance", "delete", "{instance}"]),
    ),
    (
        "erc.waive",
        Dry::Run(&["erc", "waive", "{erc_finding}", "--reason", "r"]),
    ),
    (
        "erc.configure",
        Dry::Run(&["erc", "configure", "--severity", "pin_unconnected=warning"]),
    ),
    (
        "lint.configure",
        Dry::Run(&["lint", "configure", "--prefer", "resistor=iec"]),
    ),
    (
        "lint.rule.add",
        Dry::Run(&[
            "lint",
            "rule",
            "add",
            "--id",
            "dry",
            "--what",
            "w",
            "--select",
            "kind=net",
            "--require",
            r#"{"name":"*"}"#,
        ]),
    ),
    (
        "lint.rule.edit",
        Dry::Run(&[
            "lint",
            "rule",
            "edit",
            "project:spare_rule",
            "--weight",
            "3",
        ]),
    ),
    (
        "lint.rule.remove",
        Dry::Run(&["lint", "rule", "remove", "project:spare_rule"]),
    ),
    ("standards.set", Dry::Run(&["standards", "set", "{}"])),
    (
        "parts.configure",
        Dry::Run(&["parts", "configure", "--build-quantity", "10"]),
    ),
    ("pdm.init", Dry::Run(&["pdm", "init"])),
    ("pdm.new_id", Dry::Run(&["pdm", "new-id"])),
    (
        "pdm.configure",
        Dry::Run(&["pdm", "configure", "--revisions", "numeric"]),
    ),
    (
        "props.set",
        Dry::Run(&["props", "set", "board", "description=a breakout"]),
    ),
    (
        "release.propose",
        Dry::Covered(
            "a_design_releases_with_its_results",
            &["release", "propose"],
        ),
    ),
    (
        "release.obsolete",
        Dry::Structural(
            "needs an official release on the release branch, which no CLI fixture makes; it writes only through pdm::write (write::commit), so the dry run previews it as every write",
        ),
    ),
    ("layout", Dry::Run(&["layout", "--design", "board"])),
    (
        "layout.place",
        Dry::Run(&["place", "breakout", "near R1 R2"]),
    ),
    (
        "board.fanout",
        Dry::Run(&["board", "fanout", "main", "C1", "--net", "rail:gnd"]),
    ),
    (
        "board.unroute",
        Dry::Run(&["board", "unroute", "main", "--net", "{net}"]),
    ),
    (
        "board.swap",
        Dry::Run(&["board", "swap", "main", "R1", "--of", "r_4k7"]),
    ),
    (
        "comment.add",
        Dry::Run(&["comment", "add", "--text", "look here", "breakout/r1"]),
    ),
    (
        "comment.reply",
        Dry::Run(&["comment", "reply", "cm1", "--text", "agreed"]),
    ),
    ("comment.claim", Dry::Run(&["comment", "claim", "cm1"])),
    (
        "comment.resolve",
        Dry::Run(&["comment", "resolve", "cm1", "--note", "done"]),
    ),
    (
        "comment.reject",
        Dry::Run(&["comment", "reject", "cm1", "--note", "no"]),
    ),
    ("comment.reopen", Dry::Run(&["comment", "reopen", "cm2"])),
    (
        "comment.edit",
        Dry::Run(&["comment", "edit", "cm1", "--text", "look there"]),
    ),
    ("comment.delete", Dry::Run(&["comment", "delete", "cm1"])),
    ("comment.apply", Dry::Run(&["comment", "apply", "cs"])),
    (
        "assuming",
        Dry::Structural(
            "--assume marks a write made, so --assume with --dry-run is refused by design (cli::assuming); the write it wraps dry-runs on its own, and in a real write its probe and marks run inside the staged dry run",
        ),
    ),
    (
        "batch",
        Dry::Covered("a_batch_is_one_entry_and_one_undo", &["batch"]),
    ),
    ("undo", Dry::Run(&["undo"])),
    ("redo", Dry::Run(&["redo"])),
];

/// ryueda 15.A: every write runs dry: it answers `dry_run` and `checks`,
/// writes no byte and logs nothing. A write without an entry fails.
#[test]
fn every_write_dry_runs() {
    let p = Pair::breakout();
    let top = p.direct.clone();
    let run = |args: &[&str]| p.run_in(&top, "board", args);
    let ok = |args: &[&str]| {
        let (c, v) = run(args);
        assert_eq!(c, 0, "fixture {args:?}: {v}");
        v["result"].clone()
    };
    // The fixture: a board with two parts, a track, a via, a pour, a
    // keepout, a hole, a group, a drawing and a channel; a class, a
    // preset, a testbench, a review with a finding; and the spares the
    // deletes take.
    ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
    ]);
    ok(&["board", "place", "main", "R1", "--at", "10,10"]);
    ok(&["board", "place", "main", "R2", "--at", "20,10"]);
    ok(&[
        "lint",
        "rule",
        "add",
        "--id",
        "spare_rule",
        "--what",
        "w",
        "--select",
        "kind=net",
        "--require",
        r#"{"name":"*"}"#,
    ]);
    let pads = ok(&["board", "show", "main", "--pads"])["pads"].clone();
    let net = pads
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["reference"] == "main:R1/2")
        .unwrap()["net"]
        .as_str()
        .unwrap()
        .to_owned();
    ok(&[
        "board", "track", "add", "main", "--net", &net, "--layer", "top", "--path", "R1/2",
        "15,13", "21,13", "R2/2", "--id", "t1",
    ]);
    ok(&[
        "board", "via", "add", "main", "--net", &net, "--at", "25,15", "--id", "v1",
    ]);
    ok(&[
        "board", "pour", "add", "main", "--net", "rail:gnd", "--layer", "bottom", "--whole",
        "--id", "p1",
    ]);
    ok(&[
        "board",
        "keepout",
        "add",
        "main",
        "--rect",
        "1,15,3,18",
        "--keep",
        "tracks",
        "--id",
        "k1",
    ]);
    // A room over the whole board, holding every part (ryueda 16.E).
    ok(&[
        "board",
        "room",
        "add",
        "main",
        "--rect",
        "0,0,30,20",
        "--parts",
        r#"{"part": "*"}"#,
        "--id",
        "r1",
    ]);
    ok(&[
        "board", "hole", "add", "main", "--at", "28,18", "--drill", "1mm", "--id", "h1",
    ]);
    let text = ok(&[
        "board", "text", "add", "main", "--layer", "silk.top", "--at", "5,5", "--text", "HI",
    ]);
    let drawing = text["drawings"][0]["id"]
        .as_str()
        .or(text["id"].as_str())
        .unwrap_or("")
        .to_owned();
    ok(&[
        "board", "si", "channel", "add", "main", "--net", &net, "--from", "R1/2", "--to", "R2/2",
        "--id", "c1",
    ]);
    ok(&["class", "add", "Slow", "--id", "slow"]);
    // Comments: an open one, a resolved one to reopen, and a request
    // carrying a suggestion to apply.
    ok(&[
        "comment",
        "add",
        "--text",
        "check R1",
        "breakout/r1",
        "--id",
        "cm1",
    ]);
    ok(&[
        "comment",
        "add",
        "--text",
        "old",
        "breakout/r2",
        "--id",
        "cm2",
    ]);
    ok(&["comment", "resolve", "cm2", "--note", "done"]);
    // A Touchstone file, the c_1u bound to it, and a board with an
    // envelope to detach.
    p.write(
        "board/library/touchstone/thru.s2p",
        "! a matched through\n# GHz S MA R 50\n1 0 0 1 -36 1 -36 0 0\n2 0 0 1 -72 1 -72 0 0\n",
    );
    ok(&[
        "libcomp", "si", "set", "c_1u", "thru.s2p", "--port", "1:a", "--port", "2:b",
    ]);
    let envelope = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/envelope/plate.envelope.json")
        .to_string_lossy()
        .into_owned();
    ok(&[
        "board", "create", "Env", "--design", "board", "--rect", "60,40", "--id", "env",
    ]);
    ok(&["board", "envelope", "apply", "env", &envelope]);
    // A repository with a commit, for pdm new-id.
    let git = |args: &[&str]| {
        let st = std::process::Command::new("git")
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .current_dir(&top)
            .output()
            .unwrap();
        assert!(st.status.success(), "git {args:?}: {st:?}");
    };
    fs::remove_dir_all(top.join(".git")).unwrap();
    git(&["init", "-q"]);
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "fixture"]);
    ok(&["preset", "create", "kept", "--from", "jlc-2l"]);
    // A scoped rule for `board rules edit` and `remove` (ryueda 16.A).
    ok(&[
        "board",
        "rules",
        "add",
        "main",
        "sr",
        "--scope",
        r#"{"part":"R1"}"#,
        "--priority",
        "5",
        // Inert: the preset's own minimum, so no other entry's write moves.
        "track_width=0.1mm",
    ]);
    ok(&[
        "sim", "create", "T", "--design", "board", "--ground", "rail:gnd", "--id", "t1",
    ]);
    ok(&["review", "record", "add", "--design", "board", "--id", "r1"]);
    let f = ok(&[
        "review",
        "record",
        "finding",
        "r1",
        "--code",
        "review_note",
        "--ref",
        "breakout/r1",
        "--message",
        "m",
    ]);
    let finding = f["finding"].as_str().unwrap_or("").to_owned();
    ok(&["symbol", "create", "Spare", "--id", "spare_sym"]);
    ok(&["footprint", "create", "Spare", "--id", "spare_fp"]);
    ok(&[
        "libcomp",
        "create",
        "Spare",
        "--symbol",
        "r",
        "--footprints",
        r#"[{"footprint": "r_0402"}]"#,
        "--prefix",
        "R",
        "--id",
        "spare_lc",
    ]);
    ok(&["rail", "add", "SPARE_RAIL", "--id", "spare_rail"]);
    ok(&["block", "create", "Spare", "--id", "spare_block"]);
    ok(&["block", "create", "Spare 2", "--id", "spare_block2"]);
    // The sensor's parts placed: its instance is a group.
    ok(&[
        "board", "place", "main", "U1", "--at", "5,15", "--group", "sense",
    ]);
    ok(&[
        "board", "place", "main", "C1", "--at", "8,15", "--group", "sense",
    ]);
    // A palette colour and an override, for style's set and unset.
    ok(&["style", "palette", "set", "accent", "#ff0000/#ff8888"]);
    ok(&["style", "set", "r1", "--block", "breakout", "colour=accent"]);
    // A pin off its net: an ERC finding to waive.
    ok(&["disconnect", "breakout/r2/1"]);
    ok(&[
        "design",
        "create",
        "Spare",
        "--root",
        "spare_block",
        "--id",
        "spare_design",
    ]);
    let spare_net = ok(&["net", "add", "breakout", "SPARE_NET", "--id", "spare_net"])["net"]["id"]
        .as_str()
        .map(|i| format!("breakout/{i}"))
        .unwrap_or_else(|| "breakout/spare_net".into());
    let inst = ok(&[
        "instance",
        "add",
        "breakout",
        "--of",
        "spare_block",
        "--id",
        "i9",
    ]);
    let _ = inst;
    let instance = "breakout/i9".to_owned();
    let block_net = "breakout/scl".to_owned();
    let (_, e) = run(&["erc"]);
    let erc = if e["ok"] == json!(true) {
        e["result"].clone()
    } else {
        e["error"]["details"]["report"].clone()
    };
    let erc_finding = erc["designs"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|d| d["findings"].as_array().unwrap().iter())
        .find_map(|f| f["id"].as_str())
        .unwrap_or("")
        .to_owned();
    // `board drc` fails its check on an error; its report is the same.
    let (_, d) = run(&["board", "drc", "main"]);
    let drc = if d["ok"] == json!(true) {
        d["result"].clone()
    } else {
        d["error"]["details"]["report"].clone()
    };
    let board_finding = drc["findings"]
        .as_array()
        .and_then(|a| a.iter().find(|f| f["code"] != "net_short"))
        .and_then(|f| f["id"].as_str())
        .unwrap_or("")
        .to_owned();
    let drawing_ops = r#"[{"layer": "silk.top", "type": "line", "start": [1000000, 1000000], "end": [2000000, 1000000], "width_nm": 150000}]"#;
    let fill = |a: &str| -> String {
        a.replace("{net}", &net)
            .replace("{finding}", &finding)
            .replace("{board_finding}", &board_finding)
            .replace("{drawing}", &drawing)
            .replace("{drawing_ops}", drawing_ops)
            .replace("{block_net}", &block_net)
            .replace("{spare_net}", &spare_net)
            .replace("{instance}", &instance)
            .replace("{erc_finding}", &erc_finding)
            .replace("{envelope}", &envelope)
    };
    // The undo and redo entries: a change to undo, then one undone.
    // Last, so its suggestion's revisions are the fixture's.
    ok(&[
        "comment",
        "add",
        "--text",
        "add a net",
        "--request",
        "--suggest",
        r#"{"method": "net.add", "params": {"block": "breakout", "name": "SUGGESTED"}}"#,
        "--id",
        "cs",
        "breakout/r1",
    ]);
    let mut failed = Vec::new();
    let before = ryueda_files(&top.join("board"));
    for (method, dry) in WRITES {
        let Dry::Run(args) = dry else { continue };
        if matches!(*method, "undo" | "redo") {
            continue;
        }
        let mut a: Vec<String> = args.iter().map(|x| fill(x)).collect();
        a.push("--dry-run".into());
        let a: Vec<&str> = a.iter().map(String::as_str).collect();
        let (c, v) = run(&a);
        let why = if c != 0 {
            Some(format!("refused: {}", v["error"]))
        } else if v["result"]["dry_run"] != json!(true) {
            Some("no dry_run in the answer".into())
        } else if !v["result"]["checks"]["boards"].is_array() {
            Some("no checks.boards".into())
        } else if ryueda_files(&top.join("board")) != before {
            Some("wrote files".into())
        } else {
            None
        };
        if let Some(w) = why {
            failed.push(format!("{method} {a:?}: {w}"));
        }
    }
    // Undo and redo, through the daemon, where the log is.
    let d = &p.daemon;
    let (c, _) = p.run_in(d, "board", &["net", "add", "breakout", "UNDONE"]);
    assert_eq!(c, 0);
    let entries = |p: &Pair| {
        let (_, h) = p.run_in(&p.daemon, "board", &["history", "--limit", "1000"]);
        h["result"]["entries"].as_array().unwrap().len()
    };
    for (method, args) in [
        ("undo", ["undo", "--dry-run"]),
        ("redo", ["redo", "--dry-run"]),
    ] {
        if method == "redo" {
            assert_eq!(p.run_in(d, "board", &["undo"]).0, 0);
        }
        let files = ryueda_files(&d.join("board"));
        let logged = entries(&p);
        let (c, v) = p.run_in(d, "board", &args);
        if c != 0 || v["result"]["dry_run"] != json!(true) {
            failed.push(format!("{method}: {v}"));
        } else if ryueda_files(&d.join("board")) != files || entries(&p) != logged {
            failed.push(format!("{method}: wrote or logged"));
        }
    }
    assert!(
        failed.is_empty(),
        "{} write(s) don't run dry:\n{}",
        failed.len(),
        failed.join("\n")
    );
}

/// ryueda 15.B: a batch from a file, both ways: one change, one entry,
/// one undo; its dry run writes nothing; a refusal names its op.
#[test]
fn a_batch_is_one_entry_and_one_undo() {
    let p = Pair::breakout();
    let ops = r#"{"method":"net.add","params":{"block":"breakout","name":"SPARE1","id":"spare1"}}
{"method":"net.add","params":{"block":"breakout","name":"SPARE2","id":"spare2"}}
{"method":"rail.edit","params":{"rail":"vin","name":"VBUS"}}
"#;
    p.write("board/ops.jsonl", ops);
    let files = |top: &Path| ryueda_files(&top.join("board"));
    let before = (files(&p.direct), files(&p.daemon));
    let v = p.ok(&["batch", "ops.jsonl", "--dry-run"]);
    assert_eq!(v["dry_run"], json!(true), "{v}");
    assert_eq!((files(&p.direct), files(&p.daemon)), before);
    let v = p.ok(&["batch", "ops.jsonl"]);
    assert_eq!(v["ops"].as_array().unwrap().len(), 3, "{v}");
    assert!(v["revision"].is_string(), "{v}");
    let run = |args: &[&str]| p.run_in(&p.daemon, "board", args);
    let (_, h) = run(&["history", "--limit", "1"]);
    assert_eq!(h["result"]["entries"][0]["method"], json!("batch"), "{h}");
    assert_eq!(run(&["undo"]).0, 0);
    assert_eq!(files(&p.daemon), before.1);
    // A refusal names its op and writes nothing.
    p.write(
        "board/bad.json",
        r#"[{"method":"net.add","params":{"block":"breakout","name":"X","id":"x"}},
            {"method":"net.add","params":{"block":"nope","name":"Y"}}]"#,
    );
    let e = p.fails(&["batch", "bad.json"], "not_found", 1);
    assert_eq!(e["details"]["op"], json!(1), "{e}");
    assert!(!p.direct.join("board/blocks/breakout/nets/x.json").exists());
}

/// ryueda 15.B: a batch is judged on its end state. A via moved onto
/// another net's track and moved back passes; left there, the batch is
/// refused (`route_blocked`, `op: null`), unless --allow-errors.
#[test]
fn a_batch_is_judged_on_its_end_state() {
    let p = Pair::breakout();
    for args in breakout_board::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let b = breakout_board::BOARD;
    // A via 0.3 mm from g_c3 (rail:gnd at 9.7, 1.15): their holes
    // overlap, an error the guard refuses unless it is gone by the end.
    let add = json!({"method": "board.via.add", "params": {"board": b,
        "net": "rail:gnd", "at": ["10.0", "1.15"], "id": "close"}})
    .to_string();
    let delete = json!({"method": "board.via.delete", "params": {"board": b,
        "vias": ["close"]}})
    .to_string();
    p.write("board/round.jsonl", &format!("{add}\n{delete}\n"));
    let v = p.ok(&["batch", "round.jsonl"]);
    assert!(
        v["ops"][0]["result"].get("drc").is_none(),
        "no op answers its own DRC: {v}"
    );
    p.write("board/stay.jsonl", &format!("{add}\n"));
    let e = p.fails(&["batch", "stay.jsonl"], "route_blocked", 1);
    assert_eq!(e["details"]["op"], Value::Null, "{e}");
    let v = p.ok(&["batch", "stay.jsonl", "--allow-errors"]);
    assert!(!v["allowed"].as_array().unwrap().is_empty(), "{v}");
}

/// ryueda 15.B: Ctrl+C on a long request cancels it through the daemon;
/// a batch cancelled part way writes nothing.
#[cfg(unix)]
#[test]
fn ctrl_c_cancels_a_batch_and_writes_nothing() {
    use std::io::Write;
    let p = Pair::breakout();
    let before = ryueda_files(&p.daemon.join("board"));
    let mut child = ryueda_std(&p.run)
        .current_dir(p.daemon.join("board"))
        .args(["batch", "-"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    // Many ops, so the batch is still running when the interrupt lands.
    let mut stdin = child.stdin.take().unwrap();
    for i in 0..3000 {
        writeln!(
            stdin,
            r#"{{"method":"net.add","params":{{"block":"breakout","name":"N{i}","id":"n{i}"}}}}"#
        )
        .unwrap();
    }
    drop(stdin);
    std::thread::sleep(std::time::Duration::from_millis(300));
    unsafe { libc::kill(child.id() as i32, libc::SIGINT) };
    let out = child.wait_with_output().unwrap();
    assert!(out.status.code().is_some(), "killed by the signal: {out:?}");
    let (code, v) = parse(out, &p.daemon);
    if code == 0 {
        eprintln!("skipped: the batch finished before the interrupt");
        return;
    }
    assert_eq!(v["error"]["code"], json!("cancelled"), "{v}");
    assert_eq!(code, 4, "{v}");
    assert_eq!(ryueda_files(&p.daemon.join("board")), before);
}

/// ryueda 15.B: the hidden `--print-request` prints a command's request
/// and writes nothing (the batch golden builds its ops with it).
#[test]
fn print_request_prints_and_writes_nothing() {
    let p = Pair::breakout();
    let before = ryueda_files(&p.direct.join("board"));
    let v = p.ok(&["net", "add", "breakout", "X", "--print-request"]);
    assert_eq!(v["method"], json!("net.add"), "{v}");
    assert_eq!(v["params"]["block"], json!("breakout"), "{v}");
    assert_eq!(v["params"]["name"], json!("X"), "{v}");
    assert_eq!(ryueda_files(&p.direct.join("board")), before);
}

/// #1707: a --through after a --via comes after it in the request's steps,
/// for route and for pair.
#[test]
fn through_and_via_keep_their_order() {
    let p = Pair::breakout();
    // A route names its net by --net, a pair by its first argument.
    for net in [&["--net", "SDA"][..], &["SDA"][..]] {
        let cmd = if net.len() == 2 { "route" } else { "pair" };
        let mut args = vec!["board", cmd, "main"];
        args.extend(net);
        args.extend([
            "--from",
            "R1",
            "--to",
            "R2",
            "--layer",
            "top",
            "--through",
            "1,1",
            "--via",
            "2,2",
            "--to-layer",
            "bottom",
            "--through",
            "3,3",
            "--print-request",
        ]);
        let v = p.ok(&args);
        let steps = v["params"]["ask"]["steps"].as_array().unwrap().clone();
        let kinds: Vec<&str> = steps
            .iter()
            .map(|s| {
                if s.get("via").is_some() {
                    "via"
                } else {
                    "through"
                }
            })
            .collect();
        assert_eq!(kinds, ["through", "via", "through"], "{cmd}: {v}");
    }
}

/// ryueda 15.B: a stdio session, through the daemon and in process: a
/// few hundred requests on one connection, each answered with its id in
/// order; a batch line too.
#[test]
fn a_stdio_session_answers_hundreds_of_requests_in_order() {
    let p = Pair::breakout();
    for top in [&p.daemon, &p.direct] {
        let mut lines = String::new();
        for i in 0..300 {
            lines.push_str(&format!(
                "{{\"jsonrpc\":\"2.0\",\"id\":{i},\"method\":\"net.add\",\"params\":{{\"block\":\"breakout\",\"name\":\"ST{i}\",\"id\":\"st{i}\"}}}}\n"
            ));
        }
        lines.push('\n');
        lines.push_str(r#"{"jsonrpc":"2.0","id":"b","method":"batch","params":{"ops":[{"method":"net.add","params":{"block":"breakout","name":"T","id":"t"}}]}}"#);
        lines.push('\n');
        lines.push_str(r#"{"jsonrpc":"2.0","id":"n","method":"netlist"}"#);
        lines.push('\n');
        let out = p
            .command_in(top, "board", &["session", "--stdio"])
            .write_stdin(lines)
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let answers: Vec<Value> = String::from_utf8(out.stdout)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(answers.len(), 302);
        for (i, a) in answers.iter().take(300).enumerate() {
            assert_eq!(a["id"], json!(i), "{a}");
            assert!(a["result"].is_object(), "{a}");
        }
        assert_eq!(answers[300]["id"], "b");
        assert_eq!(
            answers[300]["result"]["ops"].as_array().map(Vec::len),
            Some(1),
            "{}",
            answers[300]
        );
        assert!(answers[301]["result"].is_object(), "{}", answers[301]);
    }
}

/// Outside a project: one refusal with a null id, the CLI's exit code.
#[test]
fn a_stdio_session_outside_a_project() {
    let dir = tempfile::tempdir().unwrap();
    let out = ryueda(&dir.path().join("run"))
        .current_dir(dir.path())
        .args(["session", "--stdio"])
        .write_stdin("")
        .output()
        .unwrap();
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["id"], Value::Null);
    assert_eq!(v["error"]["data"]["code"], "project_not_found", "{v}");
    assert_ne!(out.status.code(), Some(0));
}

/// ryueda 15.B (#1592): `net edit --id` renames a net's ID everywhere it
/// is named, the board's tracks included; one change, one undo; a taken
/// ID is refused.
#[test]
fn net_edit_id_rekeys_the_net_everywhere() {
    let p = Pair::breakout();
    for args in breakout_board::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let before = ryueda_files(&p.daemon.join("board"));
    let v = p.ok(&["net", "edit", "breakout/sda", "--id", "i2c_sda"]);
    let touched: Vec<&str> = v["touched"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t.as_str().unwrap())
        .collect();
    assert!(
        touched.contains(&"blocks/breakout/nets/i2c_sda.json"),
        "{v}"
    );
    assert!(touched.iter().any(|t| t.contains("/tracks/")), "{v}");
    let files = ryueda_files(&p.daemon.join("board"));
    assert!(!files.keys().any(|k| k.ends_with("/nets/sda.json")));
    for (k, b) in &files {
        let t = String::from_utf8_lossy(b);
        assert!(
            !t.contains("\"net\": \"sda\"") && !t.contains("\"net\":\"sda\""),
            "{k} still names sda"
        );
    }
    let s = p.ok(&["board", "status", breakout_board::BOARD]);
    assert_eq!(s["nets"]["open"], 0, "the board stays routed: {s}");
    p.fails(
        &["net", "edit", "breakout/i2c_sda", "--id", "scl"],
        "duplicate_id",
        1,
    );
    assert_eq!(p.run_in(&p.daemon, "board", &["undo"]).0, 0);
    assert_eq!(ryueda_files(&p.daemon.join("board")), before);
}

/// ryueda 15.B (Q2065): an ERC waiver moves with the net it names, so the
/// finding stays waived after `net edit --id`.
#[test]
fn an_erc_waiver_follows_net_edit_id() {
    let p = Pair::breakout();
    // A pin moved to a net of its own: a net with one pin.
    p.ok_in("board", &["disconnect", "breakout/r2/1"]);
    p.ok_in("board", &["net", "add", "breakout", "SOLO", "--id", "solo"]);
    p.ok_in("board", &["connect", "breakout/r2/1", "solo"]);
    let single = |v: &Value| -> Vec<Value> {
        v["designs"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|d| d["findings"].as_array().unwrap().clone())
            .filter(|f| f["code"] == "net_single_pin")
            .collect()
    };
    let (_, e) = p.both_in("board", &["erc"]);
    let report = if e["ok"] == true {
        e["result"].clone()
    } else {
        e["error"]["details"]["report"].clone()
    };
    let f = single(&report)
        .into_iter()
        .next()
        .unwrap_or_else(|| panic!("no single-pin net: {report}"));
    let id = f["id"].as_str().unwrap().to_owned();
    // A ref is `<design>:<net>` for a net of the root block.
    let net = f["refs"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r.as_str()?.split_once(':').map(|x| x.1.to_owned()))
        .find(|n| !n.contains('/') && !n.starts_with("rail:"))
        .unwrap_or_else(|| panic!("{f}"));
    p.ok_in("board", &["erc", "waive", &id, "--reason", "known"]);
    p.ok_in(
        "board",
        &["net", "edit", &format!("breakout/{net}"), "--id", "lone"],
    );
    let (_, e) = p.both_in("board", &["erc"]);
    let report = if e["ok"] == true {
        e["result"].clone()
    } else {
        e["error"]["details"]["report"].clone()
    };
    let after = single(&report);
    assert_eq!(after.len(), 1, "{report}");
    assert!(after[0]["refs"].to_string().contains(":lone"), "{report}");
    assert!(
        after[0]["waived"].is_object(),
        "the waiver followed: {report}"
    );
}

/// ryueda 15.B (#1592): `rail edit --id` renames a rail's ID everywhere:
/// pins, the board's `rail:<id>` tracks and vias, the layout's power
/// ports; one undo; a taken ID is refused.
#[test]
fn rail_edit_id_rekeys_the_rail_everywhere() {
    let p = Pair::breakout();
    for args in breakout_board::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let before = ryueda_files(&p.daemon.join("board"));
    let v = p.ok(&["rail", "edit", "3V3", "--id", "v33"]);
    assert!(
        v["touched"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t == "rails/v33.json"),
        "{v}"
    );
    let files = ryueda_files(&p.daemon.join("board"));
    assert!(!files.contains_key("rails/v3v3.json"));
    for (k, b) in &files {
        let t = String::from_utf8_lossy(b);
        assert!(
            !t.contains("rail:v3v3") && !t.contains("\"rail\": \"v3v3\""),
            "{k}"
        );
    }
    let s = p.ok(&["board", "status", breakout_board::BOARD]);
    assert_eq!(s["nets"]["open"], 0, "{s}");
    p.fails(&["rail", "edit", "v33", "--id", "gnd"], "duplicate_id", 1);
    assert_eq!(p.run_in(&p.daemon, "board", &["undo"]).0, 0);
    assert_eq!(ryueda_files(&p.daemon.join("board")), before);
}

/// ryueda 15.B (#1592): a via and a pour move to another net in one
/// write each, judged by the guard: a via left on another net's tracks is
/// refused unless --allow-errors.
#[test]
fn via_and_pour_edit_take_a_net() {
    let p = Pair::breakout();
    for args in breakout_board::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let b = breakout_board::BOARD;
    p.ok(&["rail", "add", "GND2", "--id", "gnd2"]);
    // g_u1_1 joins GND tracks: re-netting it alone shorts them.
    let e = p.fails(
        &["board", "via", "edit", b, "g_u1_1", "--net", "rail:gnd2"],
        "route_blocked",
        1,
    );
    assert!(
        e["details"]["findings"]
            .as_array()
            .is_some_and(|f| !f.is_empty()),
        "{e}"
    );
    let v = p.ok(&[
        "board",
        "via",
        "edit",
        b,
        "g_u1_1",
        "--net",
        "rail:gnd2",
        "--allow-errors",
    ]);
    assert_eq!(v["vias"][0]["via"]["net"], "rail:gnd2", "{v}");
    p.ok(&[
        "board", "pour", "add", b, "--net", "rail:gnd", "--layer", "bottom", "--whole", "--id",
        "pg",
    ]);
    let v = p.ok(&[
        "board",
        "pour",
        "edit",
        b,
        "pg",
        "--net",
        "rail:gnd2",
        "--allow-errors",
    ]);
    assert_eq!(v["pours"][0]["pour"]["net"], "rail:gnd2", "{v}");
    p.fails(
        &["board", "via", "edit", b, "g_c1", "--net", "nope"],
        "board_net_not_found",
        1,
    );
}

/// ryueda 15.B (#1592): a rail still named by tracks is refused, naming
/// --reassign; with it, everything moves to the target and the rail
/// goes, one change, one undo.
#[test]
fn rail_delete_reassign_moves_everything_and_deletes_the_rail() {
    let p = Pair::breakout();
    for args in breakout_board::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    p.ok(&["rail", "add", "3V3B", "--id", "v3b"]);
    let e = p.fails(&["rail", "delete", "3V3"], "has_dependents", 1);
    assert!(e["message"].as_str().unwrap().contains("--reassign"), "{e}");
    let before = ryueda_files(&p.daemon.join("board"));
    let v = p.ok(&["rail", "delete", "3V3", "--reassign", "rail:3V3B"]);
    assert_eq!(v["deleted"], "rail/v3v3", "{v}");
    let files = ryueda_files(&p.daemon.join("board"));
    assert!(!files.contains_key("rails/v3v3.json"));
    assert!(files.contains_key("rails/v3b.json"));
    for (k, b) in &files {
        assert!(
            !String::from_utf8_lossy(b).contains("v3v3"),
            "{k} still names v3v3"
        );
    }
    assert_eq!(
        p.ok(&["board", "status", breakout_board::BOARD])["nets"]["open"],
        0
    );
    assert_eq!(p.run_in(&p.daemon, "board", &["undo"]).0, 0);
    assert_eq!(ryueda_files(&p.daemon.join("board")), before);
}

/// Onto a net of the one block that uses the rail: its pins move to the
/// net; onto a net of a block the rail's other users aren't in, refused.
#[test]
fn rail_delete_reassign_onto_a_net() {
    let p = Pair::breakout();
    p.ok(&["rail", "add", "AUX", "--id", "auxa"]);
    p.ok(&["disconnect", "breakout/r1/1"]);
    p.ok(&["connect", "breakout/r1/1", "rail:AUX"]);
    p.ok(&["net", "add", "breakout", "AUXN", "--id", "auxn"]);
    let v = p.ok(&["rail", "delete", "AUX", "--reassign", "breakout/auxn"]);
    assert_eq!(v["deleted"], "rail/auxa", "{v}");
    for top in [&p.direct, &p.daemon] {
        let r1 = fs::read_to_string(top.join("board/blocks/breakout/components/r1.json")).unwrap();
        assert!(r1.contains("\"auxn\""), "{r1}");
        assert!(!top.join("board/rails/auxa.json").exists());
    }
    p.ok(&["rail", "add", "AUX2", "--id", "auxb"]);
    p.ok(&["disconnect", "sensor/c1/1"]);
    p.ok(&["connect", "sensor/c1/1", "rail:AUX2"]);
    p.ok(&["disconnect", "breakout/r2/1"]);
    p.ok(&["connect", "breakout/r2/1", "rail:AUX2"]);
    let e = p.fails(
        &["rail", "delete", "AUX2", "--reassign", "breakout/auxn"],
        "invalid_param",
        1,
    );
    assert!(e["message"].as_str().unwrap().contains("sensor"), "{e}");
}

/// ryueda 15.B, #1592: the rail migration three ways. Each is one entry
/// and one undo, and leaves the board routed with no new DRC error.
#[test]
fn the_rail_migration_is_one_change_three_ways() {
    let routed = || {
        let p = Pair::breakout();
        for args in breakout_board::script() {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            p.ok(&args);
        }
        p
    };
    let b = breakout_board::BOARD;
    let errors = |p: &Pair| {
        let (_, d) = p.run_in(&p.daemon, "board", &["board", "drc", b]);
        let r = if d["ok"] == true {
            d["result"].clone()
        } else {
            d["error"]["details"]["report"].clone()
        };
        r["errors"].clone()
    };
    let check = |p: &Pair,
                 before: &std::collections::BTreeMap<String, Vec<u8>>,
                 method: &str,
                 drc: &Value| {
        let run = |args: &[&str]| p.run_in(&p.daemon, "board", args);
        let (_, h) = run(&["history"]);
        let entries = h["result"]["entries"].as_array().unwrap();
        let last = entries.last().unwrap();
        assert_eq!(last["method"], json!(method), "{h}");
        let s = p.ok(&["board", "status", b]);
        assert_eq!(s["nets"]["open"], 0, "{method}: {s}");
        assert_eq!(&errors(p), drc, "{method}: no new DRC error");
        assert_eq!(run(&["undo"]).0, 0);
        assert_eq!(
            &ryueda_files(&p.daemon.join("board")),
            before,
            "{method}: one undo"
        );
    };
    // One rekey.
    let p = routed();
    let drc = errors(&p);
    let before = ryueda_files(&p.daemon.join("board"));
    p.ok(&["rail", "edit", "3V3", "--id", "v33"]);
    check(&p, &before, "rail.edit", &drc);
    // One reassign (the new rail added first, a change of its own).
    let p = routed();
    p.ok(&["rail", "add", "3V3B", "--id", "v3b"]);
    let before = ryueda_files(&p.daemon.join("board"));
    p.ok(&["rail", "delete", "3V3", "--reassign", "rail:3V3B"]);
    check(&p, &before, "rail.delete", &drc);
    // One batch: the new rail, every pin moved, every track, via and pour
    // re-netted, the old rail deleted.
    let p = routed();
    let before = ryueda_files(&p.daemon.join("board"));
    let mut ops = vec![json!({"method": "rail.add", "params": {"name": "3V3B", "id": "v3b"}})];
    for (pin, to) in breakout::connections() {
        if to == "rail:3V3" {
            ops.push(json!({"method": "connect", "params": {"pin": pin, "net": "rail:3V3B"}}));
        }
    }
    for (path, bytes) in &before {
        let Some(rest) = path.strip_prefix(&format!("boards/{b}/")) else {
            continue;
        };
        let Some((kind, file)) = rest.split_once('/') else {
            continue;
        };
        let v: Value = serde_json::from_slice(bytes).unwrap();
        if v["net"] != "rail:v3v3" {
            continue;
        }
        let id = file.trim_end_matches(".json");
        let (method, key) = match kind {
            "tracks" => ("board.track.edit", "track"),
            "vias" => ("board.via.edit", "via"),
            "pours" => ("board.pour.edit", "pour"),
            _ => continue,
        };
        ops.push(json!({"method": method, "params": {"board": b, key: id, "net": "rail:v3b"}}));
    }
    ops.push(json!({"method": "rail.delete", "params": {"rail": "3V3"}}));
    p.write("board/migrate.json", &json!({"ops": ops}).to_string());
    let v = p.ok(&["batch", "migrate.json"]);
    assert!(v["ops"].as_array().unwrap().len() > 10, "{v}");
    std::fs::remove_file(p.daemon.join("board/migrate.json")).unwrap();
    std::fs::remove_file(p.direct.join("board/migrate.json")).unwrap();
    check(&p, &before, "batch", &drc);
}

/// ryueda 15.B: every path the CLI makes absolute is one a batch or a
/// stdio line gets made absolute too (client::PATH_PARAMS).
#[test]
fn the_clis_absolute_paths_are_the_path_params() {
    let cli = include_str!("../src/cli.rs");
    let mut fields: Vec<&str> = cli
        .lines()
        .filter(|l| l.contains("absolute(here,") || l.contains(": all("))
        .filter(|l| !l.contains("fn ") && !l.contains("let all"))
        .filter_map(|l| l.trim().split(':').next())
        .collect();
    fields.sort();
    fields.dedup();
    assert!(fields.len() >= 8, "{fields:?}");
    for f in fields {
        assert!(
            ryueda::client::PATH_PARAMS
                .iter()
                .any(|(_, ks)| ks.contains(&f)),
            "{f} is made absolute by the CLI but isn't in client::PATH_PARAMS"
        );
    }
}

/// The table names every write and nothing else, and each covering test
/// exists and runs a dry run.
#[test]
fn every_write_has_a_dry_run_entry() {
    let proto = include_str!("../src/proto.rs");
    let at = proto.find("    pub fn mutates(&self) -> bool {").unwrap();
    let body = &proto[at..at + proto[at..].find("\n    }\n").unwrap()];
    let mut renames = std::collections::BTreeMap::new();
    let lines: Vec<&str> = proto.lines().collect();
    for (i, l) in lines.iter().enumerate() {
        if let Some(r) = l.trim().strip_prefix("#[serde(rename = \"") {
            let name = r.trim_end_matches("\")]");
            if let Some(v) = lines[i + 1..]
                .iter()
                .map(|l| l.trim())
                .find(|l| !l.starts_with("///") && !l.starts_with("#["))
            {
                let variant = v.split([' ', '{', '(']).next().unwrap();
                renames.insert(variant.to_owned(), name.to_owned());
            }
        }
    }
    let mut want = std::collections::BTreeSet::new();
    for part in body.split("Request::").skip(1) {
        let v: String = part.chars().take_while(|c| c.is_alphanumeric()).collect();
        want.insert(renames[&v].clone());
    }
    let have: std::collections::BTreeSet<String> =
        WRITES.iter().map(|(m, _)| (*m).to_owned()).collect();
    assert_eq!(have, want, "WRITES against Request::mutates");
    let tests: String = std::fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests"))
        .unwrap()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "rs"))
        .map(|e| fs::read_to_string(e.path()).unwrap())
        .collect();
    let mut undry = Vec::new();
    for (m, d) in WRITES {
        if let Dry::Structural(why) = d {
            assert!(why.len() > 40, "{m}: say why its dry run is safe");
        }
        if let Dry::Covered(t, words) = d {
            let at = tests
                .find(&format!("fn {t}()"))
                .unwrap_or_else(|| panic!("{m}: no test {t}"));
            let rest = &tests[at..];
            let end = rest[1..].find("\nfn ").map_or(rest.len(), |e| e + 1);
            let body = &rest[..end];
            // The method's own words just before a --dry-run (#1730's
            // review: any --dry-run in the body was taken before).
            let dry = body.match_indices("--dry-run").any(|(i, _)| {
                let before = &body[i.saturating_sub(400)..i];
                let before = &before[before.rfind("\n\n").map_or(0, |j| j + 2)..];
                words.iter().all(|w| before.contains(&format!("\"{w}\"")))
            });
            if !dry {
                undry.push(format!("{m}: {t} doesn't dry-run {words:?}"));
            }
        }
    }
    assert!(undry.is_empty(), "{undry:#?}");
}

/// #1548: `footprint edit` and `libcomp edit` take --dry-run, answering
/// each board's DRC delta and writing nothing.
#[test]
fn library_writes_preview_their_boards_drc() {
    let p = Pair::breakout();
    p.ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
    ]);
    p.ok(&["board", "place", "main", "R1", "--at", "10,10"]);
    // 15.A: R2 beside R1, courtyards touching (drc_courtyard_overlap)
    p.ok(&[
        "board",
        "place",
        "main",
        "R2",
        "--at",
        "11.5,10",
        "--allow-errors",
    ]);
    let before = ryueda_files(&p.direct.join("board"));
    // R_0402's pads grown into the neighbour's: DRC finds it.
    let grow = r#"[{"op": "set", "pad": "p1", "size": ["1.2mm", "1.2mm"]}, {"op": "set", "pad": "p2", "size": ["1.2mm", "1.2mm"]}]"#;
    let v = p.ok(&["footprint", "edit", "r_0402", "--ops", grow, "--dry-run"]);
    assert_eq!(v["dry_run"], json!(true));
    let b = &v["checks"]["boards"][0];
    assert_eq!(b["board"], json!("board/main"), "{v}");
    assert!(!b["drc"]["added"].as_array().unwrap().is_empty(), "{v}");
    assert_eq!(ryueda_files(&p.direct.join("board")), before);
    let v = p.ok(&[
        "libcomp",
        "edit",
        "r_4k7",
        "--description",
        "checked",
        "--dry-run",
    ]);
    assert_eq!(v["dry_run"], json!(true), "{v}");
    assert_eq!(ryueda_files(&p.direct.join("board")), before);
}

/// ryueda 15.A: `lib add` and `doctor repair` take --dry-run, answer as
/// the write would, and write nothing.
#[test]
fn lib_add_and_doctor_repair_run_dry() {
    // The two folders made the same (one project ID), as `projects` makes
    // them, before the library is added.
    let p = Pair::new();
    assert_eq!(p.run_in(&p.direct, "board", &["init"]).0, 0);
    assert_eq!(p.run_in(&p.direct, "passives", &["init", "--library"]).0, 0);
    for d in ["board", "passives"] {
        for f in ["ryueda.json", ".gitattributes"] {
            let m = fs::read(p.direct.join(d).join(f)).unwrap();
            fs::write(p.daemon.join(d).join(f), m).unwrap();
        }
    }
    let before = fs::read(p.direct.join("board/ryueda.json")).unwrap();
    let v = p.ok(&["lib", "add", "passives", "../passives", "--dry-run"]);
    assert_eq!(v["dry_run"], json!(true), "{v}");
    for top in [&p.direct, &p.daemon] {
        assert_eq!(fs::read(top.join("board/ryueda.json")).unwrap(), before);
    }
    // A file doctor's repair rewrites: the manifest, not canonical.
    let loose = format!(
        "{}\n\n",
        String::from_utf8(before.clone()).unwrap().trim_end()
    );
    p.write("board/ryueda.json", &loose);
    let d = p.ok(&["doctor"]);
    let id = d["issues"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|i| i["repairs"].as_array().unwrap().iter())
        .find_map(|r| r["id"].as_str().filter(|i| i.starts_with("non_canonical")))
        .unwrap_or_else(|| panic!("no non_canonical repair: {d}"))
        .to_owned();
    let v = p.ok(&["doctor", "--repair", &id, "--dry-run"]);
    assert_eq!(v["dry_run"], json!(true), "{v}");
    for top in [&p.direct, &p.daemon] {
        assert_eq!(
            fs::read_to_string(top.join("board/ryueda.json")).unwrap(),
            loose
        );
    }
}

#[test]
fn writes_are_logged_and_undone_through_the_daemon() {
    let p = Pair::new();
    for (sub, args) in [
        ("board", vec!["init"]),
        ("passives", vec!["init", "--library"]),
    ] {
        assert_eq!(p.run_in(&p.daemon, sub, &args).0, 0);
    }
    let run = |args: &[&str]| p.run_in(&p.daemon, "board", args);
    let before = fs::read(p.daemon.join("board/ryueda.json")).unwrap();
    assert_eq!(run(&["lib", "add", "passives", "../passives"]).0, 0);
    let (_, h) = run(&["history"]);
    let entries = h["result"]["entries"].as_array().unwrap().clone();
    let change = entries.iter().find(|e| e["method"] == "lib.add").unwrap();
    assert_eq!(change["participant"]["name"], "agent");
    // Only the project's own manifest: the library project it now names
    // isn't the change's, and undo leaves it be.
    let paths: Vec<&Value> = change["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| &f["path"])
        .collect();
    assert_eq!(paths, [&json!("ryueda.json")]);
    let (code, u) = run(&["undo"]);
    assert_eq!(code, 0, "{u}");
    assert_eq!(
        fs::read(p.daemon.join("board/ryueda.json")).unwrap(),
        before
    );
    assert!(u["result"]["revisions"].get("lib/passives").is_none());
    let (code, r) = run(&["redo"]);
    assert_eq!(code, 0, "{r}");
    assert!(r["result"]["revisions"]["lib/passives"].is_string());
    // Another agent has nothing of its own to undo.
    let (code, v) = run(&["--as", "other", "undo"]);
    assert_eq!((code, &v["error"]["code"]), (1, &json!("nothing_to_undo")));
    // In process there is no log.
    let (code, v) = p.run_in(&p.daemon, "board", &["--no-daemon", "undo"]);
    assert_eq!((code, &v["error"]["code"]), (1, &json!("no_live_session")));
    let (code, s) = run(&["daemon", "status"]);
    assert_eq!(code, 0, "{s}");
    assert!(s["result"]["version"]["ryueda"].is_string());
    assert!(s["result"].get("timings").is_none(), "{s}");
    // With --timings, what the daemon spent by method (#981): the undo
    // and redo above among them.
    let (code, s) = run(&["daemon", "status", "--timings"]);
    assert_eq!(code, 0, "{s}");
    let undo = &s["result"]["timings"]["methods"]["undo"];
    assert!(undo["count"].as_u64().unwrap() >= 1, "{s}");
    assert!(
        undo["held_ms"].is_number() && undo["wait_ms"].is_number(),
        "{s}"
    );
    // The deferred syncer's work (#1050); a write's phases are the bar's
    // to print (these writes don't go through write::commit).
    let syncer = &s["result"]["timings"]["syncer"];
    assert!(
        syncer["batches"].is_u64() && syncer["longest_file_ms"].is_number(),
        "{s}"
    );
}

#[test]
fn a_sheet_as_a_scene_from_the_cli() {
    let p = Pair::breakout();
    p.ok(&["layout"]);
    let s = p.ok(&["scene", "--block", "breakout"]);
    assert_eq!(s["block"], "breakout");
    let items = s["items"].as_array().unwrap();
    let owners = s["owners"].as_array().unwrap();
    // Every item has an owner but the paper's and a layer's bounds.
    for it in items {
        if let Some(i) = it["owner"].as_u64() {
            assert!((i as usize) < owners.len(), "{it}");
        }
    }
    let refs: Vec<&str> = owners.iter().map(|o| o["ref"].as_str().unwrap()).collect();
    for r in [
        "breakout/r1",
        "breakout/u2",
        "breakout/j1",
        "breakout/sda",
        "breakout/instance:s1",
    ] {
        assert!(refs.contains(&r), "{r}: {refs:?}");
    }
    // Each owner's box holds its lines' points.
    for (n, o) in owners.iter().enumerate() {
        let b = &o["box"];
        let inside = |q: &Value| {
            (0..2).all(|k| {
                b[0][k].as_i64().unwrap() <= q[k].as_i64().unwrap()
                    && q[k].as_i64().unwrap() <= b[1][k].as_i64().unwrap()
            })
        };
        for it in items.iter().filter(|i| i["owner"] == json!(n)) {
            for q in it["points"].as_array().into_iter().flatten() {
                assert!(inside(q), "{}: {q} outside {b}", o["ref"]);
            }
        }
    }
    let pin = s["pins"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["ref"] == "breakout/r1/1")
        .unwrap();
    assert_eq!(pin["net"], "breakout/sda");
    // A sheet the block hasn't: its sheets named.
    let e = p.fails(
        &["scene", "--block", "breakout", "--sheet", "nope"],
        "sheet_not_found",
        1,
    );
    assert_eq!(e["details"]["sheets"], s["sheets"]);
    // A value edited: its component's hash moves, no other owner's.
    p.ok(&["component", "edit", "breakout/r1", "--value", "10k"]);
    let after = p.ok(&["scene", "--block", "breakout"]);
    let hashes = |v: &Value| -> std::collections::BTreeMap<String, String> {
        v["owners"]
            .as_array()
            .unwrap()
            .iter()
            .map(|o| {
                (
                    o["ref"].as_str().unwrap().to_owned(),
                    o["hash"].as_str().unwrap().to_owned(),
                )
            })
            .collect()
    };
    let (was, now) = (hashes(&s), hashes(&after));
    assert_eq!(
        was.keys().collect::<Vec<_>>(),
        now.keys().collect::<Vec<_>>()
    );
    for (r, h) in &was {
        if r == "breakout/r1" {
            assert_ne!(&now[r], h, "{r}");
        } else {
            assert_eq!(&now[r], h, "{r} moved with r1's value");
        }
    }
    assert_ne!(after["revision"], s["revision"]);
}

#[test]
fn selections_from_the_cli() {
    let p = Pair::breakout();
    p.ok(&["layout"]);
    let run = |args: &[&str]| p.run_in(&p.daemon, "board", args);
    // In process there is no session to point in.
    for args in [vec!["select", "breakout/r1"], vec!["selection"]] {
        let (code, v) = p.run_in(
            &p.direct,
            "board",
            &[&["--no-daemon"][..], &args[..]].concat(),
        );
        assert_eq!(
            (code, &v["error"]["code"]),
            (1, &json!("no_live_session")),
            "{args:?}"
        );
    }
    // One agent points; another reads it by its ID.
    let (code, v) = run(&["--as", "pointer", "select", "breakout/r1", "breakout/sda"]);
    assert_eq!(code, 0, "{v}");
    let who = v["result"]["participant"].as_str().unwrap().to_owned();
    let (_, got) = run(&["selection", "--of", &who]);
    assert_eq!(
        got["result"]["selection"],
        json!(["breakout/r1", "breakout/sda"])
    );
    // Nobody human attached: nobody's.
    assert_eq!(run(&["selection"]).1["result"]["participant"], Value::Null);
    let (code, v) = run(&["--as", "pointer", "select", "breakout/r9"]);
    assert_eq!((code, &v["error"]["code"]), (1, &json!("ref_unresolved")));
    let (code, v) = run(&["--as", "pointer", "select"]);
    assert_eq!((code, &v["error"]["code"]), (2, &json!("usage")));
    assert_eq!(run(&["--as", "pointer", "select", "--clear"]).0, 0);
    assert_eq!(
        run(&["selection", "--of", &who]).1["result"]["selection"],
        json!([])
    );
}

#[test]
fn highlights_from_the_cli() {
    let p = Pair::breakout();
    p.ok(&["layout"]);
    let run = |args: &[&str]| p.run_in(&p.daemon, "board", args);
    let (code, v) = p.run_in(
        &p.direct,
        "board",
        &["--no-daemon", "highlight", "breakout/r1"],
    );
    assert_eq!((code, &v["error"]["code"]), (1, &json!("no_live_session")));
    let (code, v) = run(&[
        "highlight",
        "breakout/r1",
        "--style",
        "changed",
        "--label",
        "just edited",
    ]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["result"]["highlights"][0]["style"], "changed");
    assert_eq!(
        run(&["highlight", "breakout/r1", "--style", "loud"]).1["error"]["code"],
        "usage"
    );
    assert_eq!(run(&["highlight"]).1["error"]["code"], "usage");
    assert_eq!(
        run(&["highlight", "breakout/r1", "--clear"]).1["error"]["code"],
        "usage"
    );
    let (_, v) = run(&["highlight", "--clear"]);
    assert_eq!(v["result"]["highlights"], json!([]));
}

#[test]
fn status_from_the_cli() {
    let p = Pair::breakout();
    let run = |args: &[&str]| p.run_in(&p.daemon, "board", args);
    let (code, v) = p.run_in(&p.direct, "board", &["--no-daemon", "status", "routing"]);
    assert_eq!((code, &v["error"]["code"]), (1, &json!("no_live_session")));
    let (code, v) = run(&["status", "placing the regulator", "--ref", "breakout/u2"]);
    assert_eq!(code, 0, "{v}");
    let (_, list) = run(&["participants"]);
    let me = list["result"]["participants"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["name"] == "agent")
        .unwrap()
        .clone();
    assert_eq!(me["status"]["text"], "placing the regulator");
    assert_eq!(run(&["status", ""]).1["result"]["status"], Value::Null);
}

#[test]
fn views_from_the_cli() {
    let p = Pair::breakout();
    p.ok(&["layout"]);
    let run = |args: &[&str]| p.run_in(&p.daemon, "board", args);
    for args in [
        vec!["view"],
        vec!["view", "show", "breakout/r1"],
        vec!["view", "set", "--block", "breakout"],
    ] {
        let (code, v) = p.run_in(
            &p.direct,
            "board",
            &[&["--no-daemon"][..], &args[..]].concat(),
        );
        assert_eq!(
            (code, &v["error"]["code"]),
            (1, &json!("no_live_session")),
            "{args:?}"
        );
    }
    // An agent's own view, set as a window sets one.
    let (code, v) = run(&[
        "--as",
        "looker",
        "view",
        "set",
        "--block",
        "breakout",
        "--centre",
        "1000,2000",
        "--zoom",
        "20000",
    ]);
    assert_eq!(code, 0, "{v}");
    let who = v["result"]["participant"].as_str().unwrap().to_owned();
    let (_, got) = run(&["view", "--of", &who]);
    assert_eq!(
        got["result"]["view"]["camera"],
        json!({"centre_nm": [1000, 2000], "zoom_nm_per_pt": 20000})
    );
    assert_eq!(
        run(&["view", "set", "--centre", "1,2"]).1["error"]["code"],
        "usage"
    );
    // Shown to that agent.
    let (code, v) = run(&["view", "show", "breakout/u2", "--for", &who]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["result"]["shown"], json!([who]));
    let (_, got) = run(&["view", "--of", &who]);
    assert_ne!(
        got["result"]["view"]["camera"]["centre_nm"],
        json!([1000, 2000])
    );
    assert_eq!(
        run(&["view", "show", "breakout/nope"]).1["error"]["code"],
        "ref_unresolved"
    );
}

#[test]
fn watchers_hear_of_library_changes() {
    let p = Pair::new();
    for (sub, args) in [
        ("board", vec!["init"]),
        ("passives", vec!["init", "--library"]),
    ] {
        assert_eq!(p.run_in(&p.daemon, sub, &args).0, 0);
    }
    let board = p.daemon.join("board");
    let mut watch = ryueda_std(&p.run);
    watch.current_dir(&board).args([
        "--as",
        "watcher",
        "watch",
        "--topic",
        "project",
        "--timeout",
        "20",
    ]);
    // Spawned here and only waited for on a thread: two threads spawning
    // at once can hand one's output pipe to the other's child on macOS,
    // which has no pipe2, and `output()` then waits for that child (#1133).
    let child = watch
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let waiting = std::thread::spawn(move || child.wait_with_output().unwrap());
    // The watcher says hello, then subscribes at once.
    let attached = || {
        let (_, v) = p.run_in(&p.daemon, "board", &["participants"]);
        v["result"]["participants"]
            .as_array()
            .is_some_and(|l| l.iter().any(|x| x["name"] == "watcher"))
    };
    for _ in 0..200 {
        if attached() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    // Nothing says when the watcher has subscribed (it is attached
    // first), so the library is named, and unnamed by undo, until the
    // watcher has heard one change: each moves the same revisions. (A
    // sleep before the write was a guess a busy machine broke, as it
    // once did ryucad's.)
    let mut named = false;
    let mut writes = 0;
    while !waiting.is_finished() {
        let args: &[&str] = match named {
            false => &["lib", "add", "passives", "../passives"],
            true => &["undo"],
        };
        assert_eq!(p.run_in(&p.daemon, "board", args).0, 0, "{args:?}");
        named = !named;
        writes += 1;
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let (code, v) = parse(waiting.join().unwrap(), &p.daemon);
    assert_eq!(code, 0, "{v}");
    let notes = v["result"]["notifications"].as_array().unwrap();
    // Two daemons started at once (#1133): the watcher on one, the writes
    // on the other. Say what was heard and who serves the project.
    let (_, status) = p.run_in(&p.daemon, "board", &["daemon", "status"]);
    assert!(
        !notes.is_empty(),
        "the watcher heard nothing in 20 s of {writes} writes: {v}; daemon: {status}"
    );
    assert_eq!(notes[0]["method"], "project.changed", "{v}");
    let changed = &notes[0]["params"]["changed"];
    assert_eq!(changed, &json!(["lib/passives", "project"]));
}

/// `ryueda query` (ryueda 19.C): the text form parsed alone with
/// `--json`, a scope required otherwise, and query_invalid naming its
/// term, alike both ways.
#[test]
fn query_parses_and_refuses_alike_both_ways() {
    let p = Pair::projects();
    let v = p.ok(&["query", "kind=via net=GND layer=in1", "--json"]);
    assert_eq!(
        v["query"],
        json!({"all": [{"kind": "via"}, {"net": "GND"}, {"layer": ["in1"]}]})
    );
    assert_eq!(v["text"], "kind=via net=GND layer=in1");
    let e = p.fails(&["query", "colour=red", "--json"], "query_invalid", 1);
    assert_eq!(e["details"]["term"], "colour=red");
    p.fails(&["query", "kind=via"], "usage", 2);
}

/// ryueda 19.C on the buck, alike in process and through the daemon:
/// queries by kind, net, layer, part, value, tag, finding and within;
/// on a sheet by kind and net; and --rev reads a revision.
#[test]
fn queries_on_the_buck_answer_alike_both_ways() {
    let p = Pair::buck_board();
    let id = buck_board::BOARD;
    let q = |text: &str| p.ok(&["query", text, "--board", "buck"]);
    let vias = q("kind=via");
    assert!(vias["count"].as_u64().unwrap() > 0, "{vias}");
    assert_eq!(vias["kinds"], json!({"via": vias["count"]}));
    assert_eq!(vias["scope"], json!({"board": id}));
    for r in vias["refs"].as_array().unwrap() {
        assert!(
            r.as_str().unwrap().starts_with(&format!("{id}:via/")),
            "{r}"
        );
    }
    // A net's copper on one inner layer: GND's vias reach in1.
    let gnd_in1 = q("kind=via net=rail:gnd layer=in1");
    assert!(gnd_in1["count"].as_u64().unwrap() > 0, "{gnd_in1}");
    // Parts by designator pattern and value; pads inherit their part's.
    let caps = q("kind=part part=C#");
    assert!(
        caps["refs"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r.as_str().unwrap().contains(":C")),
        "{caps}"
    );
    let u1_pads = q("kind=pad part=U1");
    assert!(u1_pads["count"].as_u64().unwrap() >= 6, "{u1_pads}");
    // within: copper within 0.25 mm of U1's pads, not the pads themselves.
    let near = q("within=0.25mm:(kind=pad part=U1) !part=U1");
    assert!(
        near["refs"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| !r.as_str().unwrap().contains(":U1/")),
        "{near}"
    );
    // The JSON form gives the same answer as the text.
    let json_form = p.ok(&[
        "query",
        r#"{"all":[{"kind":"via"},{"net":"rail:gnd"}]}"#,
        "--board",
        "buck",
    ]);
    assert_eq!(json_form["refs"], q("kind=via net=rail:gnd")["refs"]);
    // On a sheet: the buck block's parts and a net's wires.
    let sheet = p.ok(&["query", "kind=part", "--block", "buck"]);
    assert!(
        sheet["refs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r == "buck/u1"),
        "{sheet}"
    );
    let wires = p.ok(&["query", "kind=wire net=PH", "--block", "buck"]);
    assert_eq!(wires["refs"], json!(["buck/ph"]), "{wires}");
    // within on a sheet, an unknown board, an unknown kind.
    let e = p.fails(
        &["query", "within=1mm:(kind=part)", "--block", "buck"],
        "query_invalid",
        1,
    );
    assert_eq!(e["details"]["term"], "within");
    p.fails(
        &["query", "kind=via", "--board", "nope"],
        "board_not_found",
        1,
    );
    let e = p.fails(
        &["query", "kind=teapot", "--board", "buck"],
        "query_invalid",
        1,
    );
    assert!(
        e["details"]["kinds"]
            .as_array()
            .unwrap()
            .contains(&json!("via"))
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
fn watchers_hear_of_pointing() {
    let p = Pair::breakout();
    p.ok(&["layout"]);
    let board = p.daemon.join("board");
    let mut watch = ryueda_std(&p.run);
    watch.current_dir(&board).args([
        "--as",
        "watcher",
        "watch",
        "--topic",
        "participants",
        "--timeout",
        "20",
    ]);
    // Spawned here and only waited for on a thread: two threads spawning
    // at once can hand one's output pipe to the other's child on macOS,
    // which has no pipe2, and `output()` then waits for that child (#1133).
    let child = watch
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let waiting = std::thread::spawn(move || child.wait_with_output().unwrap());
    let attached = || {
        let (_, v) = p.run_in(&p.daemon, "board", &["participants"]);
        v["result"]["participants"]
            .as_array()
            .is_some_and(|l| l.iter().any(|x| x["name"] == "watcher"))
    };
    for _ in 0..200 {
        if attached() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    // Nothing says when the watcher has subscribed: point and clear
    // until it has heard one change.
    let mut on = false;
    while !waiting.is_finished() {
        let args: &[&str] = if on {
            &["--as", "pointer", "select", "--clear"]
        } else {
            &["--as", "pointer", "select", "breakout/r1"]
        };
        assert_eq!(p.run_in(&p.daemon, "board", args).0, 0, "{args:?}");
        on = !on;
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let (code, v) = parse(waiting.join().unwrap(), &p.daemon);
    assert_eq!(code, 0, "{v}");
    let note = &v["result"]["notifications"][0];
    assert_eq!(note["method"], "participant.changed", "{v}");
    let who = &note["params"]["participant"];
    for k in [
        "selection",
        "highlights",
        "status",
        "design",
        "block",
        "sheet",
        "layer",
        "camera",
        "shown_by",
    ] {
        assert!(who.get(k).is_some(), "{k}: {who}");
    }
}

/// Parity: nothing an agent can't do. Every protocol method has a CLI
/// command, and each command exists.
#[test]
fn every_protocol_method_has_a_command() {
    // ryueda 15.C: the table is the library's, which `ryueda schema` reads.
    let commands = ryueda::schema::COMMANDS;
    let methods = protocol_methods();
    assert_eq!(methods.len(), commands.len(), "{methods:?}");
    for m in methods {
        let Some((_, args)) = commands.iter().find(|(name, _)| *name == m) else {
            panic!("protocol method {m} has no CLI command");
        };
        let out = Command::cargo_bin("ryueda")
            .unwrap()
            .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
            .args(*args)
            .arg("--help")
            .output()
            .unwrap();
        assert!(out.status.success(), "ryueda {args:?} --help");
    }
}

impl Pair {
    /// A design project `board` naming a library project `passives`, the
    /// same in both folders.
    fn projects() -> Pair {
        Pair::projects_in(Pair::new())
    }

    fn projects_in(p: Pair) -> Pair {
        assert_eq!(p.run_in(&p.direct, "board", &["init"]).0, 0);
        assert_eq!(p.run_in(&p.direct, "passives", &["init", "--library"]).0, 0);
        for d in ["board", "passives"] {
            for f in ["ryueda.json", ".gitattributes"] {
                let m = fs::read(p.direct.join(d).join(f)).unwrap();
                fs::write(p.daemon.join(d).join(f), m).unwrap();
            }
        }
        p.ok(&["lib", "add", "passives", "../passives"]);
        p
    }
}

/// The committed projects the slow scenarios start from (ryucad 51.C,
/// design 1504's R3e), under `tests/data/cli-fixtures/<name>`: each one
/// a setup replayed both ways and written down, so a scenario copies it
/// in milliseconds instead of replaying hundreds of commands (the
/// RP2040's placement took two minutes of every test that began there).
/// Both ways must answer alike, and the in-process way reads nothing but
/// the files, so the files are all a setup leaves that a scenario sees.
/// `the_fixtures_are_their_setups_replayed_*` replay each again, from its
/// parent fixture or from nothing, and fail naming the first file that
/// differs; `UPDATE_FIXTURES=1` writes them again, each from its parents
/// replayed, keeping the projects' IDs (review the diff).
fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/cli-fixtures")
}

/// What `init` writes that no setup changes, so no fixture holds it: its
/// files for agents, which only the in-process folder gets (as
/// [`Pair::projects`]), and its `.gitattributes`, which [`Pair::fixture`]
/// copies to both folders (a fixture's own would set `text` and ryueda's
/// drivers on its JSON under the root's `binary`; 51.C's review).
const INIT_FILES: [&str; 6] = [
    "board/AGENTS.md",
    "board/CLAUDE.md",
    "board/.gitattributes",
    "passives/AGENTS.md",
    "passives/CLAUDE.md",
    "passives/.gitattributes",
];

/// The `.gitattributes` `init` writes, as a fixture's folders get them.
const INIT_ATTRIBUTES: [&str; 2] = ["board/.gitattributes", "passives/.gitattributes"];

/// A folder's files as a fixture holds them: [`ryueda_files`] without
/// [`INIT_FILES`]; none when `root` doesn't exist (a fixture not yet
/// written).
fn fixture_files(root: &Path) -> std::collections::BTreeMap<String, Vec<u8>> {
    if !root.exists() {
        return Default::default();
    }
    let mut files = ryueda_files(root);
    files.retain(|k, _| !INIT_FILES.contains(&k.as_str()));
    files
}

/// The first path whose bytes differ between `a` and `b`, or that only
/// one holds.
fn first_difference(
    a: &std::collections::BTreeMap<String, Vec<u8>>,
    b: &std::collections::BTreeMap<String, Vec<u8>>,
) -> Option<String> {
    a.keys()
        .chain(b.keys())
        .find(|k| a.get(*k) != b.get(*k))
        .cloned()
}

impl Pair {
    /// The committed fixture `name` in both folders, after the same
    /// `init`s [`Pair::projects`] makes, and no daemon started yet.
    fn fixture(name: &str) -> Pair {
        let files = fixture_files(&fixtures_dir().join(name));
        assert!(
            !files.is_empty(),
            "no fixture {name}: UPDATE_FIXTURES=1 cargo test -p ryueda --test cli the_fixtures"
        );
        let p = Pair::new();
        assert_eq!(p.run_in(&p.direct, "board", &["init"]).0, 0);
        assert_eq!(p.run_in(&p.direct, "passives", &["init", "--library"]).0, 0);
        for f in INIT_ATTRIBUTES {
            fs::copy(p.direct.join(f), p.daemon.join(f)).unwrap();
        }
        for (rel, bytes) in &files {
            for top in [&p.direct, &p.daemon] {
                let at = top.join(rel);
                fs::create_dir_all(at.parent().unwrap()).unwrap();
                fs::write(at, bytes).unwrap();
            }
        }
        p
    }

    /// Each of `commands`, both ways.
    fn replay(&self, commands: Vec<Vec<String>>) {
        for args in commands {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            self.ok(&args);
        }
    }
}

/// `files` with each project's ID left out of its `ryueda.json`: `init`
/// draws it at random, so no two replays share it; nothing else holds it.
fn ids_left_out(
    mut files: std::collections::BTreeMap<String, Vec<u8>>,
) -> std::collections::BTreeMap<String, Vec<u8>> {
    for k in ["board/ryueda.json", "passives/ryueda.json"] {
        if let Some(b) = files.get_mut(k) {
            let mut v: Value = serde_json::from_slice(b).unwrap();
            v.as_object_mut().unwrap().remove("project");
            *b = serde_json::to_vec(&v).unwrap();
        }
    }
    files
}

/// Fixture `name` is `built`, the setup it records replayed: both folders
/// hold the same files, and they are the committed ones byte for byte
/// but for the projects' IDs (with `UPDATE_FIXTURES=1`, they become the
/// committed ones).
fn fixture_is(name: &str, built: Pair) {
    // init's .gitattributes are no fixture's (INIT_FILES): a setup that
    // changed them would be lost from every scenario's start.
    let fresh = Pair::new();
    assert_eq!(fresh.run_in(&fresh.direct, "board", &["init"]).0, 0);
    assert_eq!(
        fresh
            .run_in(&fresh.direct, "passives", &["init", "--library"])
            .0,
        0
    );
    for f in INIT_ATTRIBUTES {
        assert_eq!(
            fs::read(built.direct.join(f)).unwrap(),
            fs::read(fresh.direct.join(f)).unwrap(),
            "{name}: its setup changed {f}, which fixtures leave to init"
        );
    }
    let mut direct = fixture_files(&built.direct);
    let daemon = fixture_files(&built.daemon);
    if let Some(f) = first_difference(&direct, &daemon) {
        panic!("{name}: {f} differs in process and through the daemon");
    }
    let dir = fixtures_dir().join(name);
    if updating() {
        // Each project keeps the ID the committed fixture has, so an
        // update's diff holds only what the product changed.
        let committed = fixture_files(&dir);
        let id = |b: &[u8]| {
            serde_json::from_slice::<Value>(b)
                .ok()
                .and_then(|v| v["project"].as_str().map(str::to_owned))
        };
        for k in ["board/ryueda.json", "passives/ryueda.json"] {
            let was = committed.get(k).and_then(|b| id(b));
            let now = direct.get(k).and_then(|b| id(b));
            if let (Some(was), Some(now)) = (was, now) {
                let b = direct.get_mut(k).unwrap();
                *b = String::from_utf8(b.clone())
                    .unwrap()
                    .replace(&now, &was)
                    .into_bytes();
            }
        }
        let _ = fs::remove_dir_all(&dir);
        for (rel, bytes) in &direct {
            let at = dir.join(rel);
            fs::create_dir_all(at.parent().unwrap()).unwrap();
            fs::write(at, bytes).unwrap();
        }
        return;
    }
    if let Some(f) = first_difference(&ids_left_out(direct), &ids_left_out(fixture_files(&dir))) {
        panic!(
            "fixture {name}: {f} isn't what its setup writes now; \
             UPDATE_FIXTURES=1 cargo test -p ryueda --test cli the_fixtures, \
             and review the diff"
        );
    }
}

/// No fixture holds a file `init` writes (51.C's review): a fixture's own
/// `.gitattributes` would mark its JSON `text` and give it ryueda's drivers
/// under the root's `binary`, so the fixtures would no longer be held
/// byte for byte.
#[test]
fn no_fixture_holds_what_init_writes() {
    let mut held = Vec::new();
    for entry in fs::read_dir(fixtures_dir()).unwrap() {
        let dir = entry.unwrap().path();
        for rel in ryueda_files(&dir).into_keys() {
            if INIT_FILES.contains(&rel.as_str()) {
                held.push(format!("{}/{rel}", dir.display()));
            }
        }
    }
    assert!(held.is_empty(), "fixtures hold what init writes: {held:#?}");
}

/// Whether this run writes the fixtures again (`UPDATE_FIXTURES=1`).
fn updating() -> bool {
    std::env::var("UPDATE_FIXTURES").is_ok_and(|v| v == "1")
}

/// Fixture `name`'s setup replayed, from nothing or from its parent's
/// fixture. When [`updating`], a parent is replayed too, never read: the
/// guards run side by side, and none may read a fixture another is
/// writing (51.C's review).
fn built(name: &str) -> Pair {
    let from = |parent: &str| {
        if updating() {
            built(parent)
        } else {
            Pair::fixture(parent)
        }
    };
    match name {
        "breakout" => Pair::breakout_replayed(),
        "buck" => Pair::buck_replayed(),
        "rp2040" => Pair::rp2040_replayed(),
        "buck-board" => {
            let p = from("buck");
            p.replay(buck_board::script());
            p
        }
        "rp2040-placed" => {
            let p = from("rp2040");
            p.replay(rp2040_board::placed());
            p
        }
        "rp2040-tc" => {
            let p = from("rp2040");
            let (path, text) = rp2040_parts::tag_connect_footprint();
            p.write(&format!("board/{path}"), &text);
            p.replay(rp2040_parts::tag_connect());
            p
        }
        "rp2040-tc-placed" => {
            let p = from("rp2040-tc");
            p.replay(rp2040_board::placed());
            p
        }
        "rp2040-round" => {
            let p = from("rp2040-tc-placed");
            p.replay(rp2040_parts::tag_connect_placed());
            p
        }
        _ => panic!("no fixture {name}"),
    }
}

#[test]
fn the_fixtures_are_their_setups_replayed_breakout() {
    fixture_is("breakout", built("breakout"));
}

#[test]
fn the_fixtures_are_their_setups_replayed_buck() {
    fixture_is("buck", built("buck"));
}

#[test]
fn the_fixtures_are_their_setups_replayed_buck_board() {
    fixture_is("buck-board", built("buck-board"));
}

#[test]
fn the_fixtures_are_their_setups_replayed_rp2040() {
    fixture_is("rp2040", built("rp2040"));
}

#[test]
fn the_fixtures_are_their_setups_replayed_rp2040_placed() {
    fixture_is("rp2040-placed", built("rp2040-placed"));
}

#[test]
fn the_fixtures_are_their_setups_replayed_rp2040_tc() {
    fixture_is("rp2040-tc", built("rp2040-tc"));
}

#[test]
fn the_fixtures_are_their_setups_replayed_rp2040_tc_placed() {
    fixture_is("rp2040-tc-placed", built("rp2040-tc-placed"));
}

#[test]
fn the_fixtures_are_their_setups_replayed_rp2040_round() {
    fixture_is("rp2040-round", built("rp2040-round"));
}

/// A daemon's session watches its project (ryucad 34.B): `daemon status`
/// says so; a project reading a library from a folder checks every file
/// while it does, and so does a daemon told not to watch.
#[test]
fn a_daemon_watches_its_project() {
    let watch = |p: &Pair| -> Value {
        let (code, v) = p.run_in(&p.daemon, "board", &["daemon", "status"]);
        assert_eq!(code, 0, "{v}");
        v["result"]["session"]["watch"].clone()
    };
    let p = Pair::new();
    assert_eq!(p.run_in(&p.daemon, "board", &["init"]).0, 0);
    for _ in 0..2 {
        let (code, v) = p.run_in(&p.daemon, "board", &["info"]);
        assert_eq!(code, 0, "{v}");
    }
    let w = watch(&p);
    assert_eq!(w["watching"], true, "{w}");
    assert_eq!(w["full_checks"], 1, "{w}");
    assert!(w["narrowed_checks"].as_u64().unwrap() >= 1, "{w}");

    // `../passives`: every file, no narrowed check.
    let p = Pair::projects();
    let before = watch(&p)["narrowed_checks"].clone();
    for _ in 0..2 {
        assert_eq!(p.run_in(&p.daemon, "board", &["info"]).0, 0);
    }
    let w = watch(&p);
    assert_eq!(
        (&w["watching"], &w["narrowed_checks"]),
        (&json!(true), &before),
        "{w}"
    );

    let p = Pair::with_env(&[("RYUEDA_NO_WATCH", "1")]);
    assert_eq!(p.run_in(&p.daemon, "board", &["init"]).0, 0);
    assert_eq!(p.run_in(&p.daemon, "board", &["info"]).0, 0);
    let w = watch(&p);
    assert_eq!(w["watching"], false, "{w}");
    assert_eq!(w["unavailable"], "RYUEDA_NO_WATCH is set", "{w}");
}

/// A manifest written by hand with an alias named `self` would put the
/// library project in the project's own library's place, so writes would
/// land there, outside the activity log: it is refused, and nothing is
/// written anywhere.
#[test]
fn an_alias_named_self_is_refused() {
    let p = Pair::projects();
    for top in [&p.direct, &p.daemon] {
        let path = top.join("board/ryueda.json");
        let mut m: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let libs = m["libraries"].as_object_mut().unwrap();
        let alias = libs.remove("passives").unwrap();
        libs.insert("self".into(), alias);
        fs::write(&path, serde_json::to_string_pretty(&m).unwrap() + "\n").unwrap();
    }
    let (_, v) = p.both_in("board", &["symbol", "create", "R", "--ops", RESISTOR]);
    assert_eq!(v["error"]["code"], "invalid_document", "{v}");
    assert_eq!(v["error"]["details"]["pointer"], "/libraries/self", "{v}");
    for top in [&p.direct, &p.daemon] {
        for d in ["board", "passives"] {
            assert!(!top.join(d).join("library/symbols").exists(), "{d}");
        }
    }
}

/// A two-pin resistor drawn as a box, as ops.
const RESISTOR: &str = r#"[
    {"op": "add", "pin": "1", "type": "passive", "at": ["0", "3.81"], "side": "up", "length": "1.27 mm"},
    {"op": "add", "pin": "2", "type": "passive", "at": ["0", "-3.81"], "side": "down", "length": "1.27 mm"},
    {"op": "add", "graphic": "rect", "start": ["-1.016", "2.54"], "end": ["1.016", "-2.54"]}
]"#;

#[test]
fn symbols_from_the_cli() {
    let p = Pair::projects();
    let made = p.ok(&["symbol", "create", "R_Small", "--ops", RESISTOR]);
    assert_eq!(made["reference"], "lib/self/symbol/r_small");
    assert_eq!(made["path"], "library/symbols/r_small.json");
    assert_eq!(made["added"], json!(["g1"]));
    assert_eq!(made["symbol"]["pins"]["1"]["at"], json!([0, 3_810_000]));
    assert_eq!(made["symbol"]["pins"]["1"]["length_nm"], json!(1_270_000));
    assert_eq!(made["faults"], json!([]));
    // The next one by that name takes the next ID.
    let again = p.ok(&["symbol", "create", "R_Small", "--ops", RESISTOR]);
    assert_eq!(again["reference"], "lib/self/symbol/r_small-2");
    p.fails(
        &["symbol", "create", "X", "--id", "r_small"],
        "duplicate_id",
        1,
    );
    // A write that would leave a fault is refused, with every fault.
    let e = p.fails(
        &["symbol", "create", "Gate", "--units", "2", "--ops", r#"[{"op": "add", "pin": "1", "type": "input", "at": [0, 0], "side": "left", "unit": 1}]"#],
        "library_unit_invalid",
        1,
    );
    assert_eq!(e["details"]["faults"][0]["details"]["pointer"], "/units");
    let rev = made["revision"].as_str().unwrap();
    p.fails(
        &["symbol", "edit", "r_small", "--expect", rev],
        "conflict",
        1,
    );
    let rev = again["revision"].as_str().unwrap();
    let edited = p.ok(&[
        "symbol", "edit", "r_small", "--expect", rev, "--name", "R",
        "--ops", r#"[{"op": "set", "pin": "1", "name": "A"}, {"op": "move", "graphic": "g1", "by": ["0.1 mm", 0]}]"#,
    ]);
    assert_eq!(edited["symbol"]["name"], "R");
    assert_eq!(edited["symbol"]["pins"]["1"]["name"], "A");
    assert_eq!(
        edited["symbol"]["graphics"]["g1"]["start"],
        json!([-916_000, 2_540_000])
    );
    let e = p.fails(
        &[
            "symbol",
            "edit",
            "r_small",
            "--ops",
            r#"[{"op": "remove", "pin": "9"}]"#,
        ],
        "pin_not_found",
        1,
    );
    assert_eq!(e["details"]["pointer"], "/ops/0/pin");
    // Reads reach every library; writes only this project's.
    p.write(
        "passives/library/symbols/c.json",
        &fs::read_to_string(p.direct.join("board/library/symbols/r_small.json")).unwrap(),
    );
    let shown = p.ok(&["symbol", "show", "lib/passives/symbol/c"]);
    assert_eq!(shown["path"], "../passives/library/symbols/c.json");
    p.fails(
        &["symbol", "edit", "lib/passives/symbol/c"],
        "invalid_param",
        1,
    );
    p.fails(
        &["symbol", "show", "lib/nowhere/symbol/c"],
        "library_missing",
        1,
    );
    p.fails(&["symbol", "show", "nope"], "not_found", 1);
    let list = p.ok(&["symbol", "list"]);
    let ids: Vec<&Value> = list["symbols"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| &s["id"])
        .collect();
    assert_eq!(ids, [&json!("r_small"), &json!("r_small-2")]);
    assert_eq!(list["symbols"][0]["pins"], 2);
    assert_eq!(
        p.ok(&["symbol", "list", "--library", "passives"])["symbols"][0]["id"],
        "c"
    );
    let gone = p.ok(&["symbol", "delete", "r_small-2"]);
    assert_eq!(gone["deleted"], "lib/self/symbol/r_small-2");
    assert!(
        !p.direct
            .join("board/library/symbols/r_small-2.json")
            .exists()
    );
    p.fails(&["symbol", "delete", "r_small-2"], "not_found", 1);
}

/// Symbol ops are typed (ryueda 15.C): a lone op is a list of one, and a
/// bad field's fault points at it with the names known.
#[test]
fn symbol_ops_are_typed_from_the_cli() {
    let p = Pair::projects();
    p.ok(&["symbol", "create", "R_Small", "--ops", RESISTOR]);
    let one = p.ok(&[
        "symbol",
        "edit",
        "r_small",
        "--ops",
        r#"{"op": "set", "pin": "1", "name": "A", "unit": null}"#,
    ]);
    assert_eq!(one["symbol"]["pins"]["1"]["name"], "A");
    let e = p.fails(
        &[
            "symbol",
            "edit",
            "r_small",
            "--ops",
            r#"[{"op": "set", "pin": "1", "side": "upward"}]"#,
        ],
        "invalid_param",
        1,
    );
    assert_eq!(e["details"]["pointer"], "/ops/0/side");
    assert_eq!(
        e["details"]["known"],
        json!(["left", "right", "up", "down"])
    );
    let e = p.fails(
        &[
            "symbol",
            "create",
            "X",
            "--ops",
            r#"[{"op": "add", "graphic": "rect", "start": [0, 0], "end": [1, 1], "fil": "body"}]"#,
        ],
        "invalid_param",
        1,
    );
    assert_eq!(e["details"]["pointer"], "/ops/0/fil");
    // The walker's own checks still answer as they did.
    let e = p.fails(
        &[
            "symbol",
            "edit",
            "r_small",
            "--ops",
            r#"[{"op": "remove", "pin": "9"}]"#,
        ],
        "pin_not_found",
        1,
    );
    assert_eq!(e["details"]["pointer"], "/ops/0/pin");
}

/// A template's `--pins` are read typed (ryueda 15.C): a bad pin type
/// points at its field with the types known.
#[test]
fn symbol_pins_are_typed_from_the_cli() {
    let p = Pair::projects();
    let e = p.fails(
        &[
            "symbol",
            "create",
            "X",
            "--template",
            "ic",
            "--pins",
            r#"[{"number": "1", "name": "VDD", "type": "power_in"}, {"number": "2", "type": "inptu"}]"#,
        ],
        "invalid_param",
        1,
    );
    assert_eq!(e["details"]["pointer"], "/pins/1/type");
    assert!(
        e["details"]["known"]
            .as_array()
            .unwrap()
            .contains(&json!("input")),
        "{e}"
    );
    let e = p.fails(
        &[
            "symbol",
            "create",
            "X",
            "--template",
            "ic",
            "--pins",
            r#"[{"number": "1", "type": "input", "colour": "red"}]"#,
        ],
        "invalid_param",
        1,
    );
    assert_eq!(e["details"]["pointer"], "/pins/0/colour");
    let made = p.ok(&[
        "symbol",
        "create",
        "U",
        "--template",
        "ic",
        "--pins",
        r#"[{"number": "1", "name": "VDD", "type": "power_in"}]"#,
    ]);
    assert_eq!(made["symbol"]["pins"]["1"]["name"], "VDD");
}

/// A STEP file that parses.
const STEP: &str = "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('r','',(''),(''),'','','');\nFILE_SCHEMA(('AUTOMOTIVE_DESIGN'));\nENDSEC;\nDATA;\n#1=CARTESIAN_POINT('',(0.,0.,0.));\nENDSEC;\nEND-ISO-10303-21;\n";

/// An 0402 footprint with its model, as import (plan 0.D) would write it.
fn r0402(step: &str) -> String {
    let v = json!({
        "kind": "ryueda.footprint", "format": 1, "name": "R_0402_1005Metric", "mount": "smd",
        "pads": {
            "p1": {"number": "1", "kind": "smd", "shape": {"type": "roundrect", "ratio_ppm": 250_000},
                   "at": [-510_000, 0], "size": [540_000, 640_000], "layers": ["copper.top", "mask.top", "paste.top"]},
            "p2": {"number": "2", "kind": "smd", "shape": {"type": "roundrect", "ratio_ppm": 250_000},
                   "at": [510_000, 0], "size": [540_000, 640_000], "layers": ["copper.top", "mask.top", "paste.top"]}
        },
        "graphics": {
            "g1": {"layer": "courtyard.top", "type": "rect", "start": [-930_000, 470_000], "end": [930_000, -470_000], "width_nm": 50_000}
        },
        "models": [{"model": {"step": {"path": "library/models/r_0402.step", "blake3": blake3::hash(step.as_bytes()).to_hex().to_string()}}}]
    });
    ryueda::canonical::to_string(&v)
}

/// Testbenches from the CLI, both ways (ryueda 12.C): made by ops, net
/// references written without the design's prefix, shown by ID or name
/// and listed, edited, refused with their faults' codes and pointers,
/// deleted, and the delete undone through the daemon's log.
#[test]
fn testbenches_from_the_cli() {
    let p = Pair::breakout();
    let ops = json!([
        {"op": "add", "source": "vdd", "kind": "v", "at": ["rail:v3v3", "rail:gnd"], "dc": "3.3 V"},
        {"op": "add", "load": "cbus", "kind": "c", "at": ["board:sda", "rail:gnd"], "value": "50 pF"},
        {"op": "add", "analysis": "tran", "kind": "tran", "stop": "20 us"},
        {"op": "add", "probe": "sda", "net": "sda"},
        {"op": "add", "measure": "rise", "of": "sda", "what": "rise_time", "analysis": "tran",
         "unit": "ns", "low": 0.3, "high": 0.7, "limits": {"max": 1000}}
    ])
    .to_string();
    let made = p.ok(&[
        "sim", "create", "I2C rise", "--design", "board", "--ground", "rail:gnd", "--id", "i2c",
        "--ops", &ops,
    ]);
    assert_eq!(made["path"], "sims/i2c.json");
    assert_eq!(made["bench"]["loads"][0]["at"], json!(["sda", "rail:gnd"]));
    let shown = p.ok(&["sim", "show", "I2C rise"]);
    assert_eq!(
        (&shown["sim"], &shown["faults"]),
        (&json!("i2c"), &json!([]))
    );
    assert_eq!(shown["bench"], made["bench"]);
    let list = p.ok(&["sim", "list"]);
    assert_eq!(
        list["sims"],
        json!([{"id": "i2c", "path": "sims/i2c.json", "name": "I2C rise", "design": "board",
                "analyses": ["tran"], "measures": 1, "faults": []}])
    );
    let edited = p.ok(&[
        "sim",
        "edit",
        "i2c",
        "--name",
        "I2C bus",
        "--ops",
        r#"[{"op": "set", "measure": "rise", "limits": {"max": 300}}]"#,
    ]);
    assert_eq!(edited["name"], "I2C bus");
    assert_eq!(
        edited["bench"]["measures"][0]["limits"]["max"].as_f64(),
        Some(300.0)
    );
    // Refusals name the file's place, or the op's.
    let e = p.fails(
        &[
            "sim",
            "edit",
            "i2c",
            "--ops",
            r#"[{"op": "add", "probe": "x", "net": "nope"}]"#,
        ],
        "sim_net_not_found",
        1,
    );
    assert_eq!(
        (
            &e["details"]["net"],
            &e["details"]["pointer"],
            &e["details"]["path"]
        ),
        (
            &json!("nope"),
            &json!("/probes/1/net"),
            &json!("sims/i2c.json")
        )
    );
    let e = p.fails(
        &[
            "sim",
            "edit",
            "i2c",
            "--ops",
            r#"[{"op": "set", "measure": "rise", "analysis": "ac"}]"#,
        ],
        "invalid_document",
        1,
    );
    assert_eq!(e["details"]["reason"], "unknown_analysis");
    let e = p.fails(
        &[
            "sim",
            "edit",
            "i2c",
            "--ops",
            r#"[{"op": "remove", "probe": "nope"}]"#,
        ],
        "not_found",
        1,
    );
    assert_eq!(e["details"]["pointer"], "/ops/0/probe");
    p.fails(
        &["sim", "create", "X", "--ground", "nope"],
        "sim_net_not_found",
        1,
    );
    p.fails(
        &["sim", "create", "X", "--ground", "rail:gnd", "--id", "i2c"],
        "duplicate_id",
        1,
    );
    p.fails(&["sim", "show", "nope"], "not_found", 1);
    p.fails(&["sim", "edit", "i2c"], "invalid_param", 1);
    // Nothing refused was written.
    assert_eq!(p.ok(&["sim", "show", "i2c"])["bench"], edited["bench"]);
    let gone = p.ok(&["sim", "delete", "I2C bus"]);
    assert_eq!(gone["deleted"], true);
    assert_eq!(p.ok(&["sim", "list"])["sims"], json!([]));
    let (code, u) = p.run_in(&p.daemon, "board", &["undo"]);
    assert_eq!(code, 0, "{u}");
    let (code, back) = p.run_in(&p.daemon, "board", &["sim", "show", "i2c"]);
    assert_eq!(code, 0, "{back}");
    assert_eq!(back["result"]["bench"], edited["bench"]);
}

/// ryueda 15.C: a testbench's ops are read typed. One op alone is a list
/// of one, and a fault names the field at fault and what it takes, in
/// process and through the daemon alike. Nothing refused is written.
#[test]
fn testbench_ops_are_refused_at_their_field() {
    let p = Pair::breakout();
    p.ok(&[
        "sim",
        "create",
        "T",
        "--design",
        "board",
        "--ground",
        "rail:gnd",
        "--id",
        "t",
        "--ops",
        r#"{"op": "add", "probe": "sda", "net": "sda"}"#,
    ]);
    let e = p.fails(
        &[
            "sim",
            "edit",
            "t",
            "--ops",
            r#"[{"op": "set", "probe": "sda", "nett": "scl"}]"#,
        ],
        "invalid_param",
        1,
    );
    assert_eq!(e["details"]["pointer"], "/ops/0/nett");
    assert_eq!(
        e["details"]["known"],
        json!(["probe", "net", "pin", "source"])
    );
    let e = p.fails(
        &[
            "sim", "create", "U", "--design", "board", "--ground", "rail:gnd", "--id", "u",
            "--ops",
            r#"[{"op": "add", "analysis": "tran", "kind": "tran", "stop": "1 us"},
                {"op": "add", "measure": "m", "of": "sda", "what": "rise", "analysis": "tran", "unit": "ns"}]"#,
        ],
        "invalid_param",
        1,
    );
    assert_eq!(e["details"]["pointer"], "/ops/1/what");
    assert!(
        e["details"]["known"]
            .as_array()
            .unwrap()
            .contains(&json!("rise_time")),
        "{e}"
    );
    let e = p.fails(
        &[
            "sim",
            "edit",
            "t",
            "--ops",
            r#"[{"op": "set", "ground": null}]"#,
        ],
        "invalid_param",
        1,
    );
    assert_eq!(e["details"]["pointer"], "/ops/0/ground");
    assert_eq!(p.ok(&["sim", "list"])["sims"].as_array().unwrap().len(), 1);
}

impl Pair {
    /// [`Pair::projects`] with a design `d` (root block `top`) for
    /// testbenches: rails `vin` and `gnd`; `l1` (1 uH, inferred) from vin
    /// to `a`, `r1` (10k, inferred) from `a` to `out`; `r2`, a built-in R
    /// whose library value is KiCad's placeholder `R`, placed as 10k from
    /// `out` to gnd; `c1` (1 nF, inferred) across it; `u1` with no
    /// binding; `r3` excluded by its own `sim` parameter; `h1` excluded
    /// by its binding.
    fn with_testbench_design() -> Pair {
        let p = Pair::projects();
        p.ok(&["symbol", "create", "R", "--ops", RESISTOR]);
        for (name, prefix, value) in [
            ("R 10k", "R", "10k"),
            ("C 1n", "C", "1nF"),
            ("L 1u", "L", "1uH"),
            ("R", "R", "R"),
        ] {
            p.ok(&[
                "libcomp", "create", name, "--symbol", "r", "--prefix", prefix, "--value", value,
            ]);
        }
        for (name, prefix) in [("U", "U"), ("MH", "H")] {
            p.ok(&[
                "libcomp", "create", name, "--symbol", "r", "--prefix", prefix,
            ]);
        }
        p.ok(&["libcomp", "sim", "set", "r", "--builtin", "r"]);
        p.ok(&["libcomp", "sim", "set", "mh", "--exclude"]);
        p.ok(&["rail", "add", "VIN", "--id", "vin", "--voltage", "10 V"]);
        p.ok(&["rail", "add", "GND", "--id", "gnd"]);
        p.ok(&["block", "create", "Top", "--id", "top"]);
        p.ok(&["net", "add", "top", "A", "--id", "a"]);
        p.ok(&["net", "add", "top", "OUT", "--id", "out"]);
        let parts: [(&str, &str, &[&str], [&str; 2]); 7] = [
            ("l1", "l_1u", &[], ["rail:vin", "A"]),
            ("r1", "r_10k", &[], ["A", "OUT"]),
            ("r2", "r", &["--value", "10k"], ["OUT", "rail:gnd"]),
            ("c1", "c_1n", &[], ["OUT", "rail:gnd"]),
            ("u1", "u", &[], ["OUT", "rail:gnd"]),
            (
                "r3",
                "r_10k",
                &["--param", "sim=exclude"],
                ["rail:vin", "rail:gnd"],
            ),
            ("h1", "mh", &[], ["rail:vin", "rail:gnd"]),
        ];
        for (id, of, extra, [one, two]) in parts {
            let mut args = vec!["component", "add", "top", "--of", of, "--id", id];
            args.extend(extra);
            p.ok(&args);
            p.ok(&["connect", &format!("top/{id}/1"), one]);
            p.ok(&["connect", &format!("top/{id}/2"), two]);
        }
        p.ok(&["design", "create", "Divider", "--root", "top", "--id", "d"]);
        p
    }
}

/// A net only a left-out part and a capacitor touch is tied to ground by
/// 1 GΩ (22.E, #1537 item 1): the run has a solution, the answer warns
/// `sim_net_tied` naming the part, lists the tie in `ties`, and `sim
/// netlist`'s text holds `rtie_iso`. A floating net no left-out part
/// touches is still `sim_singular`.
#[test]
fn a_net_only_left_out_parts_hold_is_tied_to_ground() {
    let p = Pair::with_testbench_design();
    p.ok(&["net", "add", "top", "ISO", "--id", "iso"]);
    p.ok(&["connect", "top/u1/1", "ISO"]);
    let ops = json!([
        {"op": "add", "source": "vin", "kind": "v", "at": ["rail:vin", "rail:gnd"], "dc": "10 V"},
        {"op": "add", "load": "c_iso", "kind": "c", "at": ["iso", "rail:gnd"], "value": "1 nF"},
        {"op": "add", "analysis": "op", "kind": "op"},
        {"op": "add", "probe": "iso", "net": "iso"}
    ])
    .to_string();
    p.ok(&[
        "sim", "create", "Iso", "--ground", "rail:gnd", "--id", "iso", "--ops", &ops,
    ]);
    let ran = p.ok(&["sim", "run", "iso"]);
    assert_eq!(ran["passed"], true, "{ran}");
    assert_eq!(
        ran["ties"],
        json!([{"net": "iso", "ohms": 1e9,
                "left_out": [{"component": "d:u1", "refdes": "U1", "how": "missing"}]}])
    );
    let tied: Vec<&Value> = ran["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|w| w["code"] == "sim_net_tied")
        .collect();
    assert_eq!(tied.len(), 1, "{ran}");
    assert_eq!(tied[0]["details"]["net"], "iso");
    let text = p.ok(&["sim", "netlist", "iso"])["text"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(text.contains("rtie_iso iso 0 1e9\n"), "{text}");
    // Without the left-out part the same net is the bench's own mistake.
    p.ok(&["connect", "top/u1/1", "OUT"]);
    p.ok(&["sim", "edit", "iso", "--ops",
           r#"[{"op": "remove", "probe": "iso"}, {"op": "remove", "load": "c_iso"},
               {"op": "add", "node": "x"},
               {"op": "add", "load": "c_x1", "kind": "c", "at": ["node:x", "rail:gnd"], "value": "1 nF"},
               {"op": "add", "load": "c_x2", "kind": "c", "at": ["node:x", "rail:gnd"], "value": "1 nF"}]"#]);
    let ran = p.ok(&["sim", "run", "iso"]);
    assert_eq!(
        ran["findings"][0]["details"]["cause"], "sim_singular",
        "{ran}"
    );
}

/// `sim nets` (22.E, #1537 item 2): each net as a testbench writes it,
/// with its name, rail and voltage, ground, and the left-out parts that
/// touch it; and `sim_net_not_found` names the closest nets.
#[test]
fn sim_nets_lists_nets_as_a_testbench_writes_them() {
    let p = Pair::with_testbench_design();
    let v = p.ok(&["sim", "nets", "d"]);
    let nets = v["nets"].as_array().unwrap();
    let ids: Vec<&str> = nets.iter().map(|n| n["net"].as_str().unwrap()).collect();
    assert_eq!(ids, ["a", "out", "rail:gnd", "rail:vin"]);
    let vin = &nets[3];
    assert_eq!(
        (&vin["rail"], &vin["voltage"], &vin["ground"]),
        (&json!(true), &json!("10 V"), &json!(false))
    );
    let left: Vec<&str> = vin["left_out"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["refdes"].as_str().unwrap())
        .collect();
    assert_eq!(left, ["H1", "R3"]);
    assert_eq!(nets[1]["left_out"][0]["refdes"], "U1");
    // The fixture's GND declares no voltage, so it isn't ground by the
    // rule (a rail whose voltage reads 0 V, Q2337).
    assert_eq!(nets[2]["ground"], false);
    let ops = json!([{"op": "add", "probe": "o", "net": "otu"}]).to_string();
    let e = p.fails(
        &["sim", "create", "X", "--ground", "rail:gnd", "--ops", &ops],
        "sim_net_not_found",
        1,
    );
    assert_eq!(e["details"]["closest"][0], "out", "{e}");
}

/// `stop: "auto"` (22.E, #1537 item 4): the RC's transient stops once
/// its rise has a value and `out` has settled, long before its 1 ms
/// `max`, and says so; with a `max` too short it runs to `max` and warns
/// `sim_unsettled`.
#[test]
fn an_automatic_stop_ends_when_the_probes_settle() {
    let p = Pair::with_testbench_design();
    let rc = |max: &str| {
        json!([
        {"op": "add", "source": "vin", "kind": "v", "at": ["rail:vin", "rail:gnd"],
         "wave": {"pulse": ["0", "10 V", "0", "1 ns", "1 ns", "1 s", "2 s"]}},
        {"op": "add", "analysis": "tran", "kind": "tran", "stop": "auto", "max": max, "max_step": "50 ns"},
        {"op": "add", "probe": "out", "net": "out"},
        {"op": "add", "measure": "rise", "of": "out", "what": "rise_time", "analysis": "tran", "unit": "us"}
    ]).to_string()
    };
    p.ok(&[
        "sim",
        "create",
        "RC",
        "--ground",
        "rail:gnd",
        "--id",
        "rc",
        "--ops",
        &rc("1 ms"),
    ]);
    let ran = p.ok(&["sim", "run", "rc"]);
    let tran = &ran["analyses"][0];
    assert_eq!(tran["stopped"], "settled", "{tran}");
    let at = tran["stopped_at"].as_f64().unwrap();
    // 0.1 % of the swing over the last quarter: about nine τ.
    assert!(at > 30e-6 && at < 80e-6, "{at:e}");
    assert!(ran["measures"][0]["value"].as_f64().is_some());
    assert!(
        ran["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .all(|w| w["code"] != "sim_unsettled")
    );
    p.ok(&[
        "sim",
        "edit",
        "rc",
        "--ops",
        &json!([{"op": "set", "analysis": "tran", "max": "5 us"}]).to_string(),
    ]);
    let ran = p.ok(&["sim", "run", "rc"]);
    assert_eq!(ran["analyses"][0]["stopped"], "max", "{ran}");
    let w: Vec<&Value> = ran["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|w| w["code"] == "sim_unsettled")
        .collect();
    assert_eq!(w.len(), 1, "{ran}");
    assert_eq!(w[0]["details"]["analysis"], "tran");
}

/// `stop: "auto"` waits for a delayed stimulus (PR #1965's review): before
/// the pulse at 10 µs every probe is flat, which isn't settled while a
/// source's breakpoint lies ahead, so the run reaches the step, settles
/// after it, and the windowless `max` reads the step's top, not 0 V.
#[test]
fn an_automatic_stop_waits_for_a_delayed_stimulus() {
    let p = Pair::with_testbench_design();
    let ops = json!([
        {"op": "add", "source": "vin", "kind": "v", "at": ["rail:vin", "rail:gnd"],
         "wave": {"pulse": ["0", "10 V", "10 us", "1 us", "1 us", "1 s", "2 s"]}},
        {"op": "add", "analysis": "tran", "kind": "tran", "stop": "auto", "max": "1 ms", "step": "500 ns", "max_step": "500 ns"},
        {"op": "add", "probe": "out", "net": "out"},
        {"op": "add", "measure": "top", "of": "out", "what": "max", "analysis": "tran", "unit": "V"}
    ])
    .to_string();
    p.ok(&[
        "sim", "create", "Delayed", "--ground", "rail:gnd", "--id", "late", "--ops", &ops,
    ]);
    let ran = p.ok(&["sim", "run", "late"]);
    let tran = &ran["analyses"][0];
    assert_eq!(tran["stopped"], "settled", "{tran}");
    let at = tran["stopped_at"].as_f64().unwrap();
    assert!(at > 11e-6, "stopped at {at:e}, before the pulse");
    let out = tran["probes"]["out"].as_array().unwrap();
    let last = out.last().unwrap().as_f64().unwrap();
    let top = ran["measures"][0]["value"].as_f64().unwrap();
    assert!(last > 1.0, "{last}");
    assert!((top - last).abs() < 0.01 * last, "{top} against {last}");
}

/// `--suggest` changes a capacitor when the net's one part is one (PR
/// #1965's review): the breakout's VIN holds only C2 (1 µF; the LDO is
/// left out, the connector's pin 1 isn't in its model), driven here
/// through 1 kΩ, so its 0.5 V to 4.5 V rise is `ln 9 · 1 kΩ · C`: 2.2 ms
/// at 1 µF against 500 µs, 483 µs at 220 nF, 527 µs at 240 nF.
#[test]
fn a_failing_rise_time_suggests_a_verified_capacitor() {
    let p = Pair::breakout();
    for (path, text) in breakout_sim::files() {
        p.write(&format!("board/{path}"), &text);
    }
    for args in breakout_sim::bindings() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let ops = json!([
        {"op": "add", "node": "drv"},
        {"op": "add", "source": "vdrv", "kind": "v", "at": ["node:drv", "rail:gnd"],
         "wave": {"pulse": ["0", "5 V", "10 us", "1 ns", "1 ns", "1 s", "2 s"]}},
        {"op": "add", "load": "rdrv", "kind": "r", "at": ["node:drv", "rail:vin"], "value": "1k"},
        {"op": "add", "analysis": "tran", "kind": "tran", "stop": "3 ms", "max_step": "2 us"},
        {"op": "add", "probe": "vin", "net": "rail:vin"},
        {"op": "add", "measure": "rise", "of": "vin", "what": "rise_time", "analysis": "tran",
         "unit": "us", "low": "0.5 V", "high": "4.5 V", "limits": {"max": 500}}
    ])
    .to_string();
    p.ok(&[
        "sim", "create", "VIN rise", "--design", "board", "--ground", "rail:gnd", "--id", "vin",
        "--ops", &ops,
    ]);
    let ran = p.ok(&["sim", "run", "vin", "--suggest"]);
    let s = &ran["measures"][0]["suggest"];
    assert_eq!(
        (&s["part"], &s["param"], &s["value"]),
        (&json!("board:c2"), &json!("value"), &json!("220n")),
        "{ran}"
    );
    let want = ryu_math::ln(9.0) * 1e3 * 220e-9 * 1e6;
    let measured = s["measured"].as_f64().unwrap();
    assert!(
        (measured - want).abs() < 0.01 * want,
        "{measured} against {want}"
    );
    assert!(s["runs"].as_u64().unwrap() <= 8, "{s}");
}

/// `sim run --suggest` (22.E, #1537 item 5): on 47 kΩ pull-ups each
/// failing rise time names its line's one resistor and the nearest E24
/// value that passes (9.1 kΩ: 10 kΩ gives about 1,022 ns against 1000),
/// found by re-running the bench, so the value is verified; without
/// `--suggest` nothing extra runs.
#[test]
fn a_failing_rise_time_suggests_a_verified_pull_up() {
    let p = Pair::breakout();
    for (path, text) in breakout_sim::files() {
        p.write(&format!("board/{path}"), &text);
    }
    for args in breakout_sim::script()
        .into_iter()
        .chain(breakout_sim::weak())
    {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let plain = p.ok(&["sim", "run", "i2c"]);
    assert!(
        plain["measures"]
            .as_array()
            .unwrap()
            .iter()
            .all(|m| m.get("suggest").is_none()),
        "{plain}"
    );
    let ran = p.ok(&["sim", "run", "i2c", "--suggest"]);
    let want = breakout_sim::rise_time(9100.0) * 1e9;
    for (id, part) in [("sda_rise", "board:r1"), ("scl_rise", "board:r2")] {
        let m = ran["measures"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["id"] == id)
            .unwrap_or_else(|| panic!("{ran}"));
        let s = &m["suggest"];
        assert_eq!(
            (&s["part"], &s["param"], &s["value"]),
            (&json!(part), &json!("value"), &json!("9.1k")),
            "{s}"
        );
        let measured = s["measured"].as_f64().unwrap();
        assert!(
            (measured - want).abs() < 0.01 * want,
            "{measured} against {want}"
        );
        assert!(s["runs"].as_u64().unwrap() <= 8, "{s}");
    }
}

/// A testbench's own node (22.E, #1532): a 10 V source behind 1 kΩ, its
/// output `node:drv`, drives the divider's `out` (10 kΩ to ground
/// through r2), so `out` is 10·10/11 V. The node is `bench_drv` in the
/// text, its probe reads it, it merges into a refusal's names, and a
/// design net whose SPICE name is `bench_drv` refuses the testbench.
#[test]
fn a_testbench_drives_a_net_through_its_own_node() {
    let p = Pair::with_testbench_design();
    let ops = json!([
        {"op": "add", "node": "drv", "description": "the driver's output"},
        {"op": "add", "source": "vdrv", "kind": "v", "at": ["node:drv", "rail:gnd"], "dc": "10 V"},
        {"op": "add", "load": "rdrv", "kind": "r", "at": ["node:drv", "out"], "value": "1k"},
        {"op": "add", "analysis": "op", "kind": "op"},
        {"op": "add", "probe": "out", "net": "out"},
        {"op": "add", "probe": "drv", "net": "node:drv"}
    ])
    .to_string();
    let made = p.ok(&[
        "sim", "create", "Driver", "--ground", "rail:gnd", "--id", "drv", "--ops", &ops,
    ]);
    assert_eq!(
        made["bench"]["nodes"],
        json!([{"id": "drv", "description": "the driver's output"}])
    );
    let file = fs::read_to_string(p.direct.join("board/sims/drv.json")).unwrap();
    assert!(file.contains("\"format\": 2"), "{file}");
    let ran = p.ok(&["sim", "run", "drv"]);
    let op = &ran["analyses"][0];
    let at = |probe: &str| op["probes"][probe][0].as_f64().unwrap();
    assert!((at("out") - 100.0 / 11.0).abs() < 1e-9, "{op}");
    assert!((at("drv") - 10.0).abs() < 1e-9, "{op}");
    let text = p.ok(&["sim", "netlist", "drv"])["text"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(text.contains("* node bench_drv = node:drv\n"), "{text}");
    assert!(text.contains("r_rdrv bench_drv out 1000\n"), "{text}");
    // A node no second element touches is refused at its pointer.
    let e = p.fails(
        &[
            "sim",
            "edit",
            "drv",
            "--ops",
            r#"[{"op": "remove", "load": "rdrv"}]"#,
        ],
        "invalid_document",
        1,
    );
    assert_eq!(
        (&e["details"]["pointer"], &e["details"]["reason"]),
        (&json!("/nodes/0"), &json!("node_dangling"))
    );
    // A design net named as the node would be refuses the run, naming it.
    p.ok(&["net", "add", "top", "BENCH_DRV", "--id", "bench_drv"]);
    p.ok(&["connect", "top/u1/1", "BENCH_DRV"]);
    let e = p.fails(&["sim", "run", "drv"], "invalid_document", 1);
    assert_eq!(
        (&e["details"]["reason"], &e["details"]["entity"]),
        (&json!("node_taken"), &json!("bench_drv"))
    );
}

/// Testbenches run (ryueda 12.C), in process and through the daemon: a
/// divider's operating point with a pin's and a source's current, the
/// parts inferred, excluded and left out, a placed value over a
/// library's, an RC's step against its closed form, a model file that
/// includes another, refusals naming the part or the net, and `sim
/// netlist`'s text the same bytes every time.
#[test]
fn testbenches_run_from_the_cli() {
    let p = Pair::with_testbench_design();
    let div = json!([
        {"op": "add", "source": "vin", "kind": "v", "at": ["rail:vin", "rail:gnd"], "dc": "10 V"},
        {"op": "add", "analysis": "op", "kind": "op"},
        {"op": "add", "probe": "out", "net": "out"},
        {"op": "add", "probe": "ir2", "pin": "r2/1"},
        {"op": "add", "probe": "iv", "source": "vin"}
    ])
    .to_string();
    p.ok(&[
        "sim", "create", "Divider", "--ground", "rail:gnd", "--id", "div", "--ops", &div,
    ]);
    let ran = p.ok(&["sim", "run", "div"]);
    let op = &ran["analyses"][0];
    assert_eq!(
        (&op["id"], &op["kind"], &op["points"]),
        (&json!("op"), &json!("op"), &json!(1))
    );
    let at = |probe: &str| op["probes"][probe][0].as_f64().unwrap();
    assert!((at("out") - 5.0).abs() < 1e-9, "{op}");
    // 0.5 mA into r2 at pin 1, and out of the source's plus side.
    assert!((at("ir2") - 5e-4).abs() < 1e-12, "{op}");
    assert!((at("iv") + 5e-4).abs() < 1e-12, "{op}");
    let refs = |list: &Value| -> Vec<String> {
        list.as_array()
            .unwrap()
            .iter()
            .map(|x| x["component"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(refs(&ran["inferred"]), ["d:c1", "d:l1", "d:r1"]);
    assert_eq!(
        ran["inferred"][0],
        json!({"component": "d:c1", "refdes": "C1", "libcomp": "lib/self/libcomp/c_1n",
               "builtin": "c", "value": "1nF"})
    );
    assert_eq!(refs(&ran["excluded"]), ["d:h1", "d:r3"]);
    assert_eq!(
        (&ran["excluded"][0]["by"], &ran["excluded"][1]["by"]),
        (&json!("binding"), &json!("parameter"))
    );
    assert_eq!(refs(&ran["missing"]), ["d:u1"]);
    // A part left out is a finding (12.C part 4), not a warning beside it.
    assert_eq!(ran["warnings"], json!([]));
    let found: Vec<(&Value, &Value, &Value)> = ran["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| (&w["code"], &w["severity"], &w["details"]["component"]))
        .collect();
    assert_eq!(
        found,
        [(
            &json!("sim_model_missing"),
            &json!("warning"),
            &json!("d:u1")
        )]
    );
    assert_eq!(ran["passed"], true);

    // The RC: 10 V through 5 kΩ (r1 beside r2) into 1 nF, a 5 µs step.
    let rc = json!([
        {"op": "add", "source": "vin", "kind": "v", "at": ["rail:vin", "rail:gnd"],
         "wave": {"pulse": ["0", "10 V", "0", "1 ns", "1 ns", "1 s", "2 s"]}},
        {"op": "add", "analysis": "tran", "kind": "tran", "stop": "25 us", "max_step": "50 ns"},
        {"op": "add", "probe": "out", "net": "out"}
    ])
    .to_string();
    p.ok(&[
        "sim", "create", "RC", "--ground", "rail:gnd", "--id", "rc", "--ops", &rc,
    ]);
    let ran = p.ok(&["sim", "run", "RC"]);
    let tran = &ran["analyses"][0];
    assert_eq!(tran["scale"], "time");
    let (x, out) = (
        tran["x"].as_array().unwrap(),
        tran["probes"]["out"].as_array().unwrap(),
    );
    assert!(x.len() > 100 && x.len() == out.len(), "{}", x.len());
    for (t, v) in x.iter().zip(out) {
        let (t, v) = (t.as_f64().unwrap(), v.as_f64().unwrap());
        let want = 5.0 * (1.0 - ryu_math::exp(-t / 5e-6));
        assert!((v - want).abs() < 0.02, "t {t}: {v} against {want}");
    }
    assert!(tran["log"]["accepted"].as_u64().unwrap() > 0);

    // A placement without its own value reads the library's placeholder.
    p.ok(&["component", "add", "top", "--of", "r", "--id", "r5"]);
    p.ok(&["connect", "top/r5/1", "OUT"]);
    p.ok(&["connect", "top/r5/2", "rail:gnd"]);
    let e = p.fails(&["sim", "run", "div"], "sim_value_invalid", 1);
    assert_eq!(
        (
            &e["details"]["component"],
            &e["details"]["value"],
            &e["details"]["sim"]
        ),
        (&json!("d:r5"), &json!("R"), &json!("div"))
    );
    p.ok(&["component", "delete", "top/r5"]);

    // A subcircuit in a file another includes: a buffer of gain 2.
    p.write(
        "board/library/spice/amp.lib",
        "* buffers\n.include amp_parts.lib\n",
    );
    p.write(
        "board/library/spice/amp_parts.lib",
        ".subckt BUF in out\ne1 out 0 in 0 2\nrl out 0 1k\n.ends\n",
    );
    p.ok(&["libcomp", "create", "Buf", "--symbol", "r", "--prefix", "U"]);
    p.ok(&[
        "libcomp",
        "sim",
        "set",
        "buf",
        "--model",
        "amp.lib:BUF",
        "--pins",
        "1,2",
    ]);
    p.ok(&["component", "add", "top", "--of", "buf", "--id", "a1"]);
    p.ok(&["net", "add", "top", "AMP", "--id", "amp"]);
    p.ok(&["connect", "top/a1/1", "OUT"]);
    p.ok(&["connect", "top/a1/2", "AMP"]);
    p.ok(&[
        "sim",
        "edit",
        "div",
        "--ops",
        r#"[{"op": "add", "probe": "amp", "net": "amp"}]"#,
    ]);
    let ran = p.ok(&["sim", "run", "div"]);
    let amp = ran["analyses"][0]["probes"]["amp"][0].as_f64().unwrap();
    assert!((amp - 10.0).abs() < 1e-9, "{ran}");

    // The text a run runs, its includes absolute: the same bytes again,
    // and in a file with --out.
    let net = p.ok(&["sim", "netlist", "div"]);
    assert_eq!(p.ok(&["sim", "netlist", "div"]), net);
    // One net index a circuit, however many nets it names (#1757).
    assert_eq!(
        p.stage_count("board", &["sim", "netlist", "div"], "sim.net_index"),
        1
    );
    let abs = |file: &str| {
        let sep = std::path::MAIN_SEPARATOR;
        format!("<root>{sep}board{sep}library{sep}spice{sep}{file}")
    };
    assert_eq!(
        net["text"],
        format!(
            "* ryueda testbench div (Divider), design d\n\
         * node 0 = d:rail:gnd\n\
         * node a = d:a\n\
         * node amp = d:amp\n\
         * node out = d:out\n\
         * node out_ir2 = d:out\n\
         * node rail_vin = d:rail:vin\n\
         .include \"{}\"\n\
         x_a1 out amp buf\n\
         c_c1 out 0 1e-9\n\
         l_l1 rail_vin a 0.000001\n\
         r_r1 a out 10000\n\
         v_probe_ir2 out out_ir2 0\n\
         r_r2 out_ir2 0 10000\n\
         v_vin rail_vin 0 dc 10\n\
         .op\n\
         .end\n",
            abs("amp.lib")
        )
    );
    assert_eq!(
        net["includes"],
        json!([
            {"name": "amp.lib", "path": "library/spice/amp.lib",
             "file": abs("amp.lib"),
             "blake3": blake3::hash(b"* buffers\n.include amp_parts.lib\n").to_hex().to_string()},
            {"name": "amp_parts.lib", "path": "library/spice/amp_parts.lib",
             "file": abs("amp_parts.lib"),
             "blake3": blake3::hash(b".subckt BUF in out\ne1 out 0 in 0 2\nrl out 0 1k\n.ends\n").to_hex().to_string()},
            {"name": "library/spice/amp.lib", "path": "library/spice/amp.lib",
             "file": abs("amp.lib"),
             "blake3": blake3::hash(b"* buffers\n.include amp_parts.lib\n").to_hex().to_string()},
        ])
    );
    let written = p.ok(&["sim", "netlist", "div", "--out", "div.cir"]);
    assert_eq!(
        (&written["out"], written.get("text")),
        (&json!("div.cir"), None)
    );
    let mut file = fs::read_to_string(p.direct.join("board/div.cir")).unwrap();
    for form in root_spellings(&p.direct) {
        file = file.replace(form, "<root>");
    }
    assert_eq!(file, net["text"].as_str().unwrap());

    // A model file that no longer defines the binding's subcircuit: the
    // refusal names the part's library component.
    p.write("board/library/spice/amp_parts.lib", "* nothing\n");
    let e = p.fails(&["sim", "run", "div"], "sim_model_not_found", 1);
    assert_eq!(e["details"]["path"], "library/components/buf.json");
    p.write(
        "board/library/spice/amp_parts.lib",
        ".subckt BUF in out\ne1 out 0 in 0 2\nrl out 0 1k\n.ends\n",
    );
    // A net the testbench names that the design no longer has.
    p.write(
        "board/sims/bad.json",
        "{\n  \"design\": \"d\",\n  \"format\": 1,\n  \"ground\": \"nope\",\n  \"kind\": \"ryueda.sim\",\n  \"name\": \"Bad\"\n}\n",
    );
    let e = p.fails(&["sim", "run", "bad"], "sim_net_not_found", 1);
    assert_eq!(
        (&e["details"]["net"], &e["details"]["path"]),
        (&json!("nope"), &json!("sims/bad.json"))
    );
    p.fails(&["sim", "netlist", "bad"], "sim_net_not_found", 1);
    // A net by its name, as every command reads one (ryueda 18.B).
    p.write(
        "board/sims/named.json",
        "{\n  \"design\": \"d\",\n  \"format\": 1,\n  \"ground\": \"GND\",\n  \"kind\": \"ryueda.sim\",\n  \"name\": \"Named\"\n}\n",
    );
    p.ok(&["sim", "netlist", "named"]);
    p.fails(&["sim", "run", "nope"], "not_found", 1);
}

/// A measure's value in a run's answer, and its verdict.
fn measured(ran: &Value, id: &str) -> (f64, String) {
    let m = ran["measures"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == id)
        .unwrap_or_else(|| panic!("no measure {id}: {ran}"));
    (
        m["value"].as_f64().unwrap(),
        m["verdict"].as_str().unwrap().to_owned(),
    )
}

/// Round sim-1's finding: an open-drain driver letting go, written as
/// an agent would, with a switch load (12.C Task 55). SDA is held low
/// through 10 Ω until 1 µs, then the pull-up charges the line: its rise
/// from 0.99 V to 2.31 V is the closed form's, 479.58 ns with 4k7, and
/// 4956.2 ns with 47 kΩ, with nothing tuned to the pull-up.
#[test]
fn a_switch_load_lets_an_open_drain_line_go_whatever_its_pull_up() {
    let p = Pair::breakout();
    for (path, text) in breakout_sim::files() {
        p.write(&format!("board/{path}"), &text);
    }
    for args in breakout_sim::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let ops = json!([
        {"op": "add", "source": "vin", "kind": "v", "at": ["rail:vin", "rail:gnd"], "dc": "5 V"},
        {"op": "add", "source": "vdd", "kind": "v", "at": ["rail:v3v3", "rail:gnd"], "dc": "3.3 V"},
        {"op": "add", "load": "c_sda", "kind": "c", "at": ["sda", "rail:gnd"], "value": "100 pF"},
        {"op": "add", "load": "od", "kind": "s", "at": ["sda", "rail:gnd"], "off": "1 us", "ron": "10 ohm"},
        {"op": "add", "analysis": "tran", "kind": "tran", "stop": "40 us", "max_step": "2 ns"},
        {"op": "add", "probe": "sda", "net": "sda"},
        {"op": "add", "measure": "rise", "of": "sda", "what": "rise_time", "analysis": "tran",
         "unit": "ns", "from": "1 us", "low": "0.99 V", "high": "2.31 V", "limits": {"max": 1000}}
    ])
    .to_string();
    p.ok(&[
        "sim",
        "create",
        "Open drain",
        "--design",
        "board",
        "--ground",
        "rail:gnd",
        "--id",
        "od",
        "--ops",
        &ops,
    ]);
    let rise = |ran: &Value| -> f64 {
        let m = ran["measures"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["id"] == "rise")
            .unwrap_or_else(|| panic!("{ran}"));
        m["value"].as_f64().unwrap_or_else(|| panic!("{m}"))
    };
    let ran = p.ok(&["sim", "run", "od"]);
    let t = rise(&ran);
    assert!((t - 479.58).abs() < 0.01 * 479.58, "{t} ns: {ran}");
    assert_eq!(ran["passed"], true, "{ran}");
    // The netlist: a switch, its model and its control, 1 V until 1 µs.
    let net = p.ok(&["sim", "netlist", "od"]);
    let text = net["text"].as_str().unwrap_or_else(|| panic!("{net}"));
    assert!(text.contains(" sw vt=0.5 vh=0 ron=10 roff="), "{text}");
    assert!(
        text.contains("pwl(0.0 1.0 1e-6 1.0 1.000001e-6 0.0)"),
        "{text}"
    );
    // The weak pull-ups: the same switch, nothing retuned, a slow rise.
    for args in breakout_sim::weak() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let ran = p.ok(&["sim", "run", "od"]);
    let t = rise(&ran);
    assert!((t - 4956.2).abs() < 0.01 * 4956.2, "{t} ns: {ran}");
    assert_eq!(ran["passed"], false, "{ran}");
    // A switch with neither time, a value, or ron above roff is refused.
    for (load, reason) in [
        (
            json!({"op": "add", "load": "s2", "kind": "s", "at": ["scl", "rail:gnd"]}),
            "missing_param",
        ),
        (
            json!({"op": "add", "load": "s2", "kind": "s", "at": ["scl", "rail:gnd"], "on": "1 us", "value": "1k"}),
            "not_taken",
        ),
        (
            json!({"op": "add", "load": "s2", "kind": "s", "at": ["scl", "rail:gnd"], "on": "1 us", "ron": "1 Mohm", "roff": "1k"}),
            "reversed",
        ),
    ] {
        let e = p.fails(
            &["sim", "edit", "od", "--ops", &json!([load]).to_string()],
            "invalid_document",
            1,
        );
        assert!(e.to_string().contains(reason), "{reason}: {e}");
    }
}

/// The breakout's I²C bus (ryueda 12.C, `support/breakout_sim.rs`), in
/// process and through the daemon: with its 4.7 kΩ pull-ups each line
/// rises from 0.99 V to 2.31 V (30 % and 70 % of its 3.3 V VDD) in
/// 480 ns, its closed form within 1 %, under
/// standard mode's 1000 ns; swapped to 47 kΩ, ten times slower, each
/// measure fails as a `sim_measure` finding and the testbench with it;
/// swapped back, it passes again.
#[test]
fn the_breakouts_i2c_bus_rises_in_time_with_its_pull_ups_and_not_with_weak_ones() {
    let p = Pair::breakout();
    for (path, text) in breakout_sim::files() {
        p.write(&format!("board/{path}"), &text);
    }
    for args in breakout_sim::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let ran = p.ok(&["sim", "run", "i2c"]);
    let listed = |key: &str| -> Vec<String> {
        ran[key]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x["component"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(listed("excluded"), ["board:u2"], "{ran}");
    assert_eq!(listed("missing"), Vec::<String>::new(), "{ran}");
    assert_eq!(
        listed("inferred"),
        ["board:c2", "board:c3", "board:s1/c1"],
        "{ran}"
    );
    // Round sim-1: every part reached, bound ones too, with how it
    // simulates and the value or model it runs with.
    let parts = ran["parts"].as_array().unwrap();
    let how: Vec<(&str, &str)> = parts
        .iter()
        .map(|x| (x["component"].as_str().unwrap(), x["how"].as_str().unwrap()))
        .collect();
    for (c, h) in [
        ("board:c2", "inferred"),
        ("board:c3", "inferred"),
        ("board:s1/c1", "inferred"),
        ("board:u2", "excluded"),
        ("board:r1", "bound"),
        ("board:r2", "bound"),
    ] {
        assert!(how.contains(&(c, h)), "{c} {h}: {how:?}");
    }
    let r1 = parts.iter().find(|x| x["component"] == "board:r1").unwrap();
    assert_eq!(
        (&r1["builtin"], &r1["value"], &r1["refdes"]),
        (&json!("r"), &json!("4k7"), &json!("R1")),
        "{r1}"
    );
    let models: Vec<&Value> = parts.iter().filter(|x| x["model"].is_string()).collect();
    assert!(
        models
            .iter()
            .any(|x| x["model"] == "BME280_PINS" && x["file"] == "library/spice/ryu_i2c.lib"),
        "{models:?}"
    );
    let total = ["inferred", "excluded", "missing"]
        .iter()
        .map(|k| ran[*k].as_array().unwrap().len())
        .sum::<usize>()
        + how.iter().filter(|(_, h)| *h == "bound").count();
    assert_eq!(parts.len(), total, "{ran}");
    let want = breakout_sim::rise_time(4.7e3) * 1e9;
    for id in ["sda_rise", "scl_rise"] {
        let (ns, verdict) = measured(&ran, id);
        println!("{id}: {ns} ns, ideally {want}");
        assert!(
            (ns - want).abs() < 0.01 * want,
            "{id}: {ns} ns against {want}"
        );
        assert_eq!(verdict, "pass", "{ran}");
    }
    assert_eq!(
        (&ran["passed"], &ran["findings"]),
        (&json!(true), &json!([]))
    );

    // Too weak: ten times the time constant.
    for args in breakout_sim::weak() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let ran = p.ok(&["sim", "run", "i2c"]);
    let want = breakout_sim::rise_time(47e3) * 1e9;
    for id in ["sda_rise", "scl_rise"] {
        let (ns, verdict) = measured(&ran, id);
        println!("{id}, weak: {ns} ns, ideally {want}");
        assert!(
            (ns - want).abs() < 0.01 * want,
            "{id}: {ns} ns against {want}"
        );
        assert_eq!(verdict, "fail", "{ran}");
    }
    let found: Vec<(&Value, &Value)> = ran["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| (&f["id"], &f["code"]))
        .collect();
    assert_eq!(
        found,
        [
            (&json!("sim:i2c:sda_rise"), &json!("sim_measure")),
            (&json!("sim:i2c:scl_rise"), &json!("sim_measure"))
        ],
        "{ran}"
    );
    assert_eq!(ran["passed"], false);

    for args in breakout_sim::strong() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    assert_eq!(p.ok(&["sim", "run", "i2c"])["passed"], true);
}

/// Round sim-1, then 22.E (#1537 item 1): the breakout with its LDO
/// excluded and no source on VIN leaves VIN holding only C2. Sim-1
/// refused that as `sim_singular`; now VIN is tied to ground by 1 GΩ,
/// the run passes, and the warning and `ties` name U2, the part left out
/// that touches it.
#[test]
fn a_net_only_an_excluded_ldo_holds_is_tied_to_ground() {
    let p = Pair::breakout();
    for (path, text) in breakout_sim::files() {
        p.write(&format!("board/{path}"), &text);
    }
    for args in breakout_sim::bindings() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let ops = json!([
        {"op": "add", "source": "vdd", "kind": "v", "at": ["rail:v3v3", "rail:gnd"], "dc": "3.3 V"},
        {"op": "add", "analysis": "op", "kind": "op"},
        {"op": "add", "probe": "sda", "net": "sda"}
    ])
    .to_string();
    p.ok(&[
        "sim",
        "create",
        "VIN floats",
        "--design",
        "board",
        "--ground",
        "rail:gnd",
        "--id",
        "nvin",
        "--ops",
        &ops,
    ]);
    let ran = p.ok(&["sim", "run", "nvin"]);
    assert_eq!(ran["passed"], true, "{ran}");
    assert_eq!(ran["findings"], json!([]), "{ran}");
    let left = json!([{"component": "board:u2", "refdes": "U2", "how": "excluded"}]);
    assert_eq!(
        ran["ties"],
        json!([{"net": "rail:vin", "ohms": 1e9, "left_out": left}]),
        "{ran}"
    );
    let w: Vec<&Value> = ran["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|w| w["code"] == "sim_net_tied")
        .collect();
    assert_eq!(w.len(), 1, "{ran}");
    assert_eq!(w[0]["details"]["left_out"], left);
    assert!(w[0]["message"].as_str().unwrap().contains("U2"), "{ran}");
}

/// The Sallen-Key low-pass (ryueda 12.C, `support/sallen_key.rs`), in
/// process and through the daemon: its AC response through the
/// GBW-limited macromodel is the ideal closed form's (f0 1.073 kHz, Q
/// 0.742) within the tolerance the macromodel's 10 MHz allows, at 100 Hz,
/// 1 kHz and 10 kHz and in its −3 dB bandwidth, and every limit passes.
#[test]
fn a_sallen_keys_response_is_its_closed_form() {
    let p = Pair::projects();
    for (path, text) in sallen_key::files() {
        p.write(&format!("board/{path}"), &text);
    }
    for args in sallen_key::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let ran = p.ok(&["sim", "run", "ac"]);
    assert_eq!(ran["passed"], true, "{ran}");
    assert_eq!(ran["analyses"][0]["points"], 401, "{ran}");
    for (id, f) in [("g100", 100.0), ("g1k", 1e3), ("g10k", 1e4)] {
        let (db, verdict) = measured(&ran, id);
        let (want, tol) = (sallen_key::gain_db(f), sallen_key::gain_tolerance(f));
        println!("{id}: {db} dB, ideally {want} ± {tol}");
        assert!(
            (db - want).abs() <= tol,
            "{id}: {db} dB against {want} ± {tol}"
        );
        assert_eq!(verdict, "pass");
    }
    let (hz, verdict) = measured(&ran, "bw");
    let want = sallen_key::bandwidth(10.0);
    let tol = sallen_key::bandwidth_tolerance();
    println!("bandwidth: {hz} Hz, ideally {want} ± {}", tol * want);
    assert!(
        (hz - want).abs() <= tol * want,
        "bandwidth {hz} Hz against {want} ± {}",
        tol * want
    );
    assert_eq!(verdict, "pass");
}

/// Testbenches' measures, findings and files (ryueda 12.C), in process
/// and through the daemon: an RC's rise time against RC·ln 9, a limit
/// failed as `sim_measure` with its deterministic ID, a crossing never
/// reached as `sim_measure` with no value, a run the engine refuses as
/// `sim_failed`, `--brief` without vectors, and `--out` writing each
/// analysis's CSV, JSON, SVG and PNG.
#[test]
fn testbench_measures_findings_and_files_from_the_cli() {
    let p = Pair::with_testbench_design();
    // 10 V through r1 into r2 beside c1: 5 V through 5 kΩ into 1 nF, τ = 5 µs.
    let rc = json!([
        {"op": "add", "source": "vin", "kind": "v", "at": ["rail:vin", "rail:gnd"],
         "wave": {"pulse": ["0", "10 V", "0", "1 ns", "1 ns", "1 s", "2 s"]}},
        {"op": "add", "analysis": "op", "kind": "op"},
        {"op": "add", "analysis": "tran", "kind": "tran", "stop": "100 us", "max_step": "50 ns"},
        {"op": "add", "probe": "out", "net": "out"},
        {"op": "add", "measure": "rise", "of": "out", "what": "rise_time", "analysis": "tran",
         "unit": "ns", "limits": {"max": 20000}},
        {"op": "add", "measure": "slow", "of": "out", "what": "rise_time", "analysis": "tran",
         "unit": "us", "limits": {"max": 10}},
        {"op": "add", "measure": "late", "of": "out", "what": "crossing", "analysis": "tran",
         "unit": "us", "level": "9 V"},
        {"op": "add", "measure": "top", "of": "out", "what": "max", "analysis": "tran",
         "unit": "V"}
    ])
    .to_string();
    p.ok(&[
        "sim", "create", "RC", "--ground", "rail:gnd", "--id", "rc", "--ops", &rc,
    ]);
    let ran = p.ok(&["sim", "run", "rc"]);
    let m = |id: &str| -> Value {
        ran["measures"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["id"] == id)
            .cloned()
            .unwrap()
    };
    // 5 µs·ln 9 is 10.986 µs: within 20 µs, over 10 µs.
    let rise = m("rise");
    assert!(
        (rise["value"].as_f64().unwrap() - 5000.0 * ryu_math::ln(9.0)).abs() < 10.0,
        "{rise}"
    );
    assert_eq!(
        (&rise["verdict"], rise.get("finding")),
        (&json!("pass"), None)
    );
    let slow = m("slow");
    assert_eq!(
        (&slow["verdict"], &slow["finding"]),
        (&json!("fail"), &json!("sim:rc:slow"))
    );
    let late = m("late");
    assert_eq!(
        (&late["verdict"], &late["reason"], late.get("value")),
        (&json!("unmeasured"), &json!("no_crossing"), None)
    );
    assert_eq!(m("top")["verdict"], "report");
    assert!((m("top")["value"].as_f64().unwrap() - 5.0).abs() < 1e-3);
    let codes: Vec<(&str, &str)> = ran["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| (f["code"].as_str().unwrap(), f["id"].as_str().unwrap()))
        .collect();
    assert_eq!(
        codes[..2],
        [
            ("sim_measure", "sim:rc:slow"),
            ("sim_measure", "sim:rc:late")
        ]
    );
    assert_eq!(codes[2].0, "sim_model_missing");
    let f = &ran["findings"][0];
    assert_eq!(
        (
            &f["severity"],
            &f["design"],
            &f["details"]["max"],
            &f["details"]["unit"]
        ),
        (&json!("error"), &json!("d"), &json!(10.0), &json!("us"))
    );
    assert_eq!(f["details"]["value"], slow["value"]);
    assert_eq!(
        (&ran["passed"], &ran["errors"], &ran["waived"]),
        (&json!(false), &json!(2), &json!(0))
    );

    // --brief: measures and verdicts, no vectors.
    let brief = p.ok(&["sim", "run", "rc", "--brief"]);
    assert_eq!(brief["measures"], ran["measures"]);
    assert_eq!(brief["findings"], ran["findings"]);
    assert_eq!(brief["analyses"][1]["points"], ran["analyses"][1]["points"]);
    assert!(
        brief["analyses"][1].get("x").is_none() && brief["analyses"][1].get("probes").is_none()
    );
    // Round sim-2: brief means brief: no parts lists and no warnings, only
    // the measures, the findings and whether it passed.
    for k in ["parts", "inferred", "excluded", "missing", "warnings"] {
        assert!(brief.get(k).is_none(), "{k} in a brief answer: {brief}");
    }
    assert_eq!(brief["passed"], ran["passed"]);

    // --out: each analysis's CSV and JSON, and each sweep's SVG and PNG.
    let out = p.ok(&["sim", "run", "rc", "--out", "plots"]);
    assert_eq!(out["out"], "plots");
    assert_eq!(
        out["files"],
        json!([
            "op.csv",
            "op.json",
            "tran.csv",
            "tran.json",
            "tran.svg",
            "tran.png"
        ])
    );
    for top in [&p.direct, &p.daemon] {
        let dir = top.join("board/plots");
        let csv = fs::read_to_string(dir.join("tran.csv")).unwrap();
        let rows: Vec<&str> = csv.lines().collect();
        assert_eq!(rows[0], "time,out");
        assert_eq!(
            rows.len() - 1,
            ran["analyses"][1]["points"].as_u64().unwrap() as usize
        );
        assert_eq!(
            fs::read_to_string(dir.join("op.csv"))
                .unwrap()
                .lines()
                .count(),
            2
        );
        let j: Value =
            serde_json::from_str(&fs::read_to_string(dir.join("tran.json")).unwrap()).unwrap();
        assert_eq!(j["x"], ran["analyses"][1]["x"]);
        assert_eq!(j["probes"]["out"], ran["analyses"][1]["probes"]["out"]);
        let svg = fs::read_to_string(dir.join("tran.svg")).unwrap();
        assert!(svg.contains(">RC (rc): tran</text>") && svg.contains(">time (\u{b5}s)</text>"));
        let png = fs::read(dir.join("tran.png")).unwrap();
        assert_eq!(&png[1..4], b"PNG");
    }
    let png = |top: &std::path::Path| fs::read(top.join("board/plots/tran.png")).unwrap();
    assert_eq!(png(&p.direct), png(&p.daemon));

    // A run the engine refuses: sim_failed, with the refusal as its cause.
    p.write(
        "board/sims/capped.json",
        "{\n  \"analyses\": [\n    {\n      \"id\": \"tran\",\n      \"kind\": \"tran\",\n      \"stop\": \"100 us\"\n    }\n  ],\n  \"design\": \"d\",\n  \"format\": 1,\n  \"ground\": \"rail:gnd\",\n  \"kind\": \"ryueda.sim\",\n  \"limits\": {\n    \"time_points\": 10\n  },\n  \"name\": \"Capped\"\n}\n",
    );
    let ran = p.ok(&["sim", "run", "capped"]);
    let f = &ran["findings"][0];
    assert_eq!(
        (
            &f["code"],
            &f["id"],
            &f["details"]["cause"],
            &f["details"]["analysis"]
        ),
        (
            &json!("sim_failed"),
            &json!("sim:capped"),
            &json!("sim_cap_exceeded"),
            &json!("tran")
        )
    );
    assert_eq!(f["details"]["error"]["details"]["cap"], "time_points");
    assert_eq!(
        (&ran["passed"], &ran["analyses"]),
        (&json!(false), &json!([]))
    );
}

/// The divider's testbench `div` (ryueda 12.C): 10 V across r1 and r2,
/// 10k each, its operating point, and `out` measured against `limits`.
fn divider_bench(p: &Pair, limits: Value) {
    let ops = json!([
        {"op": "add", "source": "vin", "kind": "v", "at": ["rail:vin", "rail:gnd"], "dc": "10 V"},
        {"op": "add", "analysis": "op", "kind": "op"},
        {"op": "add", "probe": "out", "net": "out"},
        {"op": "add", "measure": "half", "of": "out", "what": "value_at", "analysis": "op",
         "unit": "V", "limits": limits}
    ])
    .to_string();
    p.ok(&[
        "sim", "create", "Divider", "--ground", "rail:gnd", "--id", "div", "--ops", &ops,
    ]);
}

/// Testbench runs kept by their inputs (ryueda 12.C), in process and
/// through the daemon, on one disk cache: a run's key names its entry; a
/// testbench written again with the same bytes has the same key and
/// answer; a value moved, in the testbench or the design, is another
/// key; an entry that doesn't read is run again and written again.
#[test]
fn testbench_runs_are_kept_by_their_inputs() {
    let p = Pair::with_testbench_design();
    divider_bench(&p, json!({"min": 4.9, "max": 5.1}));
    let first = p.ok(&["sim", "run", "div"]);
    let key = first["key"].as_str().unwrap().to_owned();
    assert_eq!(key.len(), 64);
    let entry = p
        .run
        .with_file_name("cache")
        .join("sims/v1")
        .join(format!("{key}.json"));
    let kept = fs::read(&entry).unwrap();
    // The same bytes written again: the same key and answer.
    for top in [&p.direct, &p.daemon] {
        let f = top.join("board/sims/div.json");
        let bytes = fs::read(&f).unwrap();
        fs::write(&f, bytes).unwrap();
    }
    assert_eq!(p.ok(&["sim", "run", "div"]), first);
    // A value moved in the testbench: another key, another answer.
    p.ok(&[
        "sim",
        "edit",
        "div",
        "--ops",
        r#"[{"op": "set", "source": "vin", "dc": "12 V"}]"#,
    ]);
    let moved = p.ok(&["sim", "run", "div"]);
    assert_ne!(moved["key"], first["key"]);
    assert_eq!(moved["measures"][0]["value"], 6.0);
    assert_eq!(moved["errors"], 1);
    // And back: the first key again, answered as before.
    p.ok(&[
        "sim",
        "edit",
        "div",
        "--ops",
        r#"[{"op": "set", "source": "vin", "dc": "10 V"}]"#,
    ]);
    assert_eq!(p.ok(&["sim", "run", "div"]), first);
    // A value moved in the design: another key.
    p.ok(&["component", "edit", "top/r2", "--value", "30k"]);
    let design = p.ok(&["sim", "run", "div"]);
    assert_ne!(design["key"], first["key"]);
    assert_eq!(design["measures"][0]["value"], 7.5);
    p.ok(&["component", "edit", "top/r2", "--value", "10k"]);
    // An entry that doesn't read: a miss, run and written again.
    fs::write(&entry, "{\"kind\": \"ryueda.sim-run\"").unwrap();
    assert_eq!(p.ok(&["sim", "run", "div"]), first);
    assert_eq!(fs::read(&entry).unwrap(), kept);
}

/// Watchers of `sims` hear each testbench run (ryueda 12.C): its
/// testbench, design, key and verdict, and, run again, that the
/// session's cache answered.
#[test]
fn watchers_hear_of_testbench_runs() {
    let p = Pair::with_testbench_design();
    divider_bench(&p, json!({"max": 4}));
    let board = p.daemon.join("board");
    let mut watch = ryueda_std(&p.run);
    watch.current_dir(&board).args([
        "--as",
        "watcher",
        "watch",
        "--topic",
        "sims",
        "--count",
        "2",
        "--timeout",
        "20",
    ]);
    let child = watch
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let waiting = std::thread::spawn(move || child.wait_with_output().unwrap());
    let attached = || {
        let (_, v) = p.run_in(&p.daemon, "board", &["participants"]);
        v["result"]["participants"]
            .as_array()
            .is_some_and(|l| l.iter().any(|x| x["name"] == "watcher"))
    };
    for _ in 0..200 {
        if attached() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    // Nothing says when the watcher has subscribed: run until it has
    // heard two.
    let mut key = Value::Null;
    while !waiting.is_finished() {
        let (code, v) = p.run_in(&p.daemon, "board", &["--as", "runner", "sim", "run", "div"]);
        assert_eq!(code, 0, "{v}");
        key = v["result"]["key"].clone();
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let (code, v) = parse(waiting.join().unwrap(), &p.daemon);
    assert_eq!(code, 0, "{v}");
    let notes = v["result"]["notifications"].as_array().unwrap();
    assert_eq!(notes.len(), 2, "{v}");
    for n in notes {
        assert_eq!(n["method"], "sim.ran", "{v}");
        let params = &n["params"];
        assert_eq!(
            (
                &params["sim"],
                &params["design"],
                &params["key"],
                &params["passed"]
            ),
            (&json!("div"), &json!("d"), &key, &json!(false)),
            "{v}"
        );
        assert_eq!(
            (&params["errors"], &params["warnings"], &params["waived"]),
            (&json!(1), &json!(1), &json!(0)),
            "{v}"
        );
        assert!(params["participant"].is_string(), "{v}");
    }
    // The second at least was the session's.
    assert_eq!(notes[1]["params"]["cached"], "session", "{v}");
}

/// Testbench findings waived by their IDs (ryueda 12.C, Q4), in process
/// and through the daemon: `erc waive` takes `sim:<bench>:<measure>` and
/// `sim:<bench>` while the testbench and measure are in the files, with
/// no run; a waived `sim_measure` shows as waived and the testbench
/// passes; ERC doesn't call such a waiver unused until its measure goes.
#[test]
fn testbench_findings_are_waived_by_their_ids() {
    let p = Pair::with_testbench_design();
    divider_bench(&p, json!({"max": 4}));
    let unused = |p: &Pair| -> Vec<String> {
        p.ok(&["erc"])["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["code"] == "waiver_unused")
            .map(|f| f["id"].as_str().unwrap().to_owned())
            .collect()
    };
    // Before any run: the IDs are the files'.
    p.ok(&[
        "erc",
        "waive",
        "sim:div:half",
        "--reason",
        "a 10 V supply here",
    ]);
    p.ok(&["erc", "waive", "sim:div", "--reason", "known"]);
    for nope in ["sim:div:nope", "sim:nope", "sim:nope:half"] {
        let e = p.fails(&["erc", "waive", nope, "--reason", "x"], "not_found", 1);
        assert_eq!(e["details"]["finding"], nope);
    }
    assert_eq!(unused(&p), Vec::<String>::new());
    let ran = p.ok(&["sim", "run", "div"]);
    let m = &ran["measures"][0];
    assert_eq!(
        (&m["verdict"], &m["finding"]),
        (&json!("fail"), &json!("sim:div:half"))
    );
    let f = &ran["findings"][0];
    assert_eq!(
        (&f["id"], &f["waived"]["reason"]),
        (&json!("sim:div:half"), &json!("a 10 V supply here"))
    );
    assert_eq!(
        (&ran["passed"], &ran["errors"], &ran["waived"]),
        (&json!(true), &json!(0), &json!(1))
    );
    // erc.json reads clean with them.
    let shown = p.ok(&["sim", "show", "div"]);
    assert_eq!(shown["faults"], json!([]));
    // The measure gone: its waiver is unused; the testbench's isn't.
    p.ok(&[
        "sim",
        "edit",
        "div",
        "--ops",
        r#"[{"op": "remove", "measure": "half"}]"#,
    ]);
    assert_eq!(unused(&p), ["sim:div:half"]);
    p.ok(&["erc", "waive", "sim:div:half", "--remove"]);
    p.ok(&["sim", "delete", "div"]);
    assert_eq!(unused(&p), ["sim:div"]);
}

/// `check`'s report, whether it passed or failed.
fn check_report(p: &Pair, args: &[&str]) -> Value {
    let (code, v) = p.both_in("board", args);
    match code {
        0 => v["result"].clone(),
        _ => {
            assert_eq!(v["error"]["code"], "check_failed", "{v}");
            v["error"]["details"]["report"].clone()
        }
    }
}

/// `check --sims` (ryueda 12.C), in process and through the daemon: every
/// testbench run, a `sims` section with each one's verdict and findings,
/// its unwaived errors counted; `erc configure --check-sims true` asks
/// for it always (erc.json at format 2), false as before (format 1).
#[test]
fn check_runs_testbenches_when_asked() {
    let p = Pair::with_testbench_design();
    divider_bench(&p, json!({"max": 4}));
    let plain = check_report(&p, &["check"]);
    assert!(plain.get("sims").is_none(), "{plain}");
    let with = check_report(&p, &["check", "--sims"]);
    let sims = with["sims"].as_array().unwrap();
    assert_eq!(sims.len(), 1, "{with}");
    assert_eq!(
        (
            &sims[0]["sim"],
            &sims[0]["design"],
            &sims[0]["passed"],
            &sims[0]["errors"],
            &sims[0]["warnings"]
        ),
        (
            &json!("div"),
            &json!("d"),
            &json!(false),
            &json!(1),
            &json!(1)
        )
    );
    assert_eq!(sims[0]["findings"][0]["id"], "sim:div:half");
    assert_eq!(
        with["errors"].as_u64().unwrap(),
        plain["errors"].as_u64().unwrap() + 1
    );
    assert_eq!(
        with["warnings"].as_u64().unwrap(),
        plain["warnings"].as_u64().unwrap() + 1
    );
    // Always, as erc.json says: written at format 2.
    let c = p.ok(&["erc", "configure", "--check-sims", "true"]);
    assert_eq!(c["erc"]["check"], json!({"sims": true}));
    let erc: Value =
        serde_json::from_slice(&fs::read(p.direct.join("board/erc.json")).unwrap()).unwrap();
    assert_eq!(
        (&erc["format"], &erc["check"]),
        (&json!(2), &json!({"sims": true}))
    );
    let always = check_report(&p, &["check"]);
    assert_eq!(always["sims"], with["sims"]);
    // Waived, it passes.
    p.ok(&["erc", "waive", "sim:div:half", "--reason", "10 V here"]);
    let waived = check_report(&p, &["check"]);
    assert_eq!(
        (&waived["sims"][0]["passed"], &waived["sims"][0]["waived"]),
        (&json!(true), &json!(1))
    );
    assert_eq!(waived["errors"], plain["errors"]);
    // Off again: format 1, the waiver kept.
    let c = p.ok(&["erc", "configure", "--check-sims", "false"]);
    assert!(c["erc"].get("check").is_none(), "{c}");
    let erc: Value =
        serde_json::from_slice(&fs::read(p.direct.join("board/erc.json")).unwrap()).unwrap();
    assert_eq!(erc["format"], 1);
    assert!(erc["waivers"]["sim:div:half"].is_object());
    assert!(check_report(&p, &["check"]).get("sims").is_none());
    p.fails(&["erc", "configure"], "usage", 2);
}

/// Simulation bindings (ryueda 12.A), in process and through the daemon:
/// a built-in with its pins filled in, a subcircuit in library/spice/,
/// refusals with their places, show, clear, and undo.
#[test]
fn simulation_bindings_from_the_cli() {
    let p = Pair::projects();
    p.ok(&["symbol", "create", "R", "--ops", RESISTOR]);
    p.ok(&[
        "libcomp", "create", "R 10k", "--symbol", "r", "--prefix", "R", "--value", "10k",
    ]);
    let set = p.ok(&["libcomp", "sim", "set", "r_10k", "--builtin", "r"]);
    assert_eq!(set["sim"], json!({"builtin": "r", "pins": ["1", "2"]}));
    assert_eq!(
        set["nodes"],
        json!([{"node": "+", "pin": "1"}, {"node": "-", "pin": "2"}])
    );
    assert_eq!(set["faults"], json!([]));
    let file: Value = serde_json::from_slice(
        &fs::read(p.direct.join("board/library/components/r_10k.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(file["format"], 3);
    // A model in library/spice/, pins given.
    p.write("board/library/spice/two.lib", ".subckt TWO b a\n.ends\n");
    let m = p.ok(&[
        "libcomp",
        "sim",
        "set",
        "r_10k",
        "--model",
        "two.lib:two",
        "--pins",
        "2,1",
    ]);
    assert_eq!(m["definition"], "subckt");
    assert_eq!(m["files"], json!(["two.lib"]));
    assert_eq!(
        m["nodes"],
        json!([{"node": "b", "pin": "2"}, {"node": "a", "pin": "1"}])
    );
    // Refusals say where.
    let e = p.fails(
        &[
            "libcomp",
            "sim",
            "set",
            "r_10k",
            "--model",
            "two.lib:NONE",
            "--pins",
            "1,2",
        ],
        "sim_model_not_found",
        1,
    );
    assert_eq!(
        e["details"]["faults"][0]["details"]["pointer"],
        "/sim/model"
    );
    p.fails(
        &[
            "libcomp",
            "sim",
            "set",
            "r_10k",
            "--builtin",
            "r",
            "--pins",
            "1,9",
        ],
        "sim_pin_map",
        1,
    );
    p.fails(
        &[
            "libcomp",
            "sim",
            "set",
            "r_10k",
            "--builtin",
            "c",
            "--param",
            "c=lots",
        ],
        "sim_value_invalid",
        1,
    );
    p.fails(
        &["libcomp", "sim", "set", "r_10k", "--builtin", "q"],
        "invalid_param",
        1,
    );
    p.fails(&["libcomp", "sim", "set", "r_10k"], "usage", 2);
    // Without --pins, the model's own fault, not a pin map (#1484).
    let e = p.fails(
        &["libcomp", "sim", "set", "r_10k", "--model", "typo.lib:X"],
        "sim_model_not_found",
        1,
    );
    assert_eq!(e["details"]["file"], "typo.lib", "{e}");
    p.write("board/library/spice/sw.lib", ".model SW1 sw\n");
    let e = p.fails(
        &["libcomp", "sim", "set", "r_10k", "--model", "sw.lib:SW1"],
        "sim_model_unsupported",
        1,
    );
    assert_eq!(e["details"]["kind"], "sw", "{e}");
    assert!(e["message"].as_str().unwrap().contains("--pins"), "{e}");
    p.write("board/library/spice/bad.lib", ".include ../x.lib\n");
    p.fails(
        &[
            "libcomp",
            "sim",
            "set",
            "r_10k",
            "--model",
            "bad.lib:X",
            "--pins",
            "1,2",
        ],
        "sim_model_path",
        1,
    );
    assert_eq!(
        p.ok(&["libcomp", "sim", "show", "r_10k"])["sim"]["model"]["name"],
        "two"
    );
    let checked = p.ok(&["sim", "model", "check"]);
    let names: Vec<&str> = checked["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["file"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["bad.lib", "sw.lib", "two.lib"]);
    assert_eq!(checked["files"][1]["models"][0]["supported"], false);
    assert_eq!(
        checked["files"][2]["subckts"],
        json!([{"name": "TWO", "ports": ["b", "a"], "line": 1}])
    );
    assert_eq!(
        checked["files"][0]["includes"][0],
        json!({"path": "../x.lib", "line": 1, "found": false, "plain": false})
    );
    let one = p.ok(&["sim", "model", "check", "two.lib"]);
    assert_eq!(one["files"].as_array().unwrap().len(), 1);
    p.fails(&["sim", "model", "check", "nope.lib"], "not_found", 1);
    let off = p.ok(&["libcomp", "sim", "set", "r_10k", "--exclude"]);
    assert_eq!(off["sim"], json!({"exclude": true}));
    let cleared = p.ok(&["libcomp", "sim", "clear", "r_10k"]);
    assert_eq!(cleared["sim"], Value::Null);
    // Undo, through the daemon, takes the clear back.
    let (code, u) = p.run_in(&p.daemon, "board", &["undo"]);
    assert_eq!(code, 0, "{u}");
    let (_, shown) = p.run_in(&p.daemon, "board", &["libcomp", "sim", "show", "r_10k"]);
    assert_eq!(shown["result"]["sim"], json!({"exclude": true}));
}

#[test]
fn libcomp_edit_sets_a_jumper() {
    // ryueda 16.E: --jumper sets a library component's jumper, the file
    // goes to format 5, and null takes it off again.
    let p = Pair::projects();
    p.ok(&["symbol", "create", "R", "--ops", RESISTOR]);
    p.ok(&["libcomp", "create", "SJ", "--symbol", "r", "--prefix", "JP"]);
    let path = p.direct.join("board/library/components/sj.json");
    let edited = p.ok(&[
        "libcomp",
        "edit",
        "sj",
        "--jumper",
        r#"{"kind":"solder","default":"bridged"}"#,
    ]);
    assert_eq!(
        edited["libcomp"]["jumper"],
        json!({"kind": "solder", "default": "bridged"}),
        "{edited}"
    );
    assert_eq!(edited["faults"], json!([]), "JP infers the jumper category");
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains("\"format\": 7"), "{text}");
    // A pin its symbol lacks is refused: the write would leave the
    // library with an error.
    let bad = p.fails(
        &[
            "libcomp",
            "edit",
            "sj",
            "--jumper",
            r#"{"kind":"solder","default":"open","groups":[["1","9"]]}"#,
        ],
        "invalid_document",
        1,
    );
    assert_eq!(
        bad["details"]["faults"][0]["details"]["pointer"],
        "/jumper/groups/0/1"
    );
    p.fails(
        &["libcomp", "edit", "sj", "--jumper", r#"{"kind":"glue"}"#],
        "invalid_param",
        1,
    );
    let cleared = p.ok(&["libcomp", "edit", "sj", "--jumper", "null"]);
    assert!(cleared["libcomp"].get("jumper").is_none(), "{cleared}");
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains("\"format\": 1"), "{text}");
}

#[test]
fn footprints_and_library_components_from_the_cli() {
    let p = Pair::projects();
    p.write("passives/library/footprints/r_0402.json", &r0402(STEP));
    p.write("passives/library/models/r_0402.step", STEP);
    let fl = p.ok(&["footprint", "list", "--library", "passives"]);
    assert_eq!(
        fl["footprints"][0]["reference"],
        "lib/passives/footprint/r_0402"
    );
    assert_eq!(
        (&fl["footprints"][0]["pads"], &fl["footprints"][0]["faults"]),
        (&json!(2), &json!(0))
    );
    let shown = p.ok(&["footprint", "show", "lib/passives/footprint/r_0402"]);
    assert_eq!(shown["footprint"]["pads"]["p1"]["number"], "1");
    assert_eq!(p.ok(&["lib", "list"])["libraries"][0]["models"], 1);
    p.ok(&["symbol", "create", "R", "--ops", RESISTOR]);
    let made = p.ok(&[
        "libcomp",
        "create",
        "R 100k",
        "--symbol",
        "r",
        "--prefix",
        "R",
        "--value",
        "100k",
        "--footprint",
        "lib/passives/footprint/r_0402",
        "--param",
        "tolerance=1%",
        "--mpn",
        "RC0402FR-07100KL",
        "--offer",
        "LCSC=C25741",
    ]);
    assert_eq!(made["reference"], "lib/self/libcomp/r_100k");
    assert_eq!(made["faults"], json!([]));
    let c = &made["libcomp"];
    assert_eq!(c["symbol"], json!({"id": "r"}));
    assert_eq!(
        c["footprints"][0]["footprint"],
        json!({"library": "passives", "id": "r_0402"})
    );
    assert_eq!(c["offers"], json!([{"supplier": "LCSC", "sku": "C25741"}]));
    // What would be faulty is refused, with the fault where it lies.
    let e = p.fails(
        &[
            "libcomp",
            "create",
            "X",
            "--symbol",
            "r",
            "--prefix",
            "R",
            "--footprint",
            "nope",
        ],
        "not_found",
        1,
    );
    assert_eq!(
        e["details"]["faults"][0]["details"]["pointer"],
        "/footprints/0/footprint"
    );
    let e = p.fails(
        &[
            "libcomp",
            "create",
            "X",
            "--symbol",
            "r",
            "--prefix",
            "R",
            "--footprints",
            r#"[{"footprint": "lib/passives/footprint/r_0402", "pins": {"1": ["1"], "2": ["1"]}}]"#,
        ],
        "pad_mapped_twice",
        1,
    );
    assert_eq!(
        e["details"]["faults"][0]["details"]["pins"],
        json!(["1", "2"])
    );
    p.fails(
        &["libcomp", "create", "X", "--prefix", "R"],
        "invalid_param",
        1,
    );
    p.fails(
        &["libcomp", "create", "X", "--symbol", "r", "--prefix", "r5"],
        "invalid_param",
        1,
    );
    let edited = p.ok(&[
        "libcomp",
        "edit",
        "r_100k",
        "--value",
        "4k7",
        "--unset-param",
        "tolerance",
        "--param",
        "power=62.5 mW",
    ]);
    assert_eq!(edited["libcomp"]["value"], "4k7");
    assert_eq!(edited["libcomp"]["parameters"], json!({"power": "62.5 mW"}));
    // A vocabulary parameter that doesn't read is a warning, not a
    // refusal, and the file stays at format 1 (design 347).
    let warned = p.ok(&["libcomp", "edit", "r_100k", "--param", "capacitance=lots"]);
    assert_eq!(warned["faults"][0]["code"], "parameter_invalid", "{warned}");
    assert_eq!(warned["faults"][0]["severity"], "warning");
    assert_eq!(
        warned["faults"][0]["details"]["pointer"],
        "/parameters/capacitance"
    );
    let text = fs::read_to_string(p.direct.join("board/library/components/r_100k.json")).unwrap();
    assert!(text.contains("\"format\": 1"), "{text}");
    p.ok(&["libcomp", "edit", "r_100k", "--unset-param", "capacitance"]);
    let shown = p.ok(&["libcomp", "show", "r_100k"]);
    assert_eq!(
        (&shown["category"], &shown["category_inferred"]),
        (&json!("resistor"), &json!(true))
    );
    let alt = p.ok(&[
        "libcomp",
        "edit",
        "r_100k",
        "--category",
        "resistor",
        "--alternate",
        "Vishay:CRCW0402100KFKED",
        "--alternate-offer",
        "CRCW0402100KFKED",
        "Mouser=71-CRCW0402100KFKED",
    ]);
    assert_eq!(
        alt["libcomp"]["alternates"],
        json!([{"manufacturer": "Vishay", "mpn": "CRCW0402100KFKED",
                "offers": [{"supplier": "Mouser", "sku": "71-CRCW0402100KFKED"}]}])
    );
    assert_eq!(alt["category_inferred"], json!(false));
    let at = p.direct.join("board/library/components/r_100k.json");
    assert!(fs::read_to_string(&at).unwrap().contains("\"format\": 2"));
    p.fails(
        &[
            "libcomp",
            "edit",
            "r_100k",
            "--alternate",
            "Yageo:RC0402FR-07100KL",
        ],
        "duplicate_id",
        1,
    );
    p.fails(
        &["libcomp", "edit", "r_100k", "--category", "valve"],
        "invalid_param",
        1,
    );
    p.fails(
        &["libcomp", "edit", "r_100k", "--alternate", "no-colon"],
        "usage",
        2,
    );
    p.ok(&[
        "libcomp",
        "edit",
        "r_100k",
        "--category",
        "",
        "--remove-alternate",
        "CRCW0402100KFKED",
    ]);
    assert!(fs::read_to_string(&at).unwrap().contains("\"format\": 1"));
    // The symbol's pins are the component's now.
    let e = p.fails(
        &[
            "symbol",
            "edit",
            "r",
            "--ops",
            r#"[{"op": "remove", "pin": "2"}]"#,
        ],
        "has_dependents",
        1,
    );
    assert_eq!(
        e["details"]["dependents"],
        json!(["lib/self/libcomp/r_100k"])
    );
    p.fails(
        &[
            "symbol",
            "edit",
            "r",
            "--ops",
            r#"[{"op": "set", "pin": "2", "number": "B"}]"#,
        ],
        "has_dependents",
        1,
    );
    p.fails(&["symbol", "delete", "r"], "has_dependents", 1);
    // A pin added is the component's to map: the edit says what it did.
    let added = p.ok(&[
        "symbol",
        "edit",
        "r",
        "--ops",
        r#"[{"op": "add", "pin": "3", "type": "passive", "at": [0, 0], "side": "left"}]"#,
    ]);
    assert_eq!(
        added["components"][0]["reference"],
        "lib/self/libcomp/r_100k"
    );
    assert_eq!(
        added["components"][0]["faults"][0]["code"],
        "pin_without_pad"
    );
    let list = p.ok(&["libcomp", "list"]);
    assert_eq!(
        (
            &list["libcomps"][0]["value"],
            &list["libcomps"][0]["faults"]
        ),
        (&json!("4k7"), &json!(1))
    );
    // A model replaced by hand no longer matches its footprint.
    p.write(
        "passives/library/models/r_0402.step",
        &STEP.replace("0.,0.,0.", "1.,0.,0."),
    );
    let shown = p.ok(&["footprint", "show", "lib/passives/footprint/r_0402"]);
    assert_eq!(shown["faults"][0]["code"], "model_file_changed");
    p.write(
        "passives/library/footprints/r_0402.json",
        &r0402("not step"),
    );
    p.write("passives/library/models/r_0402.step", "not step");
    let shown = p.ok(&["footprint", "show", "lib/passives/footprint/r_0402"]);
    assert_eq!(shown["faults"][0]["code"], "model_unreadable");
    let gone = p.ok(&["libcomp", "delete", "r_100k"]);
    assert_eq!(gone["deleted"], "lib/self/libcomp/r_100k");
    p.ok(&["symbol", "delete", "r"]);
}

/// `--footprints` read typed (ryueda 15.C): a fault points at the field
/// and names the fields a footprint takes.
#[test]
fn libcomp_footprints_faults_point_at_the_field() {
    let p = Pair::projects();
    let e = p.fails(
        &[
            "libcomp",
            "create",
            "X",
            "--symbol",
            "r",
            "--prefix",
            "R",
            "--footprints",
            r#"[{"footprint": "r_0402", "pin": {"1": ["1"]}}]"#,
        ],
        "invalid_param",
        1,
    );
    assert_eq!(e["details"]["pointer"], "/footprints/0/pin", "{e}");
    assert_eq!(e["details"]["known"], json!(["footprint", "pins"]), "{e}");
    let e = p.fails(
        &[
            "libcomp",
            "edit",
            "x",
            "--footprints",
            r#"[{"footprint": "r_0402", "pins": {"1": "1"}}]"#,
        ],
        "invalid_param",
        1,
    );
    assert_eq!(e["details"]["pointer"], "/footprints/0/pins/1", "{e}");
}

#[test]
fn blocks_rails_classes_and_designs_from_the_cli() {
    let p = Pair::projects();
    let power = p.ok(&["class", "add", "Power", "--id", "power"]);
    assert_eq!(power["reference"], "class/power");
    let gnd = p.ok(&["rail", "add", "GND", "--id", "gnd"]);
    assert_eq!(gnd["path"], "rails/gnd.json");
    let v3 = p.ok(&[
        "rail",
        "add",
        "3V3",
        "--voltage",
        "3.3 V",
        "--class",
        "Power",
    ]);
    // An ID read from its name (ryueda 18.B).
    let v3_id = v3["reference"]
        .as_str()
        .unwrap()
        .strip_prefix("rail/")
        .unwrap();
    assert_eq!(v3_id, "3v3");
    assert_eq!(
        v3["rail"],
        json!({"name": "3V3", "class": "power", "voltage": "3.3 V"})
    );
    p.fails(
        &["rail", "add", "X", "--voltage", "3.3 A"],
        "invalid_quantity",
        1,
    );
    p.fails(&["rail", "add", "GND"], "net_name_duplicate", 1);
    p.fails(&["rail", "add", "X", "--class", "nope"], "not_found", 1);
    let rev = v3["revision"].as_str().unwrap();
    p.fails(
        &["rail", "edit", "GND", "--expect", "stale", "--name", "0V"],
        "conflict",
        1,
    );
    let edited = p.ok(&["rail", "edit", "3V3", "--expect", rev, "--voltage", ""]);
    assert_eq!(edited["rail"].get("voltage"), None);
    let top = p.ok(&["block", "create", "Top", "--id", "top"]);
    assert_eq!(top["path"], "blocks/top/block.json");
    let sensor = p.ok(&[
        "block",
        "edit",
        "top",
        "--name",
        "Sensor",
        "--add-port",
        "SDA:bidirectional",
        "--add-port",
        "VDD:power",
    ]);
    let ports = sensor["block"]["ports"].as_object().unwrap();
    assert_eq!(ports.len(), 2);
    let sda = ports
        .iter()
        .find(|(_, v)| v["name"] == "SDA")
        .unwrap()
        .0
        .clone();
    p.fails(
        &["block", "edit", "top", "--add-port", "SDA:in"],
        "net_name_duplicate",
        1,
    );
    p.fails(
        &["block", "edit", "top", "--add-port", "X:sideways"],
        "usage",
        2,
    );
    p.fails(
        &["block", "edit", "top", "--remove-port", "nope"],
        "port_not_found",
        1,
    );
    p.fails(
        &["block", "edit", "top", "--add-bus", "I2C=nope"],
        "net_not_found",
        1,
    );
    let renamed = p.ok(&[
        "block",
        "edit",
        "top",
        "--rename-port",
        &format!("{sda}=SDA1"),
    ]);
    assert_eq!(renamed["block"]["ports"][&sda]["name"], "SDA1");
    let d = p.ok(&["design", "create", "Breakout", "--root", "top", "--id", "d"]);
    assert_eq!(d["design"], json!({"name": "Breakout", "root": "top"}));
    p.fails(&["design", "create", "X", "--root", "nope"], "not_found", 1);
    // A design's root, and what an instance places, stay.
    let e = p.fails(&["block", "delete", "top"], "has_dependents", 1);
    assert_eq!(e["details"]["dependents"], json!(["design/d"]));
    assert_eq!(p.ok(&["design", "list"])["designs"][0]["name"], "Breakout");
    assert_eq!(
        p.ok(&["rail", "list"])["rails"].as_array().unwrap().len(),
        2
    );
    assert_eq!(p.ok(&["class", "list"])["classes"][0]["id"], "power");
    let e = p.fails(&["class", "delete", "power"], "has_dependents", 1);
    assert_eq!(e["details"]["dependents"], json!([format!("rail/{v3_id}")]));
    p.ok(&["design", "delete", "Breakout"]);
    let list = p.ok(&["block", "list"]);
    assert_eq!(list["blocks"][0]["name"], "Sensor");
    p.ok(&["block", "delete", "top"]);
    for top in [&p.direct, &p.daemon] {
        assert!(!top.join("board/blocks").exists());
    }
    p.fails(&["block", "show", "top"], "not_found", 1);
}

impl Pair {
    /// [`Pair::projects`] with a resistor: symbol `r` and library
    /// component `r_100k` in the board's own library, on the library
    /// project's 0402 footprint.
    fn with_resistor() -> Pair {
        Pair::with_resistor_in(Pair::new())
    }

    /// [`Pair::with_resistor`] with a block `top` holding `R1` (`r1`)
    /// on a net `SDA` (plan 2.E's style scenarios).
    fn with_placed_resistor() -> Pair {
        let p = Pair::with_resistor();
        p.ok(&["block", "create", "Top", "--id", "top"]);
        p.ok(&["component", "add", "top", "--of", "r_100k", "--id", "r1"]);
        p.ok(&["connect", "top/r1/1", "SDA", "--new"]);
        p.ok(&["design", "create", "Board", "--root", "top", "--id", "d"]);
        p
    }

    fn with_resistor_in(p: Pair) -> Pair {
        let p = Pair::projects_in(p);
        p.write("passives/library/footprints/r_0402.json", &r0402(STEP));
        p.write("passives/library/models/r_0402.step", STEP);
        p.ok(&["symbol", "create", "R", "--ops", RESISTOR]);
        p.ok(&[
            "libcomp",
            "create",
            "R 100k",
            "--symbol",
            "r",
            "--prefix",
            "R",
            "--value",
            "100k",
            "--footprint",
            "lib/passives/footprint/r_0402",
            "--manufacturer",
            "Yageo",
            "--mpn",
            "RC0402FR-07100KL",
            "--offer",
            "LCSC=C25741",
        ]);
        p
    }
}

/// The ID of what an answer's `reference` names last.
fn last(v: &Value) -> String {
    v["reference"]
        .as_str()
        .unwrap()
        .rsplit('/')
        .next()
        .unwrap()
        .to_owned()
}

#[test]
fn a_component_overrides_its_jumpers_state() {
    // ryueda 16.E: a jumper component takes its library component's
    // default state until it gives its own; `default` clears it again.
    let p = Pair::with_resistor();
    p.ok(&[
        "libcomp",
        "create",
        "SJ",
        "--symbol",
        "r",
        "--prefix",
        "JP",
        "--jumper",
        r#"{"kind":"solder","default":"open"}"#,
    ]);
    p.ok(&["block", "create", "Main", "--id", "main"]);
    p.ok(&["component", "add", "main", "--of", "sj", "--id", "sj1"]);
    p.ok(&["component", "add", "main", "--of", "r_100k", "--id", "r1"]);
    let path = p.direct.join("board/blocks/main/components/sj1.json");
    let file = || -> Value { serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap() };
    let v = p.ok(&["component", "show", "main/sj1"]);
    assert_eq!(
        v["jumper"],
        json!({"state": "open", "from": "libcomp"}),
        "{v}"
    );
    assert!(
        p.ok(&["component", "show", "main/r1"])
            .get("jumper")
            .is_none()
    );
    p.ok(&["component", "edit", "main/sj1", "--jumper-state", "bridged"]);
    let f = file();
    assert_eq!(f["format"], 3, "{f}");
    assert_eq!(f["jumper_state"], "bridged");
    let v = p.ok(&["component", "show", "main/sj1"]);
    assert_eq!(
        v["jumper"],
        json!({"state": "bridged", "from": "component"})
    );
    // A component that isn't a jumper refuses it.
    let e = p.fails(
        &["component", "edit", "main/r1", "--jumper-state", "open"],
        "invalid_param",
        1,
    );
    assert_eq!(e["details"]["param"], "jumper_state", "{e}");
    p.ok(&["component", "edit", "main/sj1", "--jumper-state", "default"]);
    let f = file();
    assert!(f.get("jumper_state").is_none(), "{f}");
    assert_ne!(f["format"], 3, "{f}");
}

#[test]
fn the_brief_lists_each_jumper_with_its_state() {
    // ryueda 16.E: the brief's `jumpers`, and each jumper component's
    // `jumper` entry.
    let p = Pair::with_resistor();
    p.ok(&[
        "libcomp",
        "create",
        "SJ",
        "--symbol",
        "r",
        "--prefix",
        "SJ",
        "--jumper",
        r#"{"kind":"solder","default":"open"}"#,
    ]);
    p.ok(&["block", "create", "Main", "--id", "main"]);
    p.ok(&["design", "create", "Main", "--root", "main", "--id", "main"]);
    p.ok(&["component", "add", "main", "--of", "sj", "--id", "sj1"]);
    p.ok(&["net", "add", "main", "A", "--id", "a"]);
    p.ok(&["net", "add", "main", "B", "--id", "b"]);
    p.ok(&["connect", "main/sj1/1", "a"]);
    p.ok(&["connect", "main/sj1/2", "b"]);
    p.ok(&["component", "edit", "main/sj1", "--jumper-state", "bridged"]);
    let v = p.ok(&["review", "brief"]);
    assert_eq!(
        v["jumpers"],
        json!([{"refdes": "SJ1", "kind": "solder", "state": "bridged", "from": "component", "nets": ["A", "B"]}]),
        "{}",
        v["jumpers"]
    );
    let c = v["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["refdes"] == "SJ1")
        .unwrap();
    assert_eq!(
        c["jumper"],
        json!({"state": "bridged", "from": "component"})
    );
    // Open, from its library component: its pins' nets.
    p.ok(&["component", "edit", "main/sj1", "--jumper-state", "default"]);
    let v = p.ok(&["review", "brief"]);
    assert_eq!(
        v["jumpers"],
        json!([{"refdes": "SJ1", "kind": "solder", "state": "open", "from": "libcomp", "nets": ["A", "B"]}])
    );
}

#[test]
fn components_and_connections_from_the_cli() {
    let p = Pair::with_resistor();
    p.ok(&["block", "create", "Top", "--id", "top"]);
    p.ok(&["rail", "add", "GND", "--id", "gnd"]);
    let r1 = p.ok(&["component", "add", "top", "--of", "r_100k"]);
    assert_eq!(r1["component"]["refdes"], "R1");
    assert_eq!(r1["component"]["of"], json!({"id": "r_100k"}));
    let r1 = last(&r1);
    let r7 = p.ok(&[
        "component",
        "add",
        "top",
        "--of",
        "r_100k",
        "--refdes",
        "R7",
        "--id",
        "r7",
    ]);
    assert_eq!(r7["reference"], "top/r7");
    let r2 = p.ok(&[
        "component",
        "add",
        "top",
        "--of",
        "r_100k",
        "--value",
        "4k7",
    ]);
    assert_eq!(r2["component"]["refdes"], "R2");
    let r2 = last(&r2);
    p.fails(&["component", "add", "top", "--of", "nope"], "not_found", 1);
    p.fails(
        &[
            "component",
            "add",
            "top",
            "--of",
            "r_100k",
            "--refdes",
            "7R",
        ],
        "invalid_param",
        1,
    );
    p.fails(
        &["component", "add", "top", "--of", "r_100k", "--id", "r7"],
        "duplicate_id",
        1,
    );
    let pin = |c: &str, n: &str| format!("top/{c}/{n}");
    let made = p.ok(&["connect", &pin(&r1, "1"), "SDA", "--new"]);
    let sda = made["net"].as_str().unwrap().to_owned();
    assert!(sda.starts_with("top/"), "{made}");
    assert_eq!(p.ok(&["connect", &pin(&r2, "1"), "SDA"])["net"], json!(sda));
    p.fails(
        &["connect", &pin(&r2, "2"), "SDA", "--new"],
        "net_name_duplicate",
        1,
    );
    assert_eq!(
        p.ok(&["connect", &pin(&r1, "2"), "rail:GND"])["net"],
        "rail/gnd"
    );
    p.fails(&["connect", &pin(&r1, "3"), "SDA"], "pin_not_found", 1);
    p.fails(&["connect", &pin(&r2, "2"), "nope"], "net_not_found", 1);
    p.fails(
        &["connect", &pin(&r2, "2"), "port:VDD"],
        "port_not_found",
        1,
    );
    p.fails(&["connect", "top/nope/1", "SDA"], "not_found", 1);
    assert_eq!(p.ok(&["nc", &pin(&r2, "2")])["net"], "nc");
    let again = p.ok(&["nc", &pin(&r2, "2")]);
    assert_eq!(again["changed"], false);
    p.ok(&["block", "edit", "top", "--add-port", "VDD:power"]);
    assert_eq!(
        p.ok(&["connect", "top/r7/1", "port:VDD"])["net"]
            .as_str()
            .unwrap()
            .split_once("port:")
            .unwrap()
            .0,
        "top/"
    );
    let shown = p.ok(&["component", "show", &format!("top/{r1}")]);
    assert_eq!(shown["connections"], json!({"1": sda, "2": "rail/gnd"}));
    assert_eq!(shown["component"]["pins"]["2"], json!({"rail": "gnd"}));
    let off = p.ok(&["disconnect", &pin(&r1, "1")]);
    assert_eq!((&off["net"], &off["changed"]), (&Value::Null, &json!(true)));
    // Footprints are the library component's, by ID or in full.
    let fp = p.ok(&[
        "component",
        "edit",
        &format!("top/{r1}"),
        "--footprint",
        "r_0402",
    ]);
    assert_eq!(
        fp["component"]["footprint"],
        json!({"library": "passives", "id": "r_0402"})
    );
    p.fails(
        &[
            "component",
            "edit",
            &format!("top/{r1}"),
            "--footprint",
            "nope",
        ],
        "not_found",
        1,
    );
    let rev = fp["revision"].as_str().unwrap();
    p.fails(
        &[
            "component",
            "edit",
            &format!("top/{r1}"),
            "--refdes",
            "R9",
            "--expect",
            "stale",
        ],
        "conflict",
        1,
    );
    let e = p.ok(&[
        "component",
        "edit",
        &format!("top/{r1}"),
        "--refdes",
        "R9",
        "--param",
        "dnp=no",
        "--expect",
        rev,
    ]);
    assert_eq!(e["component"]["parameters"], json!({"dnp": "no"}));
    // The next free number fills the gap R1 left.
    let r3 = p.ok(&["component", "add", "top", "--of", "r_100k"]);
    assert_eq!(r3["component"]["refdes"], "R1");
    let e = p.fails(&["rail", "delete", "GND"], "has_dependents", 1);
    assert_eq!(e["details"]["dependents"], json!([pin(&r1, "2")]));
    p.ok(&["component", "delete", &format!("top/{r1}")]);
    p.ok(&["rail", "delete", "GND"]);
    let text = fs::read_to_string(p.direct.join("board/blocks/top/components/r7.json")).unwrap();
    assert!(
        text.contains("\"pins\": {\n    \"1\": {\n      \"port\""),
        "{text}"
    );
}

/// Nets, rails, ports and buses take IDs from their names (ryueda 18.B):
/// `SDA` is `sda`, `+3V3` is `3v3`, a taken one `-2`; `--id` still wins.
#[test]
fn new_design_objects_take_readable_ids() {
    let p = Pair::with_resistor();
    p.ok(&["block", "create", "Top", "--id", "top"]);
    let a = p.ok(&["net", "add", "top", "SDA"]);
    assert_eq!(a["reference"], "top/sda", "{a}");
    // Another name with the same readable form.
    let b = p.ok(&["net", "add", "top", "sda"]);
    assert_eq!(b["reference"], "top/sda-2", "{b}");
    let c = p.ok(&["net", "add", "top", "SCL", "--id", "k1"]);
    assert_eq!(c["reference"], "top/k1", "{c}");
    let r = p.ok(&["rail", "add", "+3V3"]);
    assert_eq!(r["reference"], "rail/3v3", "{r}");
    let port = p.ok(&["block", "edit", "top", "--add-port", "EN:in"]);
    assert!(port.to_string().contains("\"en\""), "{port}");
    let bus = p.ok(&["block", "edit", "top", "--add-bus", "I2C=sda,k1"]);
    assert!(bus.to_string().contains("\"i2c\""), "{bus}");
}

#[test]
fn nets_and_instances_from_the_cli() {
    let p = Pair::with_resistor();
    p.ok(&["rail", "add", "GND", "--id", "gnd"]);
    p.ok(&["block", "create", "Top", "--id", "top"]);
    p.ok(&["block", "create", "Channel", "--id", "ch"]);
    p.ok(&["block", "edit", "ch", "--add-port", "SDA:bidirectional"]);
    p.ok(&["component", "add", "ch", "--of", "r_100k", "--id", "r"]);
    p.ok(&["connect", "ch/r/1", "port:SDA"]);
    p.ok(&["connect", "ch/r/2", "rail:GND"]);
    let sda = p.ok(&[
        "net",
        "add",
        "top",
        "SDA",
        "--id",
        "sda",
        "--voltage",
        "3.3 V",
    ]);
    assert_eq!(sda["net"], json!({"name": "SDA", "voltage": "3.3 V"}));
    p.fails(&["net", "add", "top", "SDA"], "net_name_duplicate", 1);
    p.fails(&["net", "add", "top", "X", "--id", "nc"], "invalid_id", 1);
    p.ok(&["net", "add", "top", "SCL", "--id", "scl"]);
    // Pairs name each other.
    p.ok(&["net", "add", "top", "D_P", "--id", "dp"]);
    p.ok(&["net", "add", "top", "D_N", "--id", "dn"]);
    let dp = p.ok(&["net", "edit", "top/D_P", "--pair-with", "D_N"]);
    assert_eq!(dp["net"]["pair"], json!({"with": "dn", "polarity": "p"}));
    assert_eq!(
        p.ok(&["net", "show", "top/dn"])["net"]["pair"],
        json!({"with": "dp", "polarity": "n"})
    );
    let e = p.fails(&["net", "delete", "top/dp"], "has_dependents", 1);
    assert_eq!(e["details"]["dependents"], json!(["top/dn"]));
    p.ok(&["net", "edit", "top/dp", "--no-pair"]);
    assert_eq!(p.ok(&["net", "show", "top/dn"])["net"].get("pair"), None);
    p.ok(&["net", "delete", "top/dp"]);
    // Instances, with channel rules.
    let a = p.ok(&[
        "instance", "add", "top", "--of", "ch", "--id", "ch_a", "--port", "SDA=SDA", "--suffix",
        "_A",
    ]);
    assert_eq!(
        a["connections"],
        json!({p.ok(&["block", "show", "ch"])["block"]["ports"].as_object().unwrap().keys().next().unwrap().as_str(): "top/sda"})
    );
    assert_eq!(a["instance"]["refdes"], json!("{refdes}_A"));
    let b = p.ok(&["instance", "add", "top", "--of", "ch", "--offset", "100"]);
    assert_eq!(
        b["instance"]["refdes"],
        json!("{prefix}{number + 100}{rest}")
    );
    let b = last(&b);
    p.fails(&["instance", "add", "top", "--of", "nope"], "not_found", 1);
    p.fails(
        &["instance", "add", "top", "--of", "ch", "--port", "nope=SDA"],
        "port_not_found",
        1,
    );
    // No block contains itself.
    let e = p.fails(&["instance", "add", "ch", "--of", "top"], "block_cycle", 1);
    assert_eq!(
        e["details"]["faults"][0]["details"]["chain"],
        json!(["ch", "top"])
    );
    p.fails(&["net", "delete", "top/sda"], "net_has_pins", 1);
    let e = p.fails(
        &["block", "edit", "ch", "--remove-port", "SDA"],
        "has_dependents",
        1,
    );
    assert_eq!(e["details"]["dependents"].as_array().unwrap().len(), 2);
    let o = p.ok(&[
        "instance",
        "edit",
        &format!("top/{b}"),
        "--override",
        "r=R42",
        "--port",
        "SDA=SCL",
    ]);
    assert_eq!(o["instance"]["overrides"], json!({"r": "R42"}));
    p.fails(
        &[
            "instance",
            "edit",
            &format!("top/{b}"),
            "--override",
            "x/r=R1",
        ],
        "not_found",
        1,
    );
    p.fails(
        &[
            "instance",
            "edit",
            &format!("top/{b}"),
            "--override",
            "r=1R",
        ],
        "invalid_param",
        1,
    );
    // Joining moves every pin and port, in one change.
    p.ok(&["component", "add", "top", "--of", "r_100k", "--id", "pull"]);
    p.ok(&["connect", "top/pull/1", "SCL"]);
    let j = p.ok(&["net", "join", "top/SCL", "SDA"]);
    assert_eq!(
        j["moved"],
        json!([
            "top/pull/1",
            format!(
                "top/{b}/{}",
                a["connections"].as_object().unwrap().keys().next().unwrap()
            )
        ])
    );
    assert_eq!(j["into"], "top/sda");
    assert!(!p.direct.join("board/blocks/top/nets/scl.json").exists());
    p.fails(&["net", "join", "top/sda", "SDA"], "invalid_param", 1);
    let r = p.ok(&["net", "join", "top/sda", "rail:GND"]);
    assert_eq!(r["into"], "rail/gnd");
    assert_eq!(
        p.ok(&["component", "show", "top/pull"])["connections"]["1"],
        "rail/gnd"
    );
    let shown = p.ok(&["instance", "show", "top/ch_a"]);
    assert_eq!(shown["instance"]["of"], "ch");
    p.ok(&["instance", "delete", "top/ch_a"]);
    p.ok(&[
        "instance",
        "edit",
        &format!("top/{b}"),
        "--no-refdes",
        "--unoverride",
        "r",
    ]);
    let renamed = p.ok(&["net", "rename", "top/dn", "USB_N"]);
    assert_eq!(renamed["net"]["name"], "USB_N");
}

/// What a design places stays in the library: the library component, and
/// the pins of its symbol the design connects.
#[test]
fn library_objects_a_design_places_stay() {
    let p = Pair::with_resistor();
    p.ok(&["block", "create", "Top", "--id", "top"]);
    p.ok(&["component", "add", "top", "--of", "r_100k", "--id", "r1"]);
    p.ok(&["connect", "top/r1/1", "N1", "--new"]);
    let e = p.fails(
        &[
            "symbol",
            "edit",
            "r",
            "--ops",
            r#"[{"op": "remove", "pin": "1"}]"#,
        ],
        "has_dependents",
        1,
    );
    assert_eq!(
        e["details"]["dependents"],
        json!(["lib/self/libcomp/r_100k", "top/r1/1"])
    );
    // A pin the design leaves alone names only the library component.
    let e = p.fails(
        &[
            "symbol",
            "edit",
            "r",
            "--ops",
            r#"[{"op": "remove", "pin": "2"}]"#,
        ],
        "has_dependents",
        1,
    );
    assert_eq!(
        e["details"]["dependents"],
        json!(["lib/self/libcomp/r_100k"])
    );
    let e = p.fails(&["libcomp", "delete", "r_100k"], "has_dependents", 1);
    assert_eq!(e["details"]["dependents"], json!(["top/r1"]));
    p.ok(&["component", "delete", "top/r1"]);
    p.ok(&["libcomp", "delete", "r_100k"]);
    p.ok(&["symbol", "delete", "r"]);
}

#[test]
fn netlists_from_the_cli() {
    let p = Pair::with_resistor();
    p.fails(&["netlist"], "not_found", 1);
    p.ok(&["rail", "add", "GND", "--id", "gnd"]);
    p.ok(&["block", "create", "Top", "--id", "top"]);
    p.ok(&["block", "create", "Pull-up", "--id", "pu"]);
    p.ok(&["block", "edit", "pu", "--add-port", "IO:bidirectional"]);
    let port = p.ok(&["block", "show", "pu"])["block"]["ports"]
        .as_object()
        .unwrap()
        .keys()
        .next()
        .unwrap()
        .clone();
    p.ok(&[
        "component",
        "add",
        "pu",
        "--of",
        "r_100k",
        "--id",
        "r",
        "--refdes",
        "R1",
    ]);
    p.ok(&["connect", "pu/r/1", "port:IO"]);
    p.ok(&["connect", "pu/r/2", "rail:GND"]);
    p.ok(&["net", "add", "top", "SDA", "--id", "sda"]);
    p.ok(&[
        "instance", "add", "top", "--of", "pu", "--id", "a", "--port", "IO=SDA", "--suffix", "_A",
    ]);
    p.ok(&[
        "instance", "add", "top", "--of", "pu", "--id", "b", "--port", "IO=SDA", "--suffix", "_B",
    ]);
    p.ok(&[
        "design", "create", "Board", "--root", "top", "--id", "board",
    ]);
    let n = p.ok(&["netlist"]);
    assert_eq!(n["design"], "board");
    let refdes: Vec<&Value> = n["occurrences"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| &o["refdes"])
        .collect();
    assert_eq!(refdes, [&json!("R1_A"), &json!("R1_B")]);
    let sda = n["nets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["name"] == "SDA")
        .unwrap();
    assert_eq!(sda["members"].as_array().unwrap().len(), 2);
    assert_eq!(sda["ports"][0]["port"], format!("board:a/port:{port}"));
    assert_eq!(p.ok(&["netlist", "Board"]), n);
    // ERC: the pull-ups hold SDA to GND, so nothing is wrong but a lone
    // net: SDA has two pins, GND two.
    let erc = p.ok(&["erc"]);
    assert_eq!(
        (&erc["errors"], &erc["warnings"]),
        (&json!(0), &json!(0)),
        "{erc}"
    );
    p.ok(&["net", "add", "top", "SPARE", "--id", "spare"]);
    p.ok(&[
        "component",
        "add",
        "top",
        "--of",
        "r_100k",
        "--id",
        "r9",
        "--refdes",
        "R9",
    ]);
    p.ok(&["connect", "top/r9/1", "SPARE"]);
    let erc = p.ok(&["erc", "board"]);
    let found = &erc["designs"][0]["findings"];
    let codes: Vec<&Value> = found
        .as_array()
        .unwrap()
        .iter()
        .map(|f| &f["code"])
        .collect();
    assert_eq!(codes, [&json!("pin_unconnected"), &json!("net_single_pin")]);
    assert_eq!(found[0]["refs"], json!(["board:r9/2"]));
    let single = found[1]["id"].as_str().unwrap().to_owned();
    assert_eq!(single.len(), 16);
    // Waivers and severities are erc.json's.
    p.fails(
        &["erc", "waive", "0123456789abcdef", "--reason", "x"],
        "not_found",
        1,
    );
    let w = p.ok(&["erc", "waive", &single, "--reason", "a test point"]);
    assert_eq!(
        w["erc"]["waivers"][&single],
        json!({"reason": "a test point", "by": "agent"})
    );
    let erc = p.ok(&["erc"]);
    assert_eq!(
        (&erc["warnings"], &erc["designs"][0]["waived"]),
        (&json!(1), &json!(1))
    );
    p.ok(&["erc", "configure", "--severity", "pin_unconnected=off"]);
    let erc = p.ok(&["erc"]);
    assert_eq!(erc["warnings"], 0, "{erc}");
    p.fails(
        &["erc", "configure", "--severity", "nope=off"],
        "invalid_param",
        1,
    );
    p.fails(
        &["erc", "configure", "--severity", "net_single_pin=loud"],
        "invalid_param",
        1,
    );
    // A waiver whose finding is gone says so.
    p.ok(&["connect", "top/r9/2", "SPARE"]);
    let erc = p.ok(&["erc"]);
    assert_eq!(erc["findings"][0]["code"], "waiver_unused", "{erc}");
    p.ok(&["erc", "waive", &single, "--remove"]);
    p.ok(&["erc", "configure", "--severity", "pin_unconnected=default"]);
    // With nothing left in it, erc.json goes.
    assert!(!p.direct.join("board/erc.json").exists());
    // `check` reads every file and runs ERC on every design. The two
    // warnings: its parts have LCSC offers and this machine has no
    // catalogue to judge their supply by, and its resistor `r` is a box
    // under the built-in ANSI standards (sym_shape).
    let report = p.ok(&["check"]);
    assert_eq!(
        (&report["errors"], &report["warnings"]),
        (&json!(0), &json!(2)),
        "{report}"
    );
    assert_eq!(report["supply"][0]["details"]["reason"], "missing");
    p.ok(&[
        "component",
        "add",
        "top",
        "--of",
        "r_100k",
        "--id",
        "r8",
        "--refdes",
        "R9",
    ]);
    let e = p.fails(&["check"], "check_failed", 1);
    let erc = &e["details"]["report"]["erc"]["designs"][0]["findings"];
    assert!(
        erc.as_array()
            .unwrap()
            .iter()
            .any(|f| f["code"] == "refdes_duplicate"),
        "{e}"
    );
    p.write("board/rails/x.json", "{");
    let e = p.fails(&["check"], "check_failed", 1);
    assert_eq!(
        e["details"]["report"]["faults"][0]["details"]["path"],
        "rails/x.json"
    );
    // A broken file refuses the design, naming it.
    p.write("board/blocks/pu/components/r.json", "{");
    let e = p.fails(&["netlist"], "invalid_json", 1);
    assert_eq!(
        e["details"]["faults"][0]["details"]["path"],
        "blocks/pu/components/r.json"
    );
}

/// Every file under `dir`, by path relative to it, with its bytes.
fn tree(dir: &Path) -> std::collections::BTreeMap<String, Vec<u8>> {
    let mut out = std::collections::BTreeMap::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in fs::read_dir(&d).unwrap().flatten() {
            let path = e.path();
            if path.is_dir() {
                stack.push(path);
            } else {
                let rel = path
                    .strip_prefix(dir)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                out.insert(rel, fs::read(&path).unwrap());
            }
        }
    }
    out
}

/// The paths that differ between two trees.
fn changed(
    a: &std::collections::BTreeMap<String, Vec<u8>>,
    b: &std::collections::BTreeMap<String, Vec<u8>>,
) -> Vec<String> {
    a.keys()
        .chain(b.keys())
        .filter(|k| a.get(*k) != b.get(*k))
        .cloned()
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect()
}

impl Pair {
    /// The sensor breakout, entered by its script in both projects.
    fn breakout() -> Pair {
        Pair::fixture("breakout")
    }

    /// [`Pair::breakout`] replayed by its script: its fixture's setup.
    fn breakout_replayed() -> Pair {
        let p = Pair::projects();
        for (path, text) in breakout::footprints() {
            p.write(&format!("board/{path}"), &text);
        }
        for args in breakout::script() {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            p.ok(&args);
        }
        p
    }

    /// The breakout's project with the notch board's footprints
    /// (`support/notch_board.rs`, ryueda 9.A).
    fn notch() -> Pair {
        let p = Pair::projects();
        for (path, text) in notch_board::footprints() {
            p.write(&format!("board/{path}"), &text);
        }
        for args in breakout::script() {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            p.ok(&args);
        }
        p
    }

    /// The RP2040 (`support/rp2040.rs`) made ready for a board
    /// (`support/rp2040_parts.rs`): footprints, the USB pairs at 90 Ω and
    /// the qspi class.
    fn rp2040() -> Pair {
        Pair::fixture("rp2040")
    }

    /// [`Pair::rp2040`] replayed by its scripts: its fixture's setup.
    fn rp2040_replayed() -> Pair {
        let p = Pair::projects();
        for (path, text) in rp2040_parts::footprints() {
            p.write(&format!("board/{path}"), &text);
        }
        for args in rp2040::script().into_iter().chain(rp2040_parts::script()) {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            p.ok(&args);
        }
        p
    }

    /// The buck (`support/buck.rs`) made ready for a board
    /// (`support/buck_parts.rs`): footprints and the power class.
    fn buck() -> Pair {
        Pair::fixture("buck")
    }

    /// [`Pair::buck`] replayed by its scripts: its fixture's setup.
    fn buck_replayed() -> Pair {
        let p = Pair::projects();
        for (path, text) in buck_parts::footprints() {
            p.write(&format!("board/{path}"), &text);
        }
        for args in buck::script().into_iter().chain(buck_parts::script()) {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            p.ok(&args);
        }
        p
    }

    /// The buck with its parts' bodies (`support/buck_bodies.rs`, ryueda
    /// 9.D): footprints with heights and models, the models' files, and
    /// 7.G's board replayed.
    fn buck_bodies() -> Pair {
        let p = Pair::buck();
        for (path, text) in buck_bodies::footprints() {
            p.write(&format!("board/{path}"), &text);
        }
        for (path, bytes) in buck_bodies::models() {
            for top in [&p.direct, &p.daemon] {
                let at = top.join("board").join(&path);
                fs::create_dir_all(at.parent().unwrap()).unwrap();
                fs::write(at, &bytes).unwrap();
            }
        }
        for args in buck_board::script() {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            p.ok(&args);
        }
        p
    }
}

#[test]
fn pdm_settings_and_properties_answer_alike_in_process_and_through_the_daemon() {
    let p = Pair::breakout();
    p.ok(&["pdm", "init"]);
    let v = p.ok(&["pdm", "configure", "--revisions", "numeric"]);
    assert_eq!(v["revisions"], "numeric", "{v}");
    p.ok(&["props", "set", "board", "number=100-0001"]);
    let v = p.ok(&["props", "show", "board"]);
    assert_eq!(v["kind"], "design", "{v}");
    let number = v["properties"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["name"] == "number")
        .unwrap();
    assert_eq!(
        (&number["value"], &number["from"]),
        (&json!("100-0001"), &json!("properties")),
        "{v}"
    );
    p.fails(
        &["props", "set", "board", "colour=red"],
        "property_unknown",
        1,
    );
    p.fails(&["props", "show", "nope"], "not_found", 1);
    // ryueda 15.C: a declaration typed; its fault points into it.
    p.ok(&[
        "pdm",
        "configure",
        "--property",
        r#"pitch={"type": "quantity", "dim": "length"}"#,
    ]);
    let e = p.fails(
        &[
            "pdm",
            "configure",
            "--property",
            r#"finish={"type": "colour"}"#,
        ],
        "invalid_param",
        1,
    );
    assert_eq!(e["details"]["pointer"], "/properties/finish/type", "{e}");
    p.fails(&["pdm", "configure", "--property", "finish"], "usage", 2);
    p.ok(&["pdm", "configure", "--remove-property", "pitch"]);
    // --approvals is an object: anything else is refused at its pointer
    // (a usage error before 15.C).
    let e = p.fails(
        &["pdm", "configure", "--approvals", "[1]"],
        "invalid_param",
        1,
    );
    assert_eq!(e["details"]["pointer"], "/approvals", "{e}");
}

#[test]
fn the_sensor_breakout_from_the_cli() {
    let p = Pair::breakout();
    let n = p.ok(&["netlist"]);
    let refdes: Vec<(&str, &str)> = n["occurrences"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| {
            (
                o["reference"].as_str().unwrap(),
                o["refdes"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        refdes,
        [
            ("board:c2", "C2"),
            ("board:c3", "C3"),
            ("board:j1", "J1"),
            ("board:r1", "R1"),
            ("board:r2", "R2"),
            ("board:u2", "U2"),
            ("board:s1/c1", "C1"),
            ("board:s1/u1", "U1"),
        ]
    );
    let names: Vec<&str> = n["nets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["3V3", "GND", "SCL", "SDA", "VIN"]);
    let sda = &n["nets"][3];
    let pins: Vec<&Value> = sda["members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| &m["pin"])
        .collect();
    assert_eq!(
        pins,
        [
            &json!("board:j1/4"),
            &json!("board:r1/1"),
            &json!("board:s1/u1/3")
        ]
    );
    let erc = p.ok(&["erc"]);
    assert_eq!(
        (&erc["errors"], &erc["warnings"]),
        (&json!(0), &json!(0)),
        "{erc}"
    );
    let report = p.ok(&["check"]);
    assert_eq!(report["errors"], 0, "{report}");
    // Each edit touches only what it must.
    let board = p.direct.join("board");
    let before = tree(&board);
    p.ok(&[
        "component",
        "add",
        "breakout",
        "--of",
        "c_100n",
        "--id",
        "c4",
    ]);
    p.ok(&["connect", "breakout/c4/1", "rail:VIN"]);
    let after = tree(&board);
    assert_eq!(
        changed(&before, &after),
        ["blocks/breakout/components/c4.json"]
    );
    let before = after;
    p.ok(&["net", "rename", "breakout/SDA", "I2C_SDA"]);
    let after = tree(&board);
    assert_eq!(changed(&before, &after), ["blocks/breakout/nets/sda.json"]);
    let before = after;
    p.ok(&["net", "add", "breakout", "TP", "--id", "tp"]);
    p.ok(&["connect", "breakout/c4/2", "TP"]);
    let middle = tree(&board);
    let j = p.ok(&["net", "join", "breakout/TP", "rail:GND"]);
    assert_eq!(j["moved"], json!(["breakout/c4/2"]));
    let after = tree(&board);
    assert_eq!(
        changed(&before, &after),
        ["blocks/breakout/components/c4.json"]
    );
    assert_eq!(
        changed(&middle, &after),
        [
            "blocks/breakout/components/c4.json",
            "blocks/breakout/nets/tp.json"
        ]
    );
    let erc = p.ok(&["erc"]);
    assert_eq!(
        (&erc["errors"], &erc["warnings"]),
        (&json!(0), &json!(0)),
        "{erc}"
    );
    // The join is one change: undone and redone through the daemon.
    let daemon = p.daemon.join("board");
    let joined = tree(&daemon);
    let (code, u) = p.run_in(&p.daemon, "board", &["undo"]);
    assert_eq!(code, 0, "{u}");
    assert_eq!(
        changed(&joined, &tree(&daemon)),
        [
            "blocks/breakout/components/c4.json",
            "blocks/breakout/nets/tp.json"
        ]
    );
    let (code, r) = p.run_in(&p.daemon, "board", &["redo"]);
    assert_eq!(code, 0, "{r}");
    assert_eq!(tree(&daemon), joined);
    // A block created and undone leaves no folder behind.
    assert_eq!(
        p.run_in(
            &p.daemon,
            "board",
            &["block", "create", "Spare", "--id", "spare"]
        )
        .0,
        0
    );
    assert_eq!(p.run_in(&p.daemon, "board", &["undo"]).0, 0);
    assert!(!daemon.join("blocks/spare").exists());
}

/// Copies `from` (a folder) to `to`, byte for byte.
fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for e in fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let at = to.join(e.file_name());
        if e.path().is_dir() {
            copy_tree(&e.path(), &at);
        } else {
            fs::copy(e.path(), at).unwrap();
        }
    }
}

/// Every file under `dir`, relative, with `/`.
fn files_under(dir: &Path) -> Vec<String> {
    let mut out: Vec<String> = tree(dir).into_keys().collect();
    out.sort();
    out
}

#[test]
fn kicad_import_from_the_cli() {
    let p = Pair::projects();
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/kicad");
    for top in [&p.direct, &p.daemon] {
        copy_tree(&data, &top.join("kicad"));
    }
    let args = [
        "import",
        "kicad",
        "../kicad/symbols/Ryu_Test.kicad_sym",
        "../kicad/footprints/Ryu_Test.pretty",
        "--models",
        "../kicad/3dmodels",
    ];
    // A dry run says what would change, and writes nothing.
    let mut dry = args.to_vec();
    dry.push("--dry-run");
    let r = p.ok(&dry);
    assert_eq!(r["dry_run"], true);
    assert_eq!(
        r["footprints"]["added"],
        json!([
            "lib/self/footprint/ryu_test_every_pad",
            "lib/self/footprint/ryu_test_r_0402"
        ])
    );
    assert!(!p.daemon.join("board/library").exists());

    // Into the library project the board names: its files, guarded by
    // its revision.
    let rev = p.ok(&["lib", "list"])["libraries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["alias"] == "passives")
        .unwrap()["revision"]
        .as_str()
        .unwrap()
        .to_owned();
    let mut into = args.to_vec();
    into.extend(["--into", "passives", "--expect", "stale"]);
    p.fails(&into, "conflict", 1);
    let n = into.len();
    into[n - 1] = &rev;
    let r = p.ok(&into);
    assert_eq!(r["library"], "passives");
    assert_eq!(
        r["files"],
        json!([
            "../passives/library/components/ryu_test_nand2.json",
            "../passives/library/components/ryu_test_r.json",
            "../passives/library/components/ryu_test_r_10k.json",
            "../passives/library/components/ryu_test_sensor.json",
            "../passives/library/footprints/ryu_test_every_pad.json",
            "../passives/library/footprints/ryu_test_r_0402.json",
            "../passives/library/models/every_pad.step",
            "../passives/library/models/r_0402.step",
            "../passives/library/symbols/ryu_test_nand2.json",
            "../passives/library/symbols/ryu_test_r.json",
            "../passives/library/symbols/ryu_test_sensor.json"
        ])
    );
    assert_eq!(r["refused"], json!([]));
    // Six: Every_Pad's net_tie_pad_groups, the one field ignored before,
    // is read since ryueda 16.E.
    assert_eq!(r["notices"].as_array().unwrap().len(), 6);
    assert!(!p.daemon.join("board/library").exists());
    let listed = p.ok(&["symbol", "list", "--library", "passives"]);
    assert_eq!(listed["symbols"].as_array().unwrap().len(), 3);
    // A design project reads the component through the alias.
    p.ok(&["libcomp", "show", "lib/passives/libcomp/ryu_test_r_10k"]);

    // Through the daemon the import is one entry with exactly the library
    // project's files it wrote, undone and redone whole.
    let passives = p.daemon.join("passives");
    let written = files_under(&passives);
    let run = |args: &[&str]| p.run_in(&p.daemon, "board", args);
    let (_, h) = run(&["history"]);
    let entry = h["result"]["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["method"] == "import.kicad")
        .unwrap()
        .clone();
    let paths: Vec<&str> = entry["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["path"].as_str().unwrap())
        .collect();
    assert_eq!(paths.len(), 11, "{paths:?}");
    assert!(
        paths.iter().all(|f| f.starts_with("../passives/")),
        "{paths:?}"
    );
    let (code, u) = run(&["undo"]);
    assert_eq!(code, 0, "{u}");
    assert_eq!(files_under(&passives), [".gitattributes", "ryueda.json"]);
    let (code, r) = run(&["redo"]);
    assert_eq!(code, 0, "{r}");
    assert_eq!(files_under(&passives), written);

    // Into this project's own library, from the board.
    let r = p.ok(&args);
    assert_eq!(r["library"], "self");
    assert_eq!(
        r["models"]["added"],
        json!(["every_pad.step", "r_0402.step"])
    );
    p.ok(&["check"]);
    // Again: nothing.
    assert_eq!(p.ok(&args)["files"], json!([]));
    // A model that isn't where the import looks is said, by the file
    // that names it.
    let r = p.ok(&[
        "import",
        "kicad",
        "../kicad/footprints/Ryu_Test.pretty",
        "--dry-run",
    ]);
    let unresolved: Vec<&str> = r["notices"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| n["code"] == "import_unresolved")
        .map(|n| n["details"]["path"].as_str().unwrap())
        .collect();
    assert_eq!(unresolved.len(), 2, "{r}");
    for at in unresolved {
        assert!(
            at.starts_with("<root>") && at.ends_with(".kicad_mod"),
            "{at}"
        );
    }
    // Legacy files and unknown aliases are refused.
    p.write("kicad/old.lib", "EESchema-LIBRARY Version 2.4\n");
    p.fails(
        &["import", "kicad", "../kicad/old.lib"],
        "kicad_legacy_unsupported",
        1,
    );
    let mut nowhere = args.to_vec();
    nowhere.extend(["--into", "nowhere"]);
    p.fails(&nowhere, "library_missing", 1);
}

/// Altium libraries (ryueda 11.C), written by our own writer: a dry run,
/// into a library project guarded by its revision, one undoable entry
/// through the daemon, into this project, again nothing, the IntLib
/// finding the same objects, and --mechanical naming a layer.
#[test]
fn altium_import_from_the_cli() {
    let p = Pair::projects();
    for top in [&p.direct, &p.daemon] {
        altium_gen::write(&top.join("altium"));
    }
    let args = [
        "import",
        "altium",
        "../altium/Ryu_Test.SchLib",
        "../altium/Ryu_Test.PcbLib",
    ];
    let mut dry = args.to_vec();
    dry.push("--dry-run");
    let r = p.ok(&dry);
    assert_eq!(r["dry_run"], true);
    assert_eq!(
        r["footprints"]["added"],
        json!([
            "lib/self/footprint/ryu_test_npth",
            "lib/self/footprint/ryu_test_r0402",
            "lib/self/footprint/ryu_test_soic-14",
            "lib/self/footprint/ryu_test_to-220"
        ])
    );
    assert_eq!(r["refused"], json!([]));
    let codes: Vec<&str> = r["notices"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["code"].as_str().unwrap())
        .collect();
    assert_eq!(
        codes,
        [
            "import_rounded",
            "import_codepage_assumed",
            "import_dropped",
            "import_sim_model_dropped"
        ]
    );
    assert!(!p.daemon.join("board/library").exists());

    // Into the library project, guarded by its revision.
    let rev = p.ok(&["lib", "list"])["libraries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["alias"] == "passives")
        .unwrap()["revision"]
        .as_str()
        .unwrap()
        .to_owned();
    let mut into = args.to_vec();
    into.extend(["--into", "passives", "--expect", "stale"]);
    p.fails(&into, "conflict", 1);
    let n = into.len();
    into[n - 1] = &rev;
    let r = p.ok(&into);
    assert_eq!(r["library"], "passives");
    assert_eq!(r["files"].as_array().unwrap().len(), 12, "{r}");
    assert!(
        r["files"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f.as_str().unwrap().starts_with("../passives/library/")),
        "{r}"
    );
    p.ok(&["libcomp", "show", "lib/passives/libcomp/ryu_test_r_alt"]);
    let c = p.ok(&["libcomp", "show", "lib/passives/libcomp/ryu_test_r"]);
    assert_eq!(c["libcomp"]["value"], "10k", "{c}");
    assert_eq!(c["libcomp"]["mpn"], "RC0402FR-0710KL", "{c}");

    // Through the daemon: one entry with exactly the files it wrote,
    // undone and redone whole.
    let passives = p.daemon.join("passives");
    let written = files_under(&passives);
    let run = |args: &[&str]| p.run_in(&p.daemon, "board", args);
    let (_, h) = run(&["history"]);
    let entry = h["result"]["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["method"] == "import.altium")
        .unwrap()
        .clone();
    assert_eq!(entry["files"].as_array().unwrap().len(), 12, "{entry}");
    let (code, u) = run(&["undo"]);
    assert_eq!(code, 0, "{u}");
    assert_eq!(files_under(&passives), [".gitattributes", "ryueda.json"]);
    let (code, r) = run(&["redo"]);
    assert_eq!(code, 0, "{r}");
    assert_eq!(files_under(&passives), written);

    // Into this project's own library; again, nothing.
    let r = p.ok(&args);
    assert_eq!(r["library"], "self");
    assert_eq!(r["models"]["added"], json!(["box_1x2x3.step"]));
    p.ok(&["check"]);
    assert_eq!(p.ok(&args)["files"], json!([]));
    // The IntLib holds the same libraries: the same objects, unchanged.
    let r = p.ok(&["import", "altium", "../altium/Ryu_Test.IntLib"]);
    assert_eq!(r["files"], json!([]), "{r}");
    assert_eq!(r["footprints"]["unchanged"], 4);
    // A mechanical layer named moves what is on it.
    let mut fab = args.to_vec();
    fab.extend(["--mechanical", "13=fab"]);
    let r = p.ok(&fab);
    assert_eq!(
        r["footprints"]["updated"],
        json!(["lib/self/footprint/ryu_test_soic-14"])
    );
    let f = p.ok(&["footprint", "show", "lib/self/footprint/ryu_test_soic-14"]);
    assert!(f.to_string().contains("fab.top"), "{f}");
    let mut wrong = args.to_vec();
    wrong.extend(["--mechanical", "20=fab"]);
    p.fails(&wrong, "invalid_param", 1);
    p.fails(
        &["import", "altium", "../altium/missing.SchLib"],
        "not_found",
        1,
    );
}

#[test]
fn properties_and_designator_formats_from_the_cli() {
    let p = Pair::breakout();
    let e = p.ok(&[
        "project",
        "edit",
        "--property",
        "company=Seiraiyu",
        "--sheet-size",
        "a4",
        "--orientation",
        "portrait",
    ]);
    assert_eq!(e["sheet_nm"], json!([210_000_000, 297_000_000]));
    assert_eq!(e["properties"], json!({"company": "Seiraiyu"}));
    let m = fs::read_to_string(p.direct.join("board/ryueda.json")).unwrap();
    assert!(m.contains("\"format\": 2"), "{m}");
    p.fails(
        &["project", "edit", "--property", "refdes=x"],
        "invalid_param",
        1,
    );
    p.fails(&["project", "edit", "--sheet-size", "a7"], "usage", 2);
    p.ok(&["block", "edit", "sensor", "--property", "base=100"]);
    p.ok(&[
        "instance",
        "add",
        "breakout",
        "--of",
        "sensor",
        "--id",
        "s2",
        "--port",
        "SDA=SDA",
        "--port",
        "SCL=SCL",
        "--refdes",
        "offset_hundreds",
    ]);
    p.ok(&[
        "instance",
        "edit",
        "breakout/s1",
        "--refdes",
        "{prefix}{number + base}{rest}",
        "--property",
        "base=500",
    ]);
    let refdes = |p: &Pair| -> Vec<(String, String)> {
        p.ok(&["netlist"])["occurrences"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|o| o["reference"].as_str().unwrap().contains('/'))
            .map(|o| {
                (
                    o["reference"].as_str().unwrap().to_owned(),
                    o["refdes"].as_str().unwrap_or("").to_owned(),
                )
            })
            .collect()
    };
    let pairs = |list: &[(&str, &str)]| -> Vec<(String, String)> {
        list.iter()
            .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
            .collect()
    };
    // The instance's own property first; the second layer of the stack
    // takes the preset's hundreds.
    assert_eq!(
        refdes(&p),
        pairs(&[
            ("board:s1/c1", "C501"),
            ("board:s1/u1", "U501"),
            ("board:s2/c1", "C201"),
            ("board:s2/u1", "U201"),
        ])
    );
    // Without it, the block's default.
    p.ok(&[
        "instance",
        "edit",
        "breakout/s1",
        "--unset-property",
        "base",
    ]);
    assert_eq!(refdes(&p)[1], pairs(&[("board:s1/u1", "U101")])[0]);
    // A format that doesn't parse is refused; one naming a property no
    // level sets leaves no designator, and ERC says why.
    p.fails(
        &["instance", "edit", "breakout/s1", "--refdes", "{refdes"],
        "refdes_format_invalid",
        1,
    );
    p.ok(&[
        "instance",
        "edit",
        "breakout/s1",
        "--refdes",
        "{refdes}{nope}",
    ]);
    let erc = p.ok(&["erc"]);
    let missing: Vec<&Value> = erc["designs"][0]["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["code"] == "refdes_missing")
        .collect();
    assert_eq!(missing.len(), 2, "{erc}");
    assert_eq!(
        missing[0]["details"]["error"]["code"],
        json!("property_unknown")
    );
}

/// Copies a file the daemon side of a pair wrote, for people to look at
/// (`target/ryueda-look`).
fn keep_for_looking(from: &Path, name: &str) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/ryueda-look");
    fs::create_dir_all(&dir).unwrap();
    fs::copy(from, dir.join(name)).unwrap();
}

/// The project's own standards: read whole, changed by a merge patch,
/// written only where they differ from the built-in ones, undone.
#[test]
fn standards_from_the_cli() {
    let p = Pair::projects();
    let got = p.ok(&["standards"]);
    assert_eq!(got["from"], "built_in", "{got}");
    assert_eq!(got["standards"]["shapes"], "ansi");
    assert_eq!(got["standards"]["grid_nm"], 1_270_000);
    assert!(got["standards"]["classes"]["ic"]["sides"]["power_in"] == "up");
    let set = p.ok(&[
        "standards",
        "set",
        r#"{"shapes": "iec", "classes": {"ic": {"max_pins_per_unit": 100}}}"#,
    ]);
    assert_eq!(set["from"], "self", "{set}");
    assert_eq!(set["standards"]["shapes"], "iec");
    // A class patched keeps the rest of its rule.
    assert_eq!(set["standards"]["classes"]["ic"]["max_pins_per_unit"], 100);
    assert_eq!(set["standards"]["classes"]["ic"]["sides"]["power_in"], "up");
    let file: Value =
        serde_json::from_slice(&fs::read(p.direct.join("board/library/standards.json")).unwrap())
            .unwrap();
    assert_eq!(file["shapes"], "iec");
    assert!(file.get("grid_nm").is_none(), "{file}");
    // The library project has none of its own: the project's judge it.
    assert_eq!(
        p.ok(&["standards", "--library", "passives"])["from"],
        "self"
    );
    // Refusals: a bad value, a field no standards have.
    let e = p.fails(
        &["standards", "set", r#"{"grid_nm": 0}"#],
        "standards_invalid",
        1,
    );
    assert_eq!(e["details"]["faults"][0]["details"]["pointer"], "/grid_nm");
    p.fails(
        &["standards", "set", r#"{"colour": "red"}"#],
        "invalid_param",
        1,
    );
    // Back to the built-in shapes and class: the file goes.
    p.ok(&["standards", "set", r#"{"shapes": null, "classes": null}"#]);
    assert!(!p.direct.join("board/library/standards.json").exists());
}

/// ryueda 15.C (#1196): `@FILE` is read from the folder the command runs
/// as, `-C`'s, as ryucad's and ryuplm's are; the value parsers clap runs
/// read it so too.
#[test]
fn a_json_file_is_read_relative_to_dash_c() {
    let p = Pair::projects();
    for top in [&p.direct, &p.daemon] {
        fs::write(top.join("board/ops.json"), RESISTOR).unwrap();
        let (code, v) = p.run_in(
            top,
            "",
            &["-C", "board", "symbol", "create", "R", "--ops", "@ops.json"],
        );
        assert_eq!(code, 0, "{v}");
    }
}

/// #1196: a JSON-valued flag takes @FILE (here UTF-16 with its byte order
/// mark, as Windows PowerShell 5.1's `>` writes it) and `-` (stdin), in
/// process and through the daemon alike; only one flag of a command reads
/// stdin, and a missing file is refused naming it.
#[test]
fn json_flags_take_a_file_and_stdin() {
    let p = Pair::projects();
    let patch = r#"{"shapes": "iec", "classes": {"ic": {"max_pins_per_unit": 100}}}"#;
    let mut utf16 = vec![0xFF, 0xFE];
    for u in patch.encode_utf16() {
        utf16.extend(u.to_le_bytes());
    }
    for top in [&p.direct, &p.daemon] {
        fs::write(top.join("board/patch.json"), &utf16).unwrap();
    }
    let set = p.ok(&["standards", "set", "@patch.json"]);
    assert_eq!(set["standards"]["shapes"], "iec", "{set}");
    assert_eq!(set["standards"]["classes"]["ic"]["max_pins_per_unit"], 100);
    // Stdin, a space inside a value.
    for top in [&p.direct, &p.daemon] {
        let out = p
            .command_in(top, "board", &["standards", "set", "-"])
            .write_stdin(r#"{"shapes": "ansi"}"#)
            .output()
            .unwrap();
        let (code, v) = parse(out, top);
        assert_eq!(code, 0, "{v}");
        assert_eq!(v["result"]["standards"]["shapes"], "ansi", "{v}");
    }
    // A missing file: refused naming it.
    let e = p.fails(&["standards", "set", "@nope.json"], "invalid_param", 1);
    assert!(e["message"].as_str().unwrap().contains("nope.json"), "{e}");
    // Two flags of one command can't both read stdin.
    for top in [&p.direct, &p.daemon] {
        let out = p
            .command_in(
                top,
                "board",
                &["board", "edit", "x", "--outline", "-", "--stackup", "-"],
            )
            .write_stdin(r#"{"start": ["0", "0"], "edges": []}"#)
            .output()
            .unwrap();
        let (code, v) = parse(out, top);
        assert_eq!(
            (code, v["error"]["code"].as_str()),
            (1, Some("invalid_param")),
            "{v}"
        );
        assert_eq!(v["error"]["details"]["flag"], "--stackup", "{v}");
        assert!(
            v["error"]["message"]
                .as_str()
                .unwrap()
                .contains("only one flag"),
            "{v}"
        );
    }
}

/// A symbol's class: given, changed, taken off; a symbol with none stays
/// format 1.
#[test]
fn a_symbols_class_from_the_cli() {
    let p = Pair::projects();
    let made = p.ok(&[
        "symbol", "create", "R", "--ops", RESISTOR, "--class", "resistor",
    ]);
    assert_eq!(made["symbol"]["class"], "resistor", "{made}");
    let file = fs::read_to_string(p.direct.join("board/library/symbols/r.json")).unwrap();
    assert!(file.contains("\"format\": 2"), "{file}");
    let edited = p.ok(&["symbol", "edit", "r", "--class", "none"]);
    assert!(edited["symbol"].get("class").is_none(), "{edited}");
    let file = fs::read_to_string(p.direct.join("board/library/symbols/r.json")).unwrap();
    assert!(file.contains("\"format\": 1"), "{file}");
    let e = p.fails(
        &["symbol", "edit", "r", "--class", "gizmo"],
        "invalid_param",
        1,
    );
    assert!(
        e["details"]["classes"]
            .as_array()
            .unwrap()
            .contains(&json!("ic"))
    );
}

/// #1593: a symbol drawn from a pin table file, CSV or JSON, laid out by
/// the standards and linting clean; a bad table points at its cell.
#[test]
fn a_symbol_from_a_pin_table_from_the_cli() {
    let p = Pair::projects();
    p.write(
        "board/pins.csv",
        "number,name,type\n1,VDD,power_in\n2,GND,power_in\n3,SDA,io\n4,SCL,io\n5,EN,in\n",
    );
    let v = p.ok(&["symbol", "create", "Sensor", "--from-pins", "pins.csv"]);
    assert_eq!(v["symbol"]["class"], "ic", "{v}");
    assert_eq!(v["symbol"]["pins"]["1"]["side"], "up");
    assert_eq!(v["symbol"]["pins"]["2"]["side"], "down");
    let lint = p.ok(&["lib", "check", "--symbol", "sensor"]);
    assert_eq!(lint["symbols"][0]["findings"], json!([]), "{lint}");
    // Units from a JSON table: a box each.
    p.write(
        "board/dual.json",
        r#"[{"number":"1","name":"OUTA","type":"out","unit":1},{"number":"2","name":"INA","type":"in","unit":1},
            {"number":"7","name":"OUTB","type":"out","unit":2},{"number":"6","name":"INB","type":"in","unit":2}]"#,
    );
    let v = p.ok(&["symbol", "create", "Dual", "--from-pins", "dual.json"]);
    assert_eq!(v["symbol"]["units"], 2, "{v}");
    // A bad table points at its cell.
    p.write("board/bad.csv", "number,name,type\n1,A,sideways\n");
    let e = p.fails(
        &["symbol", "create", "Bad", "--from-pins", "bad.csv"],
        "symbol_pins_invalid",
        1,
    );
    assert_eq!(e["details"]["pointer"], "/pins/0/type");
    p.fails(
        &[
            "symbol",
            "create",
            "X",
            "--from-pins",
            "pins.csv",
            "--template",
            "ic",
        ],
        "usage",
        2,
    );
}

/// Symbols drawn from the standards' templates: a resistor to the
/// project's shapes, an IC from its pins, ops applied after.
#[test]
fn symbols_from_templates() {
    let p = Pair::projects();
    let r = p.ok(&["symbol", "create", "R", "--template", "resistor"]);
    assert_eq!(r["symbol"]["class"], "resistor", "{r}");
    assert_eq!(r["symbol"]["graphics"]["g1"]["type"], "polyline");
    p.ok(&["standards", "set", r#"{"shapes": "iec"}"#]);
    let box_r = p.ok(&["symbol", "create", "R box", "--template", "resistor"]);
    assert_eq!(box_r["symbol"]["graphics"]["g1"]["type"], "rect");
    let u = p.ok(&[
        "symbol",
        "create",
        "Sensor",
        "--template",
        "ic",
        "--pins",
        r#"[{"number": "1", "name": "VDD", "type": "power_in"},
            {"number": "2", "name": "GND", "type": "power_in"},
            {"number": "3", "name": "SDA", "type": "bidirectional"},
            {"number": "4", "name": "SCL", "type": "bidirectional"}]"#,
        "--ops",
        r#"[{"op": "add", "graphic": "text", "text": "BME", "at": [0, 0], "size": "1.27 mm"}]"#,
    ]);
    let pins = &u["symbol"]["pins"];
    assert_eq!(
        (&pins["1"]["side"], &pins["2"]["side"]),
        (&json!("up"), &json!("down"))
    );
    assert_eq!(u["added"], json!(["g2"]));
    // #758: the op-amp template, a dual with its supplies on unit 1.
    let amp = p.ok(&[
        "symbol",
        "create",
        "OPA1612",
        "--template",
        "opamp",
        "--units",
        "2",
        "--pins",
        r#"[{"number": "2", "name": "-", "type": "input", "unit": 1},
            {"number": "3", "name": "+", "type": "input", "unit": 1},
            {"number": "1", "name": "~", "type": "output", "unit": 1},
            {"number": "6", "name": "-", "type": "input", "unit": 2},
            {"number": "5", "name": "+", "type": "input", "unit": 2},
            {"number": "7", "name": "~", "type": "output", "unit": 2},
            {"number": "8", "name": "V+", "type": "power_in"},
            {"number": "4", "name": "V-", "type": "power_in"}]"#,
    ]);
    assert_eq!(
        (&amp["symbol"]["class"], &amp["symbol"]["units"]),
        (&json!("opamp"), &json!(2)),
        "{amp}"
    );
    assert_eq!(amp["symbol"]["pins"]["8"]["side"], "up");
    let lint = p.ok(&["lib", "check", "--symbol", "opa1612"]);
    let found = &lint["symbols"][0]["findings"];
    assert_eq!(found, &json!([]), "the op-amp template lints clean: {lint}");
    p.fails(
        &[
            "symbol",
            "create",
            "R2",
            "--template",
            "resistor",
            "--units",
            "2",
        ],
        "invalid_param",
        1,
    );
    // Refusals.
    p.fails(
        &["symbol", "create", "Q", "--template", "transistor"],
        "invalid_param",
        1,
    );
    p.fails(
        &[
            "symbol",
            "create",
            "X",
            "--pins",
            r#"[{"number": "1", "type": "input"}]"#,
        ],
        "invalid_param",
        1,
    );
    p.fails(
        &[
            "symbol",
            "create",
            "X",
            "--template",
            "ic",
            "--class",
            "led",
            "--pins",
            r#"[{"number": "1", "type": "input"}]"#,
        ],
        "invalid_param",
        1,
    );
}

/// A library's symbols judged: the box resistor under ANSI standards, its
/// class inferred from the component that places it, its fix applied.
#[test]
fn a_library_is_checked_from_the_cli() {
    let p = Pair::with_resistor();
    let c = p.ok(&["lib", "check"]);
    assert_eq!(c["library"], "self");
    assert_eq!(c["standards"]["from"], "built_in");
    let r = &c["symbols"][0];
    assert_eq!(
        (&r["reference"], &r["class"], &r["class_inferred"]),
        (
            &json!("lib/self/symbol/r"),
            &json!("resistor"),
            &json!(true)
        ),
        "{c}"
    );
    let shape = r["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["code"] == "sym_shape")
        .unwrap()
        .clone();
    let points: i64 = r["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["points"].as_i64().unwrap())
        .sum();
    assert_eq!(r["score"].as_i64().unwrap(), (100 - points).max(0));
    let fix = &shape["fixes"][0];
    assert_eq!(fix["symbol"], "r");
    let ops = serde_json::to_string(&fix["ops"]).unwrap();
    p.ok(&["symbol", "edit", "r", "--ops", &ops]);
    let c = p.ok(&["lib", "check", "--symbol", "r"]);
    assert!(
        !c["symbols"][0]["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["code"] == "sym_shape"),
        "{c}"
    );
    // The library project, and a rule raised to an error.
    assert_eq!(
        p.ok(&["lib", "check", "--library", "passives"])["symbols"],
        json!([])
    );
    p.ok(&["lint", "configure", "--severity", "sym_pin_side=error"]);
    p.ok(&[
        "symbol",
        "create",
        "U",
        "--template",
        "ic",
        "--pins",
        r#"[{"number": "1", "name": "VDD", "type": "power_in"}]"#,
    ]);
    p.ok(&[
        "symbol",
        "edit",
        "u",
        "--ops",
        r#"[{"op": "set", "pin": "1", "side": "left"}]"#,
    ]);
    let failed = p.fails(&["lib", "check"], "check_failed", 1);
    assert_eq!(failed["details"]["report"]["errors"], 1, "{failed}");
    p.fails(&["lib", "check", "--symbol", "nope"], "not_found", 1);
    // Counts first (#711): by code, and each symbol's, with no findings.
    let all = p.both_in("board", &["lib", "check"]).1["error"]["details"]["report"].clone();
    let sum =
        p.both_in("board", &["lib", "check", "--summary"]).1["error"]["details"]["report"].clone();
    let total: u64 = sum["by_code"]
        .as_object()
        .unwrap()
        .values()
        .map(|n| n.as_u64().unwrap())
        .sum();
    assert_eq!(
        total,
        all["errors"].as_u64().unwrap() + all["warnings"].as_u64().unwrap()
    );
    assert_eq!(sum["by_code"]["sym_pin_side"], 1, "{sum}");
    assert!(
        sum["symbols"]
            .as_array()
            .unwrap()
            .iter()
            .all(|x| x.get("findings").is_none() && x["counts"].is_object())
    );
    // One code's findings, and only the symbols holding one.
    let side = p
        .both_in("board", &["lib", "check", "--code", "sym_pin_side"])
        .1["error"]["details"]["report"]
        .clone();
    let refs: Vec<&Value> = side["symbols"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| &x["reference"])
        .collect();
    assert_eq!(refs, [&json!("lib/self/symbol/u")], "{side}");
    assert!(
        side["symbols"][0]["findings"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["code"] == "sym_pin_side")
    );
    assert_eq!(
        (side["errors"].clone(), side["warnings"].clone()),
        (all["errors"].clone(), all["warnings"].clone())
    );
    p.fails(&["lib", "check", "--code", "sch_jog"], "invalid_param", 1);
}

/// check judges the project's own symbols and those its designs place
/// from a library project, and fails on a rule raised to an error.
#[test]
fn check_judges_the_symbols_a_project_draws() {
    let p = Pair::with_resistor();
    let report = p.ok(&["check"]);
    let sym: Vec<&Value> = report["symbols"].as_array().unwrap().iter().collect();
    assert!(
        sym.iter()
            .any(|f| f["code"] == "sym_shape" && f["details"]["symbol"] == "lib/self/symbol/r"),
        "{report}"
    );
    assert!(sym.iter().all(|f| f["severity"] == "warning"));
    assert!(report["warnings"].as_u64().unwrap() >= sym.len() as u64);
    p.ok(&["lint", "configure", "--severity", "sym_shape=error"]);
    let e = p.fails(&["check"], "check_failed", 1);
    assert!(
        e["details"]["report"]["symbols"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["code"] == "sym_shape" && f["severity"] == "error")
    );
}

#[test]
fn lint_preferences_from_the_cli() {
    let p = Pair::breakout();
    p.ok(&["layout"]);
    // The defaults: no file, every rule with its weight.
    let l = p.ok(&["lint"]);
    assert_eq!(
        l["prefs"]["prefer"],
        json!({"resistor": "us", "local_nets": "wires"})
    );
    assert!(
        l["rules"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["code"] == "sch_topology")
    );
    // Every rule says what it finds, why, how to fix it and its evidence;
    // --explain gives one with the project's weight and severity for it.
    let e = p.ok(&["lint", "--explain", "sch_floating"]);
    for f in ["code", "weight", "unit", "what", "why", "fix", "evidence"] {
        assert!(
            e["rule"][f].is_string() || e["rule"][f].is_number(),
            "{f}: {e}"
        );
    }
    assert_eq!(e["weight_now"], json!(8));
    assert_eq!(e["severity_now"], json!("warning"));
    let u = p.fails(&["lint", "--explain", "sch_nonsense"], "not_found", 1);
    assert!(
        u["details"]["codes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c == "sch_floating"),
        "{u}"
    );
    let sheet = |d: &Value| d["blocks"][0]["sheets"][0].clone();
    let codes = |d: &Value| -> Vec<String> {
        sheet(d)["findings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["code"].as_str().unwrap().to_owned())
            .collect()
    };
    let before = p.ok(&["describe", "--block", "breakout"]);
    assert!(!codes(&before).contains(&"sch_resistor_style".to_owned()));
    // The box preferred: R1 and R2 are zigzags, and their symbol is judged
    // once, in the library, not on the sheet.
    let tried = p.ok(&["lint", "configure", "--prefer", "resistor=iec", "--dry-run"]);
    assert!(!p.direct.join("board/lint.json").exists());
    let came: Vec<&Value> = tried["symbols"]["came"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["code"] == "sym_shape")
        .collect();
    assert_eq!(came.len(), 1, "{tried}");
    p.ok(&[
        "lint",
        "configure",
        "--prefer",
        "resistor=iec",
        "--weight",
        "sch_resistor_style=4",
    ]);
    let lint = p.ok(&["lint"]);
    assert_eq!(lint["prefs"]["weights"]["sym_shape"], 4, "{lint}");
    let after = p.ok(&["describe", "--block", "breakout"]);
    assert_eq!(
        sheet(&after)["score"],
        sheet(&before)["score"],
        "a resistor's drawing costs the sheet nothing"
    );
    // A rule made an error fails the check.
    p.ok(&["lint", "configure", "--severity", "sch_out_of_line=error"]);
    p.fails(&["check"], "check_failed", 1);
    // Every preference back to its default: the file goes, the check passes.
    p.ok(&[
        "lint",
        "configure",
        "--prefer",
        "resistor=default",
        "--weight",
        "sym_shape=default",
        "--severity",
        "sch_out_of_line=default",
    ]);
    assert!(!p.direct.join("board/lint.json").exists());
    p.ok(&["check"]);
    // Refusals name what they refuse.
    let e = p.fails(
        &["lint", "configure", "--weight", "sch_nonsense=1"],
        "invalid_param",
        1,
    );
    assert_eq!(e["details"]["param"], json!("weights/sch_nonsense"));
    p.fails(
        &["lint", "configure", "--prefer", "resistor=round"],
        "invalid_param",
        1,
    );
}

#[test]
fn schematics_from_the_cli() {
    let p = Pair::breakout();
    // Laid out from nothing: both blocks written, each one sheet.
    let l = p.ok(&["layout"]);
    let blocks: Vec<&str> = l["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["block"].as_str().unwrap())
        .collect();
    assert_eq!(blocks, ["breakout", "sensor"]);
    assert!(
        l["blocks"]
            .as_array()
            .unwrap()
            .iter()
            .all(|b| b["written"] == true)
    );
    assert!(p.direct.join("board/blocks/breakout/layout.json").is_file());
    // Again: nothing changes.
    let again = p.ok(&["layout"]);
    assert!(
        again["blocks"]
            .as_array()
            .unwrap()
            .iter()
            .all(|b| b["written"] == false)
    );
    // A description names idioms and neighbours.
    let d = p.ok(&["describe", "--block", "breakout"]);
    let idioms: Vec<&str> = d["blocks"][0]["idioms"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["kind"].as_str().unwrap())
        .collect();
    assert!(
        idioms.contains(&"pull_up") && idioms.contains(&"decoupling"),
        "{idioms:?}"
    );
    // Renders, SVG and PNG.
    let r = p.ok(&["render", "--out", "breakout.svg"]);
    assert_eq!(
        (&r["block"], &r["binary"]["encoding"]),
        (&json!("breakout"), &json!("image/svg+xml"))
    );
    let svg = fs::read_to_string(p.daemon.join("board/breakout.svg")).unwrap();
    assert!(svg.starts_with("<svg") && svg.contains(">U2<"));
    assert_eq!(
        svg,
        fs::read_to_string(p.direct.join("board/breakout.svg")).unwrap()
    );
    p.ok(&[
        "render",
        "--block",
        "sensor",
        "--out",
        "sensor.png",
        "--scale",
        "6",
    ]);
    let png = fs::read(p.daemon.join("board/sensor.png")).unwrap();
    assert_eq!(&png[1..4], b"PNG");
    keep_for_looking(&p.daemon.join("board/breakout.svg"), "breakout.svg");
    p.ok(&["render", "--out", "breakout.png", "--fit", "--scale", "12"]);
    keep_for_looking(&p.daemon.join("board/breakout.png"), "breakout.png");
    keep_for_looking(&p.daemon.join("board/sensor.png"), "sensor.png");
    // The output job: a page per sheet, the same bytes both ways.
    let o = p.ok(&["output", "--out", "breakout.pdf"]);
    assert_eq!(o["binary"]["encoding"], json!("application/pdf"));
    let pages: Vec<&str> = o["pages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["block"].as_str().unwrap())
        .collect();
    assert_eq!(pages, ["breakout", "sensor"]);
    let pdf = fs::read(p.daemon.join("board/breakout.pdf")).unwrap();
    assert!(pdf.starts_with(b"%PDF-"));
    assert_eq!(pdf, fs::read(p.direct.join("board/breakout.pdf")).unwrap());
    keep_for_looking(&p.daemon.join("board/breakout.pdf"), "breakout.pdf");
    p.fails(
        &["output", "--layers", "some", "--out", "x.pdf"],
        "usage",
        2,
    );
    // Instructions: the pull-ups beside the connector, a net as labels.
    let placed = p.ok(&["place", "breakout", "beside R1 J1 right", "net SDA label"]);
    assert_eq!(placed["added"], json!(["i1", "i2"]));
    let list = p.ok(&["place", "breakout", "--list"]);
    assert_eq!(list["instructions"][0]["text"], json!("beside R1 J1 right"));
    // Round 1 (F1) saw R1 on J1's right but past the lint's reach reported
    // held; plan 2.G reported it not held while the engine, judging the
    // side alone, left it. Since plan 3.A the engine judges as the report
    // does: R1 is brought within the reach, and it holds.
    assert_eq!(list["instructions"][0]["holds"], json!(true), "{list}");
    assert_eq!(list["instructions"][0]["state"], "held", "{list}");
    assert!(list["instructions"][0]["why"].is_null(), "{list}");
    // Each instruction names what it speaks of by reference path (plan
    // 3.D: the window's Show frames them).
    assert_eq!(
        list["instructions"][0]["refs"],
        json!(["breakout/j1", "breakout/r1"]),
        "{list}"
    );
    assert_eq!(
        list["instructions"][1]["refs"],
        json!(["breakout/sda"]),
        "{list}"
    );
    // Every part crowded beside J1 (design 519): left of it they come
    // nearer but not within the reach, so it is pulled and says how far is
    // left; below it nothing comes nearer, so it is laid out without, moves
    // nothing, and is noted.
    let state = |side: &str| {
        let text = format!("beside C2 C3 R2 U2 J1 {side}");
        let dry = p.ok(&["place", "breakout", "--dry-run", &text]);
        let ins = dry["instructions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["text"] == text.as_str())
            .unwrap_or_else(|| panic!("{dry}"))
            .clone();
        (dry, ins)
    };
    let (_, pulled) = state("left");
    assert_eq!(pulled["state"], "pulled", "{pulled}");
    assert!(
        pulled["why"]
            .as_str()
            .unwrap()
            .contains("nearer than before it"),
        "{pulled}"
    );
    let (dry, short) = state("below");
    assert_eq!(short["state"], "not_held", "{short}");
    assert_eq!(short["unchanged"], true, "{short}");
    assert!(
        dry["notes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["code"] == "instruction_unresolved"),
        "{dry}"
    );
    // A region titled by its ID (plan 3.A): lasting, listed, held; a
    // second title for it conflicts; `region rename` reads as it.
    let titled = p.ok(&["place", "breakout", "region r1 title \"I2C header\""]);
    let id = titled["added"][0].as_str().unwrap().to_owned();
    let list = p.ok(&["place", "breakout", "--list"]);
    let ins = list["instructions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["id"] == id.as_str())
        .unwrap_or_else(|| panic!("{list}"));
    assert_eq!(ins["text"], "region r1 title \"I2C header\"", "{ins}");
    assert_eq!(ins["state"], "held", "{ins}");
    let e = p.fails(
        &["place", "breakout", "region rename r1 Header"],
        "instruction_conflict",
        1,
    );
    assert!(e["message"].as_str().unwrap().contains(&id), "{e}");
    p.ok(&["place", "breakout", &format!("release {id}")]);
    let renamed = p.ok(&["place", "breakout", "region rename r1 Header"]);
    let id = renamed["added"][0].as_str().unwrap().to_owned();
    let list = p.ok(&["place", "breakout", "--list"]);
    assert!(
        list["instructions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["id"] == id.as_str() && i["text"] == "region r1 title Header"),
        "{list}"
    );
    let d = p.ok(&["describe", "--block", "breakout"]);
    assert!(d.to_string().contains("\"title\":\"Header\""), "{d}");
    p.ok(&["place", "breakout", &format!("release {id}")]);
    // Repeating one changes nothing; a conflict is refused with fixes.
    assert_eq!(
        p.ok(&["place", "breakout", "net SDA label"])["added"],
        json!([])
    );
    let e = p.fails(
        &["place", "breakout", "edge R1 left"],
        "instruction_conflict",
        1,
    );
    assert_eq!(e["details"]["instructions"], json!(["i1", "i3"]));
    assert_eq!(
        e["details"]["fixes"][0],
        json!(["release R1", "edge R1 left"])
    );
    let e = p.fails(&["place", "breakout", "net SDA port"], "layout_rule", 1);
    assert!(
        e["details"]["fixes"].to_string().contains("net SDA label"),
        "{e}"
    );
    // A conflict inside one batch offers each instruction alone, never an
    // empty batch; a net's conflict names the net (round 1, F9).
    let e = p.fails(
        &[
            "place",
            "breakout",
            "--dry-run",
            "orient J1 90",
            "orient J1 180",
        ],
        "instruction_conflict",
        1,
    );
    assert_eq!(
        e["details"]["fixes"],
        json!([["orient J1 90"], ["orient J1 180"]]),
        "{e}"
    );
    let e = p.fails(
        &["place", "breakout", "net SDA wire"],
        "instruction_conflict",
        1,
    );
    assert!(
        e["message"].as_str().unwrap().contains("SDA's style"),
        "{e}"
    );
    // A net's instruction is released by its ID or its net (round 1, F9).
    assert_eq!(
        e["details"]["fixes"][0],
        json!(["release i2", "net SDA wire"]),
        "{e}"
    );
    assert!(
        !e["details"]["fixes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f.as_array().unwrap().is_empty()),
        "{e}"
    );
    let dry = p.ok(&["place", "breakout", "--dry-run", "release i2"]);
    assert_eq!(dry["released"], json!(["i2"]));
    let dry = p.ok(&["place", "breakout", "--dry-run", "release net:SDA"]);
    assert_eq!(dry["released"], json!(["i2"]));
    let dry = p.ok(&["place", "breakout", "--dry-run", "release SDA"]);
    assert_eq!(dry["released"], json!(["i2"]));
    // A refusal in a batch quotes the instruction (round 1, F12).
    let e = p.fails(
        &[
            "place",
            "breakout",
            "--dry-run",
            "align R1 R2 row",
            "beside R9 J1 right",
        ],
        "not_found",
        1,
    );
    assert_eq!(e["details"]["text"], json!("beside R9 J1 right"), "{e}");
    assert_eq!(e["details"]["index"], json!(1), "{e}");
    let e = p.fails(
        &[
            "place",
            "breakout",
            "--dry-run",
            "--move",
            "beside R9 J1 right",
        ],
        "not_found",
        1,
    );
    assert_eq!(e["details"]["text"], json!("beside R9 J1 right"), "{e}");
    p.fails(&["place", "breakout", "release i9"], "not_found", 1);
    p.fails(&["place", "breakout", "release net:SCL"], "not_found", 1);
    p.fails(&["place", "breakout", "beside R9 J1 right"], "not_found", 1);
    p.fails(
        &["place", "breakout", "beside R1 J1 sideways"],
        "invalid_param",
        1,
    );
    // Sending the fix works.
    p.ok(&["place", "breakout", "release R1", "edge R1 left"]);
    // A move is held; a dry run writes nothing.
    let before = fs::read(p.direct.join("board/blocks/breakout/layout.json")).unwrap();
    let dry = p.ok(&[
        "place",
        "breakout",
        "--dry-run",
        "--move",
        "beside C2 U2 below",
    ]);
    assert!(dry["description"]["blocks"][0]["sheets"].is_array());
    assert_eq!(
        fs::read(p.direct.join("board/blocks/breakout/layout.json")).unwrap(),
        before
    );
    p.ok(&["place", "breakout", "--move", "beside C2 U2 below"]);
    let laid: Value = serde_json::from_slice(
        &fs::read(p.direct.join("board/blocks/breakout/layout.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(laid["placed"]["c2"]["held"], json!(true));
    // A connectivity write keeps the layout current in the same change,
    // and undo takes both back.
    p.ok(&[
        "component",
        "add",
        "breakout",
        "--of",
        "c_100n",
        "--id",
        "c9",
    ]);
    let laid: Value = serde_json::from_slice(
        &fs::read(p.daemon.join("board/blocks/breakout/layout.json")).unwrap(),
    )
    .unwrap();
    assert!(laid["placed"]["c9"].is_object(), "{laid}");
    let (code, _) = p.run_in(&p.daemon, "board", &["undo"]);
    assert_eq!(code, 0);
    let laid: Value = serde_json::from_slice(
        &fs::read(p.daemon.join("board/blocks/breakout/layout.json")).unwrap(),
    )
    .unwrap();
    assert!(laid["placed"].get("c9").is_none());
    // In process there is no undo: delete it there, so both sides agree.
    let (code, _) = p.run_in(&p.direct, "board", &["component", "delete", "breakout/c9"]);
    assert_eq!(code, 0);
    // A layout file edited by hand is stale: laid out in memory, written
    // only by `layout`.
    let path = "board/blocks/sensor/layout.json";
    let mut l: Value = serde_json::from_slice(&fs::read(p.direct.join(path)).unwrap()).unwrap();
    l["text"] = json!({});
    p.write(path, &ryueda::canonical::to_string(&l));
    let d = p.ok(&["describe", "--block", "sensor"]);
    assert_eq!(d["blocks"][0]["stale"], json!(true));
    let c = p.ok(&["check"]);
    let codes: Vec<&str> = c["schematic"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["code"].as_str().unwrap())
        .collect();
    assert!(codes.contains(&"layout_stale"), "{codes:?}");
    assert!(
        codes
            .iter()
            .all(|c| *c == "layout_stale" || c.starts_with("sch_")),
        "{codes:?}"
    );
    let l = p.ok(&["layout", "--block", "sensor"]);
    assert_eq!(l["blocks"][0]["written"], json!(true));
    assert_eq!(
        p.ok(&["describe", "--block", "sensor"])["blocks"][0].get("stale"),
        None
    );
}

/// Plan 2.A's regions: describe gives each sheet's regions, `region
/// rename` makes a lasting named region, and two regions naming one part
/// are refused.
#[test]
fn regions_from_the_cli() {
    let p = Pair::breakout();
    p.ok(&["layout", "--relayout", "sensor"]);
    let d = p.ok(&["describe", "--block", "sensor"]);
    let regions = d["blocks"][0]["sheets"][0]["regions"]
        .as_array()
        .unwrap()
        .clone();
    assert!(!regions.is_empty(), "{d}");
    let id = regions[0]["id"].as_str().unwrap().to_owned();
    p.ok(&[
        "place",
        "sensor",
        &format!("region rename {id} \"Sensor core\""),
    ]);
    // Since plan 3.A a rename is the lasting title instruction, by ID.
    let list = p.ok(&["place", "sensor", "--list"]);
    assert!(
        list["instructions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["text"] == format!("region {id} title \"Sensor core\"").as_str()),
        "{list}"
    );
    let d = p.ok(&["describe", "--block", "sensor"]);
    assert!(
        d["blocks"][0]["sheets"][0]["regions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["id"] == id.as_str() && r["title"] == "Sensor core"),
        "{d}"
    );
    let refused = p.fails(
        &["place", "sensor", "region Other U1", "region Again U1"],
        "instruction_conflict",
        1,
    );
    assert!(
        refused["message"].as_str().unwrap().contains("two regions"),
        "{refused}"
    );
    let (code, _) = p.run_in(&p.daemon, "board", &["undo"]);
    assert_eq!(code, 0);
}

/// #1093: a one-sheet block laid out again whole keeps every hard rule, as
/// laid out again by its sheet does, so `place` still takes an instruction.
#[test]
fn a_block_laid_out_again_whole_keeps_its_stacks_labels() {
    let p = Pair::projects();
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/kicad");
    for top in [&p.direct, &p.daemon] {
        copy_tree(&data, &top.join("kicad"));
    }
    p.ok_in(
        "passives",
        &[
            "import",
            "kicad",
            "../kicad/symbols/Ryu_Test.kicad_sym",
            "../kicad/footprints/Ryu_Test.pretty",
            "--models",
            "../kicad/3dmodels",
        ],
    );
    // Warnings (an open pin) aren't the point: code and ok only.
    let go = |args: &[&str]| {
        let (code, v) = p.both_in("board", args);
        assert_eq!((code, &v["ok"]), (0, &json!(true)), "{args:?}: {v}");
        v["result"].clone()
    };
    for args in [
        &["rail", "add", "VIN", "--id", "vin", "--voltage", "5 V"][..],
        &["rail", "add", "GND", "--id", "gnd"],
        &["block", "create", "Divider", "--id", "div"],
        &["block", "edit", "div", "--add-port", "IN:in"],
        &["block", "edit", "div", "--add-port", "OUT:out"],
        &[
            "component",
            "add",
            "div",
            "--of",
            "lib/passives/libcomp/ryu_test_r",
            "--id",
            "r1",
            "--value",
            "4k7",
        ],
        &[
            "component",
            "add",
            "div",
            "--of",
            "lib/passives/libcomp/ryu_test_r_10k",
            "--id",
            "r2",
        ],
        &["connect", "div/r1/1", "port:IN"],
        &["connect", "div/r1/2", "port:OUT"],
        &["connect", "div/r2/1", "port:OUT"],
        &["connect", "div/r2/2", "rail:GND"],
        &["block", "create", "Top", "--id", "top"],
        &["net", "add", "top", "SENSE_A", "--id", "sense_a"],
        &["net", "add", "top", "SENSE_B", "--id", "sense_b"],
        &[
            "instance",
            "add",
            "top",
            "--of",
            "div",
            "--id",
            "a",
            "--port",
            "IN=rail:VIN",
            "--port",
            "OUT=SENSE_A",
            "--suffix",
            "_A",
        ],
        &[
            "instance",
            "add",
            "top",
            "--of",
            "div",
            "--id",
            "b",
            "--port",
            "IN=rail:VIN",
            "--port",
            "OUT=SENSE_B",
            "--suffix",
            "_B",
        ],
        &[
            "component",
            "add",
            "top",
            "--of",
            "lib/passives/libcomp/ryu_test_r",
            "--id",
            "r9",
            "--value",
            "100k",
            "--refdes",
            "R9",
        ],
        &["connect", "top/r9/1", "rail:VIN"],
        &["connect", "top/r9/2", "SENSE_A"],
        &[
            "component",
            "add",
            "top",
            "--of",
            "lib/passives/libcomp/ryu_test_r",
            "--id",
            "r8",
            "--value",
            "1k",
            "--refdes",
            "R8",
        ],
        &["connect", "top/r8/1", "SENSE_B"],
        &["design", "create", "Board", "--root", "top", "--id", "d"],
        &["layout"],
        &["place", "top", "beside R8 R9 below", "region Sensing R9 R8"],
    ] {
        go(args);
    }
    for whole in ["top", "top/s1", "top"] {
        go(&["layout", "--relayout", whole]);
        go(&["place", "top", "orient R8 90", "--dry-run"]);
        let c = go(&["check"]);
        assert!(!c.to_string().contains("\"connected\""), "{whole}: {c}");
    }
}

/// Plan 2.A's paper fit: a small block takes A4, drawn and paged so.
#[test]
fn each_sheet_is_drawn_and_paged_at_its_own_paper() {
    let p = Pair::breakout();
    p.ok(&["layout", "--relayout", "sensor"]);
    let d = p.ok(&["describe", "--block", "sensor"]);
    assert_eq!(d["blocks"][0]["sheets"][0]["paper"]["size"], "a4", "{d}");
    p.ok(&[
        "render",
        "--block",
        "sensor",
        "--no-paper",
        "--out",
        "s.svg",
    ]);
    let svg = fs::read_to_string(p.daemon.join("board/s.svg")).unwrap();
    // The A4 sheet's drawing area: 277 by 170 mm (the title band takes
    // 20 mm at its foot, plan 2.E).
    assert!(svg.contains("width=\"277\" height=\"170\""), "{svg}");
    // On its paper (plan 18.A): the whole A4 sheet.
    p.ok(&["render", "--block", "sensor", "--out", "s.svg"]);
    let svg = fs::read_to_string(p.daemon.join("board/s.svg")).unwrap();
    assert!(svg.contains("width=\"297\" height=\"210\""), "{svg}");
    p.ok(&["output", "--out", "s.pdf"]);
    let pdf = fs::read(p.daemon.join("board/s.pdf")).unwrap();
    let text = String::from_utf8_lossy(&pdf);
    assert!(text.contains("/MediaBox [0 0 841.8"), "an A4 page");
    // Its layers and its SemiBold designators and title (plan 2.E).
    assert!(text.contains("/OCProperties") && text.contains("+Inter-SemiBold"));
}

/// Parametric search over the project's libraries (design 347), in
/// process and through the daemon alike.
#[test]
fn parts_from_the_cli() {
    let p = Pair::with_resistor();
    for (name, value, params, mpn) in [
        (
            "R 4k7",
            "4k7",
            ["resistance=4.7 kOhm", "package=0402", "tolerance=1%"],
            "RC0402FR-074K7L",
        ),
        (
            "R 10k",
            "10k",
            ["resistance=10 kOhm", "package=0603", "tolerance=5%"],
            "RC0603JR-0710KL",
        ),
    ] {
        let mut args = vec![
            "libcomp",
            "create",
            name,
            "--symbol",
            "r",
            "--prefix",
            "R",
            "--value",
            value,
            "--footprint",
            "lib/passives/footprint/r_0402",
            "--mpn",
            mpn,
        ];
        for x in &params {
            args.push("--param");
            args.push(x);
        }
        p.ok(&args);
    }
    let keys = |v: &Value| -> Vec<String> {
        v["results"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["key"].as_str().unwrap().to_owned())
            .collect()
    };
    let found = p.ok(&["parts", "search", "resistor", "resistance=4700 Ohm"]);
    assert_eq!(
        keys(&found),
        ["lib/self/libcomp/r_4k7", "lib/self/libcomp/r_100k"]
    );
    assert_eq!(found["results"][0]["meets"], 1);
    assert_eq!(found["results"][1]["unknown"], json!(["resistance"]));
    assert_eq!(found["query"]["conditions"], json!(["resistance=4700 Ohm"]));
    // Tolerances compare as fractions; the part that doesn't say comes last.
    let found = p.ok(&["parts", "search", "resistor", "tolerance<=5%"]);
    assert_eq!(
        keys(&found),
        [
            "lib/self/libcomp/r_10k",
            "lib/self/libcomp/r_4k7",
            "lib/self/libcomp/r_100k"
        ]
    );
    assert!(keys(&p.ok(&["parts", "search", "capacitor"])).is_empty());
    assert_eq!(keys(&p.ok(&["parts", "search", "--limit", "1"])).len(), 1);
    // Like a library component, or a placed one.
    let like = p.ok(&["parts", "search", "--like", "r_4k7"]);
    assert_eq!(
        keys(&like),
        ["lib/self/libcomp/r_4k7", "lib/self/libcomp/r_100k"]
    );
    p.ok(&["block", "create", "Top", "--id", "top"]);
    p.ok(&["component", "add", "top", "--of", "r_4k7", "--id", "r1"]);
    assert_eq!(
        keys(&p.ok(&["parts", "search", "--like", "top/r1"])),
        keys(&like)
    );
    p.fails(&["parts", "search", "--in", "acme"], "invalid_param", 1);
    p.fails(&["parts", "search", "colour=red"], "invalid_param", 1);
    p.fails(
        &["parts", "search", "capacitance=lots"],
        "invalid_quantity",
        1,
    );
    p.fails(&["parts", "search", "valve"], "invalid_param", 1);
    p.fails(&["parts", "search", "--like", "nope"], "not_found", 1);
}

#[test]
fn parts_configure_from_the_cli() {
    let p = Pair::projects();
    let v = p.ok(&["parts", "configure"]);
    assert_eq!(v["config"], json!({}));
    let v = p.ok(&[
        "parts",
        "configure",
        "--assembly",
        "jlcpcb",
        "--build-quantity",
        "10",
        "--source",
        "library",
        "--source",
        "jlc",
        "--severity",
        "part_extended=error",
    ]);
    assert_eq!(
        v["config"],
        json!({"assembly": "jlcpcb", "build_quantity": 10,
               "sources": ["library", "jlc"], "severity": {"part_extended": "error"}})
    );
    assert!(p.direct.join("board/parts.json").is_file());
    let e = p.fails(
        &["parts", "configure", "--severity", "pin_conflict=off"],
        "invalid_param",
        1,
    );
    assert_eq!(e["details"]["param"], "severity/pin_conflict");
    p.fails(
        &["parts", "configure", "--build-quantity", "0"],
        "invalid_param",
        1,
    );
    p.fails(
        &["parts", "configure", "--source", "acme"],
        "invalid_param",
        1,
    );
    let v = p.ok(&[
        "parts",
        "configure",
        "--assembly",
        "none",
        "--build-quantity",
        "default",
        "--no-sources",
        "--severity",
        "part_extended=default",
    ]);
    assert_eq!(v["config"], json!({}));
    assert!(
        !p.direct.join("board/parts.json").exists(),
        "nothing set, no file"
    );
}

#[path = "support/fake_jlc.rs"]
mod fake_jlc;
#[path = "support/fake_kicad.rs"]
mod fake_kicad;

/// #1593: a part made in one call from an LCSC number, both ways: KiCad's
/// libraries synced from the fake site, a regulator's family symbol
/// redrawn, its footprint imported and its model fetched once; a
/// capacitor from the chip table; a pin table for a part KiCad lacks; one
/// change undone whole.
#[test]
fn a_part_is_made_in_one_call_from_the_cli() {
    let jlc = fake_jlc::start("2026-11-06T11:33:30+00:00", std::time::Duration::ZERO);
    let kicad = fake_kicad::start();
    let p = Pair::with_resistor_in(Pair::with_env(&[
        ("RYUEDA_JLC_URL", &jlc.base),
        ("RYUEDA_KICAD_URL", &kicad.base),
        ("RYUEDA_KICAD_SHA256", &kicad.sha256),
        ("RYUEDA_NOW", "1793964810"),
    ]));
    p.ok(&["parts", "sync", "jlc"]);
    // No KiCad yet: refused with the command that fixes it.
    let e = p.fails(
        &["libcomp", "create", "ldo", "--from", "lcsc:C5446"],
        "kicad_library_missing",
        1,
    );
    assert_eq!(e["details"]["command"], "ryueda parts sync kicad");
    let v = p.ok(&["parts", "sync", "kicad"]);
    assert_eq!(v["files"], 2, "{v}");
    let v = p.ok(&["parts", "sources"]);
    assert_eq!(v["libraries"][0]["state"], "synced", "{v}");
    assert_eq!(v["libraries"][0]["from"], "cache");
    // A dry run shows it all and writes nothing (the model is fetched
    // into the cache all the same).
    let v = p.ok(&[
        "libcomp",
        "create",
        "ldo",
        "--from",
        "lcsc:C5446",
        "--dry-run",
    ]);
    assert_eq!(v["dry_run"], true, "{v}");
    p.fails(&["libcomp", "show", "ldo"], "not_found", 1);
    // The regulator: KiCad's family symbol redrawn, its footprint, its model.
    let v = p.ok(&["libcomp", "create", "ldo", "--from", "lcsc:C5446"]);
    assert_eq!(v["made"]["symbol"]["from"], "kicad", "{v}");
    assert_eq!(v["made"]["symbol"]["how"], "family");
    assert_eq!(
        v["made"]["footprint"]["name"],
        "Package_TO_SOT_SMD:SOT-23-5"
    );
    assert_eq!(v["made"]["model"]["state"], "stored");
    assert_eq!(v["needs_review"][0]["reason"], "pins_from_family");
    assert_eq!(v["libcomp"]["mpn"], "TPS7A2033PDBVR");
    let model = "/kicad-packages3D/-/raw/9.0.9/Package_TO_SOT_SMD.3dshapes/SOT-23-5.step";
    assert_eq!(
        kicad.served.lock().unwrap().get(model),
        Some(&1),
        "fetched once, then kept"
    );
    let check = p.ok(&["lib", "check", "--symbol", "tps7a20xxpdbv"]);
    assert_eq!(check["symbols"][0]["findings"], json!([]), "{check}");
    // One change: one undo takes the symbol, footprint, model and
    // component away (the daemon keeps the log).
    let (_, h) = p.run_in(&p.daemon, "board", &["history"]);
    let change = h["result"]["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| {
            e["method"] == "libcomp.create" && e["files"].to_string().contains("tps7a20xxpdbv")
        })
        .unwrap()
        .clone();
    let files: Vec<String> = change["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["path"].as_str().unwrap().to_owned())
        .filter(|f| !f.ends_with(".gitattributes"))
        .collect();
    assert_eq!(files.len(), 4, "{files:?}");
    let (code, u) = p.run_in(&p.daemon, "board", &["undo"]);
    assert_eq!(code, 0, "{u}");
    let (code, _) = p.run_in(&p.daemon, "board", &["libcomp", "show", "ldo"]);
    assert_eq!(code, 1);
    let (code, _) = p.run_in(&p.daemon, "board", &["redo"]);
    assert_eq!(code, 0);
    // The capacitor: the chip footprint.
    let v = p.ok(&[
        "libcomp",
        "create",
        "100n",
        "--from",
        "lcsc:C1525",
        "--param",
        "capacitance=100 nF",
    ]);
    assert_eq!(
        v["made"]["footprint"]["name"], "Capacitor_SMD:C_0402_1005Metric",
        "{v}"
    );
    // An agent's pin table, for a part KiCad lacks.
    p.write(
        "board/pins.json",
        r#"[{"number":"1","name":"IN","type":"power_in"},{"number":"2","name":"GND","type":"power_in"},
            {"number":"3","name":"EN","type":"input"},{"number":"4","name":"NC","type":"no_connect"},
            {"number":"5","name":"OUT","type":"power_out"}]"#,
    );
    let v = p.ok(&[
        "libcomp",
        "create",
        "ldo b",
        "--from",
        "lcsc:C5446",
        "--mpn",
        "XYZ9000",
        "--pins",
        "pins.json",
        "--with",
        "symbol",
    ]);
    assert_eq!(v["made"]["symbol"]["from"], "pin_table", "{v}");
    // Without one, what to do is named.
    let e = p.fails(
        &[
            "libcomp",
            "create",
            "x",
            "--from",
            "lcsc:C5446",
            "--mpn",
            "XYZ9000",
            "--with",
            "symbol",
        ],
        "invalid_param",
        1,
    );
    assert_eq!(e["details"]["needs_review"][0]["reason"], "no_pin_source");
}

/// A cancel while the model downloads cancels the whole `libcomp create`:
/// the answer is `cancelled` and nothing is written, not a part with its
/// model left out as unreachable.
#[test]
fn a_cancel_during_the_model_fetch_writes_nothing() {
    let jlc = fake_jlc::start("2026-11-06T11:33:30+00:00", std::time::Duration::ZERO);
    let kicad = fake_kicad::start_slow(std::time::Duration::from_millis(1500));
    let p = Pair::with_resistor_in(Pair::with_env(&[
        ("RYUEDA_JLC_URL", &jlc.base),
        ("RYUEDA_KICAD_URL", &kicad.base),
        ("RYUEDA_KICAD_SHA256", &kicad.sha256),
        ("RYUEDA_NOW", "1793964810"),
    ]));
    for sync in [["parts", "sync", "jlc"], ["parts", "sync", "kicad"]] {
        let (code, v) = p.run_in(&p.daemon, "board", &sync);
        assert_eq!(code, 0, "{v}");
    }
    let (_, before) = p.run_in(&p.daemon, "board", &["history"]);
    // Started without waiting: assert_cmd's commands only run to the end.
    #[allow(deprecated)]
    let mut running = std::process::Command::new(assert_cmd::cargo::cargo_bin("ryueda"));
    running.env("GIT_CEILING_DIRECTORIES", std::env::temp_dir());
    for (k, v) in &p.env {
        running.env(k, v);
    }
    running
        .current_dir(p.daemon.join("board"))
        .args([
            "libcomp",
            "create",
            "ldo",
            "--from",
            "lcsc:C5446",
            "--token",
            "make1",
        ])
        .env("RYUEDA_RUNTIME_DIR", &p.run)
        .env("RYUEDA_IDLE_TIMEOUT", "60")
        .env("RYUEDA_CONFIG_DIR", p.run.with_file_name("config"))
        .env("RYUEDA_CACHE_DIR", p.run.with_file_name("cache"))
        .env("RYUEDA_ID_SEED", "cli")
        .env_remove("RYUEDA_NO_DAEMON")
        .env_remove("RYUEDA_PARTICIPANT");
    let running = running
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    // Asked until the daemon has the request; the model answers only
    // after a second and a half.
    let start = std::time::Instant::now();
    loop {
        std::thread::sleep(std::time::Duration::from_millis(100));
        let (code, v) = p.run_in(&p.daemon, "board", &["cancel", "make1"]);
        if code == 0 && v["result"]["cancelled"] == true {
            break;
        }
        assert!(start.elapsed().as_millis() < 1400, "never cancelled: {v}");
    }
    let (code, v) = parse(running.wait_with_output().unwrap(), &p.daemon);
    assert_eq!(
        (code, v["error"]["code"].as_str()),
        (4, Some("cancelled")),
        "{v}"
    );
    let model = "/kicad-packages3D/-/raw/9.0.9/Package_TO_SOT_SMD.3dshapes/SOT-23-5.step";
    assert_eq!(
        kicad.served.lock().unwrap().get(model),
        Some(&1),
        "fetching"
    );
    let (code, _) = p.run_in(&p.daemon, "board", &["libcomp", "show", "ldo"]);
    assert_eq!(code, 1, "no component written");
    let (_, after) = p.run_in(&p.daemon, "board", &["history"]);
    assert_eq!(after["result"], before["result"], "no change logged");
}

#[test]
fn the_jlc_catalogue_from_the_cli() {
    let site = fake_jlc::start("2026-11-06T11:33:30+00:00", std::time::Duration::ZERO);
    let p = Pair::with_resistor_in(Pair::with_env(&[
        ("RYUEDA_JLC_URL", &site.base),
        ("RYUEDA_NOW", "1793964810"),
    ]));
    let v = p.ok(&["parts", "sources"]);
    assert_eq!(v["sources"][1]["state"], "missing");
    let v = p.ok(&["parts", "search", "capacitor", "--in", "jlc"]);
    assert_eq!(v["warnings"][0]["reason"], "missing");
    p.fails(&["parts", "show", "lcsc:C1525"], "parts_not_found", 1);
    let v = p.ok(&["parts", "sync", "jlc"]);
    assert_eq!(
        (v["parts"].as_u64(), v["files"].as_u64()),
        (Some(5), Some(5))
    );
    assert_eq!(v["fetched_at"], 1_793_964_810u64);
    let v = p.ok(&[
        "parts",
        "search",
        "capacitor",
        "capacitance=100nF",
        "--in",
        "jlc",
        "--basic",
        "--stock",
        "1000",
    ]);
    assert_eq!(v["results"][0]["key"], "C1525");
    assert!(v["warnings"].as_array().unwrap().is_empty());
    let v = p.ok(&["parts", "show", "lcsc:C1525"]);
    assert_eq!(v["records"][0]["stock"], 1_200_000);
    p.fails(&["parts", "show", "lcsc:C9"], "parts_not_found", 1);
    // A component from the record: identifiers only, its parameters typed.
    p.ok(&[
        "libcomp",
        "create",
        "C 1u",
        "--symbol",
        "r",
        "--prefix",
        "C",
        "--footprint",
        "lib/passives/footprint/r_0402",
        "--category",
        "capacitor",
        "--param",
        "package=0402",
    ]);
    let v = p.ok(&[
        "libcomp",
        "create",
        "100n",
        "--from",
        "lcsc:C1525",
        "--with",
        "none",
        "--param",
        "capacitance=100 nF",
    ]);
    assert_eq!(v["libcomp"]["mpn"], "CL05B104KO5NNNC");
    assert_eq!(v["libcomp"]["parameters"], json!({"capacitance": "100 nF"}));
    let v = p.ok(&["libcomp", "edit", "100n", "--from", "lcsc:C1525"]);
    assert_eq!(v["changed"], json!([]));
    // Supply: two of C52923 (40 in stock, Extended), for 100 boards.
    let v = p.ok(&[
        "libcomp",
        "create",
        "placed",
        "--id",
        "placed",
        "--from",
        "lcsc:C52923",
        "--with",
        "none",
        "--param",
        "capacitance=1 uF",
    ]);
    assert_eq!(
        v["chose"]["symbol"]["reference"], "lib/self/symbol/r",
        "{v}"
    );
    p.ok(&["block", "create", "Top", "--id", "top"]);
    for i in 0..2 {
        p.ok(&[
            "component",
            "add",
            "top",
            "--of",
            "placed",
            "--id",
            &format!("c{i}"),
        ]);
    }
    p.ok(&[
        "design", "create", "Board", "--root", "top", "--id", "board",
    ]);
    p.ok(&[
        "parts",
        "configure",
        "--assembly",
        "jlcpcb",
        "--build-quantity",
        "100",
    ]);
    let (_, v) = p.both_in("board", &["check"]);
    let report = if v["ok"] == true {
        &v["result"]
    } else {
        &v["error"]["details"]["report"]
    };
    let codes: Vec<&str> = report["supply"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["code"].as_str().unwrap())
        .collect();
    assert_eq!(codes, ["part_extended", "part_out_of_stock"], "{report}");
    assert_eq!(report["supply"][1]["details"]["needed"], 200);
    let v = p.ok(&["parts", "refresh"]);
    assert_eq!(v["fresh"][0]["source"], "jlc");
    let v = p.ok(&["parts", "refresh", "--force"]);
    assert_eq!(v["synced"][0]["source"], "jlc");
}

#[test]
fn a_sync_is_cancelled_by_its_token_and_keeps_the_old_catalogue() {
    let fast = fake_jlc::start("2026-11-06T11:33:30+00:00", std::time::Duration::ZERO);
    let slow = fake_jlc::start(
        "2026-11-07T00:00:00+00:00",
        std::time::Duration::from_millis(800),
    );
    let p = Pair::projects_in(Pair::with_env(&[("RYUEDA_JLC_URL", &slow.base)]));
    // The catalogue there first, in process from the fast site.
    let mut first = p.command_in(&p.direct, "board", &["parts", "sync", "jlc"]);
    first.env("RYUEDA_JLC_URL", &fast.base);
    assert_eq!(parse(first.output().unwrap(), &p.direct).0, 0);
    let (_, before) = p.run_in(&p.daemon, "board", &["parts", "sources"]);
    assert_eq!(
        before["result"]["sources"][1]["created"],
        "2026-11-06T11:33:30+00:00"
    );
    // Started without waiting: assert_cmd's commands only run to the end.
    #[allow(deprecated)]
    let mut running = std::process::Command::new(assert_cmd::cargo::cargo_bin("ryueda"));
    // No repository above the test's folder is found (#1004).
    running.env("GIT_CEILING_DIRECTORIES", std::env::temp_dir());
    running
        .current_dir(p.daemon.join("board"))
        .args(["parts", "sync", "jlc", "--token", "sync1", "--progress"])
        .env("RYUEDA_RUNTIME_DIR", &p.run)
        .env("RYUEDA_IDLE_TIMEOUT", "60")
        .env("RYUEDA_CONFIG_DIR", p.run.with_file_name("config"))
        .env("RYUEDA_CACHE_DIR", p.run.with_file_name("cache"))
        .env("RYUEDA_ID_SEED", "cli")
        .env("RYUEDA_JLC_URL", &slow.base)
        .env_remove("RYUEDA_NO_DAEMON")
        .env_remove("RYUEDA_PARTICIPANT");
    let running = running
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    // Once the manifest is in (so progress has begun), asked again until
    // the daemon has the request: the whole sync takes five files' waits.
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let start = std::time::Instant::now();
    let v = loop {
        std::thread::sleep(std::time::Duration::from_millis(200));
        let (code, v) = p.run_in(&p.daemon, "board", &["cancel", "sync1"]);
        if code == 0 && v["result"]["cancelled"] == true {
            break v;
        }
        assert!(start.elapsed().as_secs() < 3, "never cancelled: {v}");
    };
    assert_eq!(v["result"]["token"], "sync1");
    let out = running.wait_with_output().unwrap();
    let (code, v) = parse(out.clone(), &p.daemon);
    assert_eq!(
        (code, v["error"]["code"].as_str()),
        (4, Some("cancelled")),
        "{v}"
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("fetch: "), "progress on stderr: {stderr}");
    let (_, after) = p.run_in(&p.daemon, "board", &["parts", "sources"]);
    assert_eq!(
        after["result"]["sources"][1]["created"],
        "2026-11-06T11:33:30+00:00"
    );
    // In process there is nothing to cancel.
    let (_, v) = p.run_in(&p.direct, "board", &["cancel", "sync1"]);
    assert_eq!(v["error"]["code"], "no_live_session");
}

/// `parts login` keeps keys owner-only beside the preferences, from
/// stdin, and `parts logout` forgets them; neither says what they are.
#[test]
fn parts_login_keeps_keys_out_of_sight() {
    let p = Pair::projects();
    let mut cmd = p.command_in(&p.direct, "board", &["parts", "login", "digikey"]);
    cmd.write_stdin("my-id\nmy-very-secret\n");
    let (code, v) = parse(cmd.output().unwrap(), &p.direct);
    assert_eq!(code, 0, "{v}");
    assert!(!v.to_string().contains("my-very-secret"));
    let file = p.run.with_file_name("config").join("parts-digikey.keys");
    assert!(file.is_file());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    let v = p.ok(&["parts", "sources"]);
    let dk = v["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == "digikey")
        .unwrap()
        .clone();
    assert_eq!(dk["keys"], "file");
    let mut cmd = p.command_in(&p.direct, "board", &["parts", "login", "digikey"]);
    cmd.write_stdin("only-one\n");
    let (code, v) = parse(cmd.output().unwrap(), &p.direct);
    assert_eq!(
        (code, v["error"]["code"].as_str()),
        (1, Some("invalid_param"))
    );
    let (code, v) = p.run_in(&p.direct, "board", &["parts", "logout", "digikey"]);
    assert_eq!((code, &v["result"]["removed"]), (0, &json!(true)));
    assert!(!file.exists());
}

#[path = "support/fake_digikey.rs"]
mod fake_digikey;

/// DigiKey through a fake of its API (our own answers), with keys from the
/// environment: not configured, then searched, shown, kept, written into
/// the library as identifiers, and refused at its rate limit. In process
/// and through the daemon alike; nothing here is a key anyone has.
#[test]
fn digikey_from_the_cli() {
    use ryueda_parts::digikey::testing::{CLIENT_ID, CLIENT_SECRET};
    let site = fake_digikey::start();
    let bare = Pair::with_resistor_in(Pair::with_env(&[
        ("RYUEDA_DIGIKEY_URL", &site.base),
        ("RYUEDA_NOW", "1793964810"),
    ]));
    let v = bare.ok(&["parts", "sources"]);
    let dk = v["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == "digikey")
        .unwrap()
        .clone();
    assert_eq!(dk["state"], "not_configured");
    assert!(
        dk["how"]
            .as_str()
            .unwrap()
            .contains("ryueda parts login digikey")
    );
    let v = bare.ok(&["parts", "search", "capacitor", "--in", "digikey"]);
    assert_eq!(v["warnings"][0]["details"]["reason"], "not_configured");

    let p = Pair::with_resistor_in(Pair::with_env(&[
        ("RYUEDA_DIGIKEY_URL", &site.base),
        ("RYUEDA_NOW", "1793964810"),
        ("RYUEDA_DIGIKEY_CLIENT_ID", CLIENT_ID),
        ("RYUEDA_DIGIKEY_CLIENT_SECRET", CLIENT_SECRET),
    ]));
    let v = p.ok(&["parts", "sources"]);
    let dk = v["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == "digikey")
        .unwrap()
        .clone();
    assert_eq!(
        (dk["state"].as_str(), dk["keys"].as_str()),
        (Some("configured"), Some("environment"))
    );
    assert!(!v.to_string().contains(CLIENT_SECRET));
    let v = p.ok(&[
        "parts",
        "search",
        "capacitor",
        "capacitance=100nF",
        "--in",
        "digikey",
    ]);
    assert_eq!(v["results"][0]["key"], "1276-1001-1-ND");
    assert_eq!(v["results"][0]["attribution"], "Data from DigiKey");
    let v = p.ok(&["parts", "show", "digikey:296-1234-1-ND"]);
    assert_eq!(v["records"][0]["lifecycle"], "not_recommended");
    assert_eq!(v["records"][0]["fetched_at"], 1_793_964_810u64);
    p.fails(
        &["parts", "show", "digikey:nothing-ND"],
        "parts_not_found",
        1,
    );
    // Kept: offline still shows it.
    let v = p.ok(&["parts", "show", "digikey:296-1234-1-ND", "--offline"]);
    assert_eq!(v["records"][0]["mpn"], "TPS7A2033PDBVR");
    // A component from the record: identifiers only.
    p.ok(&["parts", "show", "digikey:1276-1001-1-ND"]);
    let v = p.ok(&[
        "libcomp",
        "create",
        "100n dk",
        "--from",
        "digikey:1276-1001-1-ND",
        "--with",
        "none",
        "--symbol",
        "r",
        "--prefix",
        "C",
        "--footprint",
        "lib/passives/footprint/r_0402",
        "--param",
        "capacitance=100 nF",
    ]);
    assert_eq!(v["libcomp"]["mpn"], "CL05B104KO5NNNC");
    assert_eq!(
        v["libcomp"]["offers"],
        json!([{"supplier": "DigiKey", "sku": "1276-1001-1-ND"}])
    );
    assert_eq!(v["libcomp"]["parameters"], json!({"capacitance": "100 nF"}));
    assert_eq!(v["from"]["attribution"], "Data from DigiKey");
    // DigiKey says to wait: refused, saying when.
    site.limited
        .store(true, std::sync::atomic::Ordering::Relaxed);
    let e = p.fails(
        &["parts", "show", "digikey:296-1234-1-ND", "--refresh"],
        "parts_not_found",
        1,
    );
    assert_eq!(e["details"]["warnings"][0]["code"], "parts_rate_limited");
    assert_eq!(e["details"]["warnings"][0]["details"]["retry_after_s"], 30);
}

/// `place --dry-run --render FILE --sheet S` and `layout --relayout B
/// --dry-run --render FILE --sheet S` draw that sheet alone; an unknown
/// sheet is not_found. Both ways (`Pair` runs every command in process
/// and through the daemon).
#[test]
fn a_dry_run_renders_one_sheet() {
    let p = Pair::breakout();
    p.ok(&["layout"]);
    let v = p.ok(&[
        "place",
        "breakout",
        "--dry-run",
        "--render",
        "one.svg",
        "--sheet",
        "s1",
    ]);
    assert_eq!(v["format"], json!("svg"));
    for top in [&p.direct, &p.daemon] {
        let svg = fs::read_to_string(top.join("board/one.svg")).unwrap();
        assert_eq!(svg.matches("<g id=\"sheet-").count(), 1, "{svg:.400}");
    }
    p.fails(
        &[
            "place",
            "breakout",
            "--dry-run",
            "--render",
            "one.svg",
            "--sheet",
            "nope",
        ],
        "not_found",
        1,
    );
    let v = p.ok(&[
        "layout",
        "--relayout",
        "breakout",
        "--dry-run",
        "--render",
        "two.svg",
        "--sheet",
        "s1",
    ]);
    assert_eq!(v["format"], json!("svg"));
}

/// `place "edge R1 left"` then `place "release R1"` puts R1 back where it
/// stood, and the layout file forgets what it remembered for it.
#[test]
fn release_restores_the_drawing() {
    let p = Pair::breakout();
    p.ok(&["layout"]);
    let read = || -> Value {
        serde_json::from_slice(
            &fs::read(p.direct.join("board/blocks/breakout/layout.json")).unwrap(),
        )
        .unwrap()
    };
    let before = read();
    p.ok(&["place", "breakout", "edge R1 left"]);
    let moved = read();
    let id = moved["instructions"]
        .as_object()
        .unwrap()
        .iter()
        .find(|(_, i)| i["op"] == json!("edge"))
        .map(|(k, _)| k.clone())
        .unwrap();
    assert!(moved["before"][&id]["r1"].is_object(), "{moved:#}");
    assert_ne!(moved["placed"]["r1"], before["placed"]["r1"]);
    p.ok(&["place", "breakout", "release R1"]);
    let after = read();
    assert_eq!(after["placed"]["r1"]["at"], before["placed"]["r1"]["at"]);
    assert!(after.get("before").is_none_or(|b| b.get(&id).is_none()));
}

/// An instruction that doesn't hold says what stood where it wanted its
/// part: a designator, or that the sheet had no room there (plan 2.B
/// Task 18). Both ways.
#[test]
fn a_blocked_instruction_says_what_blocks_it() {
    let p = Pair::breakout();
    p.ok(&["layout"]);
    // J1 asked right of U2: something stands there.
    let v = p.ok(&["place", "breakout", "--dry-run", "beside J1 U2 right"]);
    let ins = &v["instructions"][0];
    assert_eq!(ins["holds"], json!(false), "{ins}");
    let why = ins["why"].as_str().unwrap();
    assert!(
        why.contains("where it would go") || why.contains("no free place"),
        "{why}"
    );
}

/// `text` reads in the agent's terms, holds, and the listing writes it
/// back the same; a field or side it doesn't know is invalid_param.
#[test]
fn text_from_the_cli() {
    let p = Pair::breakout();
    p.ok(&["layout"]);
    p.ok(&[
        "place",
        "breakout",
        "text R1 refdes left",
        "text R2 both below",
    ]);
    let list = p.ok(&["place", "breakout", "--list"]);
    let texts: Vec<&str> = list["instructions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["text"].as_str().unwrap())
        .collect();
    assert!(texts.contains(&"text R1 refdes left"), "{list:#}");
    assert!(texts.contains(&"text R2 both below"), "{list:#}");
    for i in list["instructions"].as_array().unwrap() {
        if i["text"].as_str().unwrap().starts_with("text ") {
            assert_eq!(i["holds"], json!(true), "{i:#}");
        }
    }
    p.fails(
        &["place", "breakout", "text R1 colour left"],
        "invalid_param",
        1,
    );
    p.fails(&["place", "breakout", "text R1 refdes"], "invalid_param", 1);
}

/// Tags on a component, a net and a rail: added, removed, refused when
/// badly formed, each one logged change.
#[test]
fn objects_take_tags() {
    let p = Pair::with_placed_resistor();
    let block = "top";
    let t = p.ok(&[
        "tag", "R1", "--block", block, "--add", "dnp", "--add", "critical",
    ]);
    assert_eq!(t["tags"], json!(["critical", "dnp"]), "{t}");
    let t = p.ok(&["tag", "R1", "--block", block, "--remove", "critical"]);
    assert_eq!(t["tags"], json!(["dnp"]));
    assert_eq!(
        p.ok(&["tag", "SDA", "--block", block, "--add", "hv"])["tags"],
        json!(["hv"])
    );
    p.ok(&["rail", "add", "VBUS", "--voltage", "5 V"]);
    assert_eq!(
        p.ok(&["tag", "rail:VBUS", "--add", "hv"])["tags"],
        json!(["hv"])
    );
    p.fails(
        &["tag", "R1", "--block", block, "--add", "High Voltage"],
        "invalid_param",
        1,
    );
    p.fails(&["tag", "R1", "--add", "hv"], "invalid_param", 1);
    // Each one logged change: undo (the daemon's) takes the rail's back.
    let (code, u) = p.run_in(&p.daemon, "board", &["undo"]);
    assert_eq!(code, 0, "{u}");
    let rails: Vec<String> = fs::read_dir(p.daemon.join("board/rails"))
        .unwrap()
        .map(|e| fs::read_to_string(e.unwrap().path()).unwrap())
        .collect();
    assert!(
        rails
            .iter()
            .any(|r| r.contains("VBUS") && !r.contains("tags")),
        "{rails:?}"
    );
}

/// The style revision moves when a style file does, and project edit names
/// an organisation's style.
#[test]
fn the_style_revision_follows_style_files() {
    let p = Pair::with_resistor();
    // A library project named for a style must hold one.
    p.fails(
        &["project", "edit", "--style-from", "passives"],
        "style_invalid",
        1,
    );
    p.write(
        "passives/style.json",
        "{\"kind\": \"ryueda.style\", \"format\": 1}\n",
    );
    let before = p.ok(&["info"])["revision"].clone();
    let e = p.ok(&["project", "edit", "--style-from", "passives"]);
    assert_eq!(e["schematic"]["style_from"], "passives", "{e}");
    p.fails(
        &["project", "edit", "--style-from", "nowhere"],
        "invalid_param",
        1,
    );
    assert_ne!(e["revision"], before);
    let e = p.ok(&["project", "edit", "--style-from", ""]);
    assert!(e["schematic"].get("style_from").is_none(), "{e}");
}

/// The style whole, and one object's properties with where each came
/// from.
#[test]
fn a_style_is_read_and_explained() {
    let p = Pair::with_placed_resistor();
    let block = "top";
    let s = p.ok(&["style"]);
    assert_eq!(s["builtin"]["palette"]["wire"]["light"], "#1f5fbf", "{s}");
    assert_eq!(s["project"], json!({}));
    p.ok(&["tag", "R1", "--block", block, "--add", "hv"]);
    let e = p.ok(&["style", "explain", "R1", "--block", block]);
    assert_eq!(e["object"]["kind"], "component");
    let colour = &e["properties"]["colour"];
    assert_eq!(colour["value"], "hv", "{e}");
    assert_eq!(colour["light"], "#c0261c");
    assert_eq!(colour["from"]["layer"], "built_in");
    assert_eq!(colour["from"]["select"]["tag"], "hv");
    assert_eq!(e["properties"]["fill"]["from"]["role"], "body");
    p.fails(
        &["style", "explain", "nope", "--block", block],
        "not_found",
        1,
    );
}

/// Style writes: an override by the agent's vocabulary, a rule by a
/// selector, a palette entry; a text size lays its block out again; a
/// colour moves no layout; undo takes each back; locks refuse.
#[test]
fn the_style_is_written_by_commands() {
    let p = Pair::with_placed_resistor();
    let block = "top";
    p.ok(&["layout"]);
    let layout = |top: &Path| fs::read_to_string(top.join("board/blocks/top/layout.json")).unwrap();
    let before = layout(&p.direct);
    p.ok(&["style", "set", "R1", "colour=hv", "--block", block]);
    assert_eq!(layout(&p.direct), before, "a colour moves no layout");
    let s = p.ok(&["style"]);
    let id = s["project"]["overrides"]
        .as_object()
        .unwrap()
        .keys()
        .next()
        .unwrap()
        .clone();
    assert!(id.starts_with(&format!("component/{block}/")), "{s}");
    let svg = || {
        p.ok(&["render", "--block", block, "--out", "look.svg"]);
        fs::read_to_string(p.direct.join("board/look.svg")).unwrap()
    };
    assert!(!svg().contains("font-size=\"1.778\""));
    p.ok(&["style", "set", "R1", "text_size=large", "--block", block]);
    // The engine reads it: R1's text is drawn large, and stays where it
    // stood while it still fits there.
    assert!(svg().contains("font-size=\"1.778\""), "a larger text");
    // Its place and its text's place hold; the region's frame, which
    // wraps its parts' text, may grow round the larger text.
    let places = |text: &str| {
        let v: serde_json::Value = serde_json::from_str(text).unwrap();
        (v["placed"].clone(), v["text"].clone())
    };
    assert_eq!(
        places(&layout(&p.direct)),
        places(&before),
        "text that still fits stays"
    );
    p.ok(&["style", "set", "tag=dnp", "dash=true"]);
    assert_eq!(
        p.ok(&["style"])["project"]["rules"][0]["select"]["tag"],
        "dnp"
    );
    p.ok(&["style", "rule", "add", "kind=net", "line_weight=heavy"]);
    p.ok(&["style", "rule", "remove", "1"]);
    p.ok(&["style", "palette", "set", "brand", "#0055aa/#66aaff"]);
    p.ok(&["style", "set", "R1", "fill=brand", "--block", block]);
    p.fails(
        &["style", "set", "R1", "colour=#ff0000", "--block", block],
        "invalid_param",
        1,
    );
    p.fails(
        &["style", "set", "R1", "fill=nowhere", "--block", block],
        "style_invalid",
        1,
    );
    p.ok(&["style", "unset", "R1", "text_size", "--block", block]);
    assert!(!svg().contains("font-size=\"1.778\""), "the text goes back");
    assert_eq!(layout(&p.direct), before);
    let style = |top: &Path| fs::read_to_string(top.join("board/style.json")).unwrap();
    assert!(!style(&p.daemon).contains("text_size"));
    let (code, u) = p.run_in(&p.daemon, "board", &["undo"]);
    assert_eq!(code, 0, "{u}");
    assert!(style(&p.daemon).contains("text_size"), "undo puts it back");
}

#[test]
fn an_organisations_locks_refuse_a_projects_writes() {
    let p = Pair::with_placed_resistor();
    p.write(
        "passives/style.json",
        r#"{"kind": "ryueda.style", "format": 1, "locks": ["colour", "palette.wire", "lint.severity.sch_jog"],
            "lint": {"severity": {"sch_jog": "error"}}}"#,
    );
    p.ok(&["project", "edit", "--style-from", "passives"]);
    let block = "top";
    let e = p.fails(
        &["style", "set", "R1", "colour=hv", "--block", block],
        "style_locked",
        1,
    );
    assert_eq!(e["details"]["lock"], "colour", "{e}");
    p.fails(
        &["style", "palette", "set", "wire", "#000000/#ffffff"],
        "style_locked",
        1,
    );
    p.ok(&["style", "set", "R1", "dash=true", "--block", block]);
    // The organisation's lint raises sch_jog, and lint configure can't
    // lower it.
    let l = p.ok(&["lint"]);
    assert_eq!(l["prefs"]["severity"]["sch_jog"], "error", "{l}");
    assert!(l["own"]["severity"].get("sch_jog").is_none());
    let e = p.fails(
        &["lint", "configure", "--severity", "sch_jog=warning"],
        "style_locked",
        1,
    );
    assert_eq!(e["details"]["lock"], "lint.severity.sch_jog");
    // Its standards judge the project's library once it pins them.
    p.write(
        "passives/style.json",
        r#"{"kind": "ryueda.style", "format": 1, "standards": true}"#,
    );
    p.write(
        "passives/library/standards.json",
        r#"{"kind": "ryueda.standards", "format": 1, "shapes": "iec"}"#,
    );
    let s = p.ok(&["standards"]);
    assert_eq!(
        (&s["from"], &s["standards"]["shapes"]),
        (&json!("passives"), &json!("iec")),
        "{s}"
    );
}

/// A render in either theme, through the project's style.
#[test]
fn renders_take_a_theme_and_the_style() {
    let p = Pair::with_placed_resistor();
    let block = "top";
    p.ok(&["layout"]);
    p.ok(&["tag", "R1", "--block", block, "--add", "hv"]);
    let svg = |theme: &str| {
        let out = format!("{theme}.svg");
        let a = p.ok(&["render", "--block", block, "--theme", theme, "--out", &out]);
        assert_eq!(a["theme"], theme);
        fs::read_to_string(p.direct.join("board").join(&out)).unwrap()
    };
    let light = svg("light");
    let dark = svg("dark");
    assert!(
        light.contains("fill=\"#ffffff\"") && light.contains("#c0261c"),
        "paper, and R1 in hv red"
    );
    assert!(dark.contains("fill=\"#1d2025\"") && dark.contains("#ff6a5c"));
    assert!(
        light.contains("font-weight=\"600\""),
        "the designator in SemiBold"
    );
    p.ok(&[
        "render", "--block", block, "--theme", "dark", "--format", "png", "--out", "dark.png",
    ]);
    assert!(
        fs::read(p.direct.join("board/dark.png"))
            .unwrap()
            .starts_with(b"\x89PNG")
    );
    p.fails(
        &[
            "render", "--block", block, "--theme", "sepia", "--out", "x.svg",
        ],
        "usage",
        2,
    );
}

/// The look's lint: a pale wire and an override of nothing are found by
/// check (warnings) and style; raised to an error, check fails.
#[test]
fn the_look_is_linted() {
    let p = Pair::with_placed_resistor();
    p.ok(&["style", "palette", "set", "wire", "#f0f0f0/#202326"]);
    p.ok(&["style", "set", "R1", "dash=true", "--block", "top"]);
    p.ok(&["component", "delete", "top/r1"]);
    let s = p.ok(&["style"]);
    let codes: Vec<&str> = s["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["code"].as_str().unwrap())
        .collect();
    assert!(
        codes.contains(&"sch_contrast") && codes.contains(&"sch_override_unused"),
        "{s}"
    );
    let c = p.ok(&["check"]);
    assert!(!c["style"].as_array().unwrap().is_empty(), "{c}");
    p.ok(&["lint", "configure", "--severity", "sch_contrast=error"]);
    p.fails(&["check"], "check_failed", 1);
    assert!(
        p.ok(&["lint"])["rules"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["code"] == "sch_override_unused")
    );
}

/// The diff roles cascade and lint like any other (plan 4.B): a pale
/// `diff_added` is found by the look's lint.
#[test]
fn the_diff_roles_are_linted() {
    let p = Pair::with_placed_resistor();
    assert_eq!(
        p.ok(&["style"])["builtin"]["palette"]["diff_changed"]["light"],
        "#5f3c00"
    );
    p.ok(&["style", "palette", "set", "diff_added", "#f0f0f0/#202326"]);
    let s = p.ok(&["style"]);
    assert!(
        s["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["code"] == "sch_contrast" && f.to_string().contains("diff_added")),
        "{s}"
    );
}

#[test]
fn annotate_from_the_cli() {
    let p = Pair::breakout();
    // Every designator is numbered: nothing to do by default.
    let a = p.ok(&["annotate", "--dry-run"]);
    assert_eq!(a["changes"], json!([]), "{a}");
    let rev = a["revision"].as_str().unwrap().to_owned();
    // A placeholder is numbered, and ERC says why it has none till then.
    p.ok(&["component", "edit", "sensor/c1", "--refdes", "C?"]);
    let e = p.ok(&["erc"]);
    assert_eq!(
        e["designs"][0]["findings"][0]["code"], "refdes_missing",
        "{e}"
    );
    // The edit moved the revision annotate is guarded by.
    let stale = p.fails(&["annotate", "--expect", &rev], "conflict", 1);
    assert_eq!(stale["details"]["expected"], json!(rev));
    let a = p.ok(&["annotate"]);
    assert_eq!(
        a["changes"],
        json!([{"component": "sensor/c1", "from": "C?", "to": "C1"}])
    );
    assert_eq!(a["erc"], json!([]));
    let to = |v: &Value| -> Vec<(String, String)> {
        v["changes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| {
                (
                    c["component"].as_str().unwrap().to_owned(),
                    c["to"].as_str().unwrap().to_owned(),
                )
            })
            .collect()
    };
    let pairs = |l: &[(&str, &str)]| -> Vec<(String, String)> {
        l.iter()
            .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
            .collect()
    };
    // Never laid out, each block's components go in ID order (the root's
    // block first, then the sensor's).
    let all = p.ok(&["annotate", "--reset", "all", "--dry-run"]);
    assert_eq!(
        to(&all),
        pairs(&[
            ("breakout/c2", "C1"),
            ("breakout/c3", "C2"),
            ("breakout/u2", "U1"),
            ("sensor/c1", "C3"),
            ("sensor/u1", "U2"),
        ])
    );
    // Laid out, in canvas order: the root's sheet down each column, then
    // the sensor's block.
    p.ok(&["layout"]);
    let all = p.ok(&["annotate", "--reset", "all", "--dry-run"]);
    assert_eq!(
        to(&all),
        pairs(&[
            ("breakout/c2", "C1"),
            ("breakout/u2", "U1"),
            ("breakout/c3", "C2"),
            ("breakout/r2", "R1"),
            ("breakout/r1", "R2"),
            ("sensor/u1", "U2"),
            ("sensor/c1", "C3"),
        ])
    );
    // A locked one keeps its designator; the numbers count past it.
    let l = p.ok(&["annotate", "lock", "R2"]);
    assert_eq!(
        l["locked"],
        json!([{"component": "breakout/r2", "refdes": "R2"}])
    );
    let c = fs::read_to_string(p.direct.join("board/blocks/breakout/components/r2.json")).unwrap();
    assert!(
        c.contains("\"refdes_locked\": true") && c.contains("\"format\": 2"),
        "{c}"
    );
    let all = p.ok(&["annotate", "--reset", "all", "--dry-run"]);
    assert!(
        all["changes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["component"] != "breakout/r2" && c["to"] != "R2"),
        "{all}"
    );
    // Two locked as one designator: refused, naming both.
    p.ok(&["component", "edit", "breakout/r1", "--refdes", "R2"]);
    let c = p.fails(&["annotate", "lock", "breakout/r1"], "annotate_conflict", 1);
    assert_eq!(
        c["details"]["components"],
        json!(["breakout/r1", "breakout/r2"])
    );
    // A designator two components show names neither.
    p.fails(&["annotate", "lock", "R2"], "refdes_duplicate", 1);
    p.fails(&["annotate", "lock", "R9"], "not_found", 1);
    let u = p.ok(&["annotate", "unlock", "breakout/r2"]);
    assert_eq!(u["unlocked"][0]["component"], "breakout/r2");
    p.fails(&["annotate", "--order", "sideways"], "usage", 2);
    p.fails(&["annotate", "--reset", "some"], "usage", 2);
    // One logged change, undone whole through the daemon.
    let run = |args: &[&str]| p.run_in(&p.daemon, "board", args);
    let (code, a) = run(&["annotate", "--reset", "all"]);
    assert_eq!(code, 0, "{a}");
    assert!(a["result"]["changes"].as_array().unwrap().len() > 1, "{a}");
    let (code, h) = run(&["history"]);
    assert_eq!(code, 0, "{h}");
    let last = h["result"]["entries"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()
        .clone();
    assert_eq!(last["method"], "annotate", "{h}");
    let (code, u) = run(&["undo"]);
    assert_eq!(code, 0, "{u}");
    let (_, d) = run(&["annotate", "--reset", "all", "--dry-run"]);
    assert_eq!(d["result"]["changes"], a["result"]["changes"]);
}

/// `board render --help` says what `--layer` takes besides the board's
/// layers: the drill, and what each copper layer draws over itself (its
/// holes, its pads' and vias' edges, and with --net the net), so an agent
/// finds a via in its own pour (#1174).
#[test]
fn board_render_help_names_the_drill_and_the_overlays() {
    let dir = tempfile::tempdir().unwrap();
    let out = ryueda(&dir.path().join("run"))
        .args(["board", "render", "--help"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let help = String::from_utf8(out.stdout).unwrap();
    let flat = help.split_whitespace().collect::<Vec<_>>().join(" ");
    for word in ["drill", "<layer>:holes", "<layer>:edge", "<layer>:net"] {
        assert!(
            flat.contains(word),
            "board render --help lacks {word:?}:\n{help}"
        );
    }
}

/// Every instruction form the vocabulary reads is in `place --help`
/// (round 3: three sessions never found `region`; plan 3.A).
#[test]
fn place_help_lists_every_form() {
    let dir = tempfile::tempdir().unwrap();
    let out = ryueda(&dir.path().join("run"))
        .args(["place", "--help"])
        .output()
        .unwrap();
    let help = String::from_utf8(out.stdout).unwrap();
    let flat = help.split_whitespace().collect::<Vec<_>>().join(" ");
    for form in ryueda::vocab::FORMS {
        for alt in form.split(" | ") {
            let head: String = alt
                .split(' ')
                .take_while(|w| !w.starts_with('('))
                .take(3)
                .collect::<Vec<_>>()
                .join(" ");
            assert!(flat.contains(&head), "place --help lacks {head:?} ({form})");
        }
    }
}

/// Round sim-1: `sim create --help` and `sim edit --help` hold the
/// whole op schema, so an agent writes a valid testbench without trial
/// and error: every member and field, every wave form and PWL's shape,
/// every measure's `what` with what it requires, and the thresholds.
#[test]
fn sim_create_and_edit_help_hold_the_op_schema() {
    let dir = tempfile::tempdir().unwrap();
    for cmd in ["create", "edit"] {
        let out = ryueda(&dir.path().join("run"))
            .args(["sim", cmd, "--help"])
            .output()
            .unwrap();
        assert!(out.status.success(), "sim {cmd} --help");
        let help = String::from_utf8(out.stdout).unwrap();
        let flat = help.split_whitespace().collect::<Vec<_>>().join(" ");
        for word in [
            // Members and their fields.
            "source",
            // Testbench nodes (22.E).
            "node: a node of the testbench's own",
            "node:<id>",
            "\"at\": [\"node:drv\", \"sda\"]",
            "load",
            "model",
            "analysis",
            "probe",
            "measure",
            "\"kind\"",
            "\"at\"",
            "\"dc\"",
            "\"ac\"",
            "\"ac_phase\"",
            "\"wave\"",
            "\"value\"",
            "\"file\"",
            "\"net\"",
            "\"pin\"",
            "\"of\"",
            "\"what\"",
            "\"unit\"",
            "\"limits\"",
            "\"from\"",
            "\"to\"",
            "\"step\"",
            "\"points_per_decade\"",
            "\"stop\"",
            "\"start\"",
            "\"max_step\"",
            "\"low\"",
            "\"high\"",
            "\"level\"",
            "\"edge\"",
            "\"band\"",
            "\"reference\"",
            "\"min\"",
            "\"max\"",
            "\"time_points\"",
            "\"freq_points\"",
            "\"sweep_points\"",
            "\"elements\"",
            "\"scope\"",
            "\"ground\"",
            // Kinds and forms.
            "\"pulse\"",
            "\"sin\"",
            "\"exp\"",
            "\"pwl\"",
            "[time, value]",
            "\"op\"",
            "\"dc\"",
            "\"tran\"",
            "\"rise\"",
            "\"fall\"",
            "\"either\"",
            // Every what.
            "value_at",
            "min",
            "max",
            "average",
            "rms",
            "rise_time",
            "fall_time",
            "delay",
            "overshoot",
            "settling",
            "gain_at",
            "phase_at",
            "bandwidth_3db",
            "crossing",
            // What a threshold and a verdict are.
            "fractions of the window's range",
            "0.99 V",
            "report",
            "pass",
            "fail",
        ] {
            assert!(
                flat.contains(word),
                "sim {cmd} --help lacks {word:?}:\n{help}"
            );
        }
    }
}

/// A board command's help, its words joined by single spaces.
fn board_help(args: &[&str]) -> String {
    let dir = tempfile::tempdir().unwrap();
    let out = ryueda(&dir.path().join("run"))
        .arg("board")
        .args(args)
        .arg("--help")
        .output()
        .unwrap();
    assert!(out.status.success(), "board {args:?} --help");
    String::from_utf8(out.stdout)
        .unwrap()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Every board `--ops` says how its numbers read: integers nanometres
/// (and millidegrees), strings lengths (and degrees). Round 5.D placed
/// with `"rotation": 180` and got 0.18 degrees.
#[test]
fn board_ops_help_says_how_numbers_read() {
    for args in [
        &["place"][..],
        &["track", "add"],
        &["track", "edit"],
        &["via", "add"],
        &["hole", "add"],
        &["create"],
    ] {
        let help = board_help(args);
        assert!(
            help.contains("integers are nanometres"),
            "board {args:?}: {help}"
        );
    }
    let help = board_help(&["place"]);
    assert!(help.contains("millidegrees"), "{help}");
}

/// The board's frame (x right, y up, `--rect` from the origin) and that a
/// track ending on another track's segment joins it are in the help
/// (round 5.D worked both out by trying).
#[test]
fn board_help_says_the_frame_and_track_joins() {
    let create = board_help(&["create"]);
    assert!(create.contains("y up"), "{create}");
    let place = board_help(&["place"]);
    assert!(place.contains("y up"), "{place}");
    let add = board_help(&["track", "add"]);
    assert!(add.contains("joins it"), "{add}");
}

/// A designator's offset and rotation are in the part's own frame, turned
/// and mirrored with it, and the help says so (round 7.G turned offsets
/// back by hand).
#[test]
fn board_place_help_says_designator_offsets_turn_with_the_part() {
    let place = board_help(&["place"]);
    assert!(place.contains("turned and mirrored with it"), "{place}");
}

/// The export's help says pick and place rotations are the placements'
/// own, with no fabricator's per-package offsets (design 732; round 5.D
/// couldn't tell).
#[test]
fn board_export_help_says_rotations_carry_no_offsets() {
    let help = board_help(&["export"]);
    assert!(help.contains("per-package"), "{help}");
}

#[test]
fn bom_answers_lines_and_writes_csv_to_out() {
    let p = Pair::breakout();
    let v = p.ok(&["bom"]);
    assert_eq!(v["schema"], 1);
    assert!(!v["lines"].as_array().unwrap().is_empty(), "{v}");
    let v = p.ok(&["bom", "--out", "bom.csv"]);
    assert_eq!(v["out"], "bom.csv");
    assert!(v.get("csv").is_none());
    for top in [&p.direct, &p.daemon] {
        let text = fs::read_to_string(top.join("board/bom.csv")).unwrap();
        assert!(
            text.starts_with("number,name,description,part,revision,quantity,uom,make_buy,refdes,"),
            "{text}"
        );
    }
    let v = p.ok(&["bom", "--by-block"]);
    assert!(v["blocks"].is_array());
    p.fails(&["bom", "--format", "xml"], "invalid_param", 1);
    p.fails(
        &["bom", "--out", "x.csv", "--format", "json"],
        "invalid_param",
        1,
    );
}

/// `review` needs a Git clone (it asks no service before that), and a
/// subcommand.
#[test]
fn review_needs_a_github_clone() {
    let dir = tempfile::tempdir().unwrap();
    let run = dir.path().join("run");
    let p = dir.path().join("p");
    fs::create_dir_all(&p).unwrap();
    let (code, v) = {
        let out = ryueda(&run)
            .current_dir(&p)
            .env("RYUEDA_REVIEW_TOKEN", "tok")
            .args(["review", "status"])
            .output()
            .unwrap();
        (
            out.status.code().unwrap(),
            serde_json::from_slice::<Value>(&out.stdout).unwrap(),
        )
    };
    assert_eq!(
        (code, &v["error"]["code"]),
        (1, &json!("not_a_git_repo")),
        "{v}"
    );
    let out = ryueda(&run)
        .current_dir(&p)
        .args(["review"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn boards_are_created_edited_shown_and_deleted_from_the_cli() {
    let p = Pair::breakout();
    let b = p.ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
    ]);
    assert_eq!(b["reference"], "board/main");
    assert_eq!(b["path"], "boards/main/board.json");
    assert_eq!(b["board"]["preset"], "jlc-2l");
    assert_eq!(
        b["board"]["outline"]["edges"][1]["to"],
        json!([30_000_000, 20_000_000])
    );
    p.fails(
        &[
            "board", "create", "Main", "--design", "board", "--rect", "1,1",
        ],
        "board_exists",
        1,
    );
    p.fails(
        &["board", "create", "X", "--design", "nope", "--rect", "1,1"],
        "not_found",
        1,
    );
    p.fails(
        &["board", "create", "X", "--design", "board"],
        "invalid_param",
        1,
    );
    let bow = r#"{"start":[0,0],"edges":[{"type":"line","to":[10,10]},{"type":"line","to":[10,0]},{"type":"line","to":[0,10]},{"type":"line","to":[0,0]}]}"#;
    let e = p.fails(
        &["board", "edit", "main", "--outline", bow],
        "board_outline_invalid",
        1,
    );
    assert_eq!(e["details"]["faults"][0]["details"]["pointer"], "/outline");
    p.fails(
        &["board", "edit", "main", "--expect", "stale", "--name", "M"],
        "conflict",
        1,
    );
    let rev = b["revision"].as_str().unwrap().to_owned();
    let cut = r#"[{"start":["2 mm","2 mm"],"edges":[{"type":"line","to":["4 mm","2 mm"]},{"type":"line","to":["4 mm","4 mm"]},{"type":"line","to":["2 mm","2 mm"]}]}]"#;
    let e = p.ok(&["board", "edit", "main", "--expect", &rev, "--cutouts", cut]);
    assert_ne!(e["revision"], b["revision"]);
    assert_eq!(
        e["board"]["cutouts"][0]["edges"][0]["to"],
        json!([4_000_000, 2_000_000])
    );
    let list = p.ok(&["board", "list"]);
    assert_eq!(list["boards"][0]["name"], "Main");
    assert_eq!(list["boards"][0]["design"], "board");
    assert_eq!(p.ok(&["board", "show", "Main"])["board"]["name"], "Main");
    p.fails(&["board", "show", "nope"], "board_not_found", 1);
    p.ok(&["board", "delete", "main"]);
    assert_eq!(p.ok(&["board", "list"])["boards"], json!([]));
}

#[test]
fn board_writes_are_logged_undone_and_heard() {
    let p = Pair::breakout();
    let run = |args: &[&str]| p.run_in(&p.daemon, "board", args);
    let (code, v) = run(&[
        "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
    ]);
    assert_eq!(code, 0, "{v}");
    let (_, h) = run(&["history"]);
    let entries = h["result"]["entries"].as_array().unwrap().clone();
    let last = entries
        .iter()
        .find(|e| e["method"] == "board.create")
        .unwrap();
    assert_eq!(last["files"][0]["path"], "boards/main/board.json");
    let (code, u) = run(&["undo"]);
    assert_eq!(code, 0, "{u}");
    assert!(!p.daemon.join("board/boards/main/board.json").exists());
    assert!(u["result"]["revisions"].get("board/main").is_none(), "{u}");
    let (code, r) = run(&["redo"]);
    assert_eq!(code, 0, "{r}");
    assert!(r["result"]["revisions"]["board/main"].is_string(), "{r}");
}

#[test]
fn parts_are_placed_moved_and_unplaced() {
    let p = Pair::breakout();
    p.ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
    ]);
    let s = p.ok(&["board", "show", "main"]);
    assert_eq!(s["unplaced"], 8, "{s}");
    let r = p.ok(&[
        "board",
        "place",
        "main",
        "U1",
        "--at",
        "10,10",
        "--rotation",
        "90",
    ]);
    assert_eq!(
        r["placed"][0],
        json!({"occurrence": "s1/u1", "refdes": "U1", "at": [10_000_000, 10_000_000], "rotation_mdeg": 90_000})
    );
    // 16.B: C1's designator, by U1's pad 5 there, takes DRC's first fix.
    p.ok(&[
        "board",
        "place",
        "main",
        "s1/c1",
        "--at",
        "12.5,10",
        "--ref-at",
        "2.2475,0",
        "--ref-rotation",
        "0",
    ]);
    // 15.A: J1 too near the edge, on purpose (drc_edge_clearance)
    p.ok(&[
        "board",
        "place",
        "main",
        "board:j1",
        "--at",
        "2,10",
        "--rotation",
        "-90",
        "--allow-errors",
    ]);
    let s = p.ok(&["board", "show", "main"]);
    assert_eq!(s["unplaced"], 5);
    let j1 = s["occurrences"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["reference"] == "j1")
        .unwrap();
    assert_eq!(j1["placement"]["rotation_mdeg"], 270_000);
    p.fails(
        &["board", "place", "main", "Q9", "--at", "0,0"],
        "not_found",
        1,
    );
    // All or nothing: one bad op writes none.
    let ops = r#"[{"ref":"R1","at":["5","5"]},{"ref":"Q9","at":["6","6"]}]"#;
    p.fails(&["board", "place", "main", "--ops", ops], "not_found", 1);
    assert_eq!(p.ok(&["board", "show", "main"])["unplaced"], 5);
    let ops = r#"[{"ref":"R1","at":["5","5"]},{"ref":"R2","at":["6 mm","5 mm"],"rotation":"180"}]"#;
    // 15.A: R2 beside R1, courtyards touching (drc_courtyard_overlap)
    assert_eq!(
        p.ok(&["board", "place", "main", "--ops", ops, "--allow-errors"])["placed"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    p.ok(&["board", "unplace", "main", "R2"]);
    assert_eq!(p.ok(&["board", "show", "main"])["unplaced"], 4);
    p.fails(&["board", "unplace", "main", "R2"], "not_found", 1);
}

#[test]
fn a_placement_whose_occurrence_is_gone_still_reads() {
    let p = Pair::breakout();
    p.ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
    ]);
    p.ok(&["board", "place", "main", "R2", "--at", "5,5"]);
    p.ok(&["component", "delete", "breakout/r2"]);
    let s = p.ok(&["board", "show", "main"]);
    assert_eq!(s["orphans"], json!(["r2"]));
    p.ok(&["board", "unplace", "main", "r2"]);
    assert_eq!(p.ok(&["board", "show", "main"])["orphans"], json!([]));
}

#[test]
fn a_designator_two_occurrences_share_is_ambiguous() {
    let p = Pair::breakout();
    // A second sensor: its parts' designators repeat until annotated.
    p.ok(&[
        "instance", "add", "breakout", "--of", "sensor", "--id", "s2",
    ]);
    p.ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
    ]);
    let s = p.ok(&["board", "show", "main"]);
    let refdes: Vec<&Value> = s["occurrences"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|o| o["reference"].as_str().unwrap().ends_with("/u1"))
        .map(|o| &o["refdes"])
        .collect();
    assert_eq!(refdes.len(), 2, "{s}");
    assert_eq!(refdes[0], refdes[1], "{s}");
    let r = refdes[0].as_str().unwrap().to_owned();
    p.fails(
        &["board", "place", "main", &r, "--at", "1,1"],
        "board_ref_ambiguous",
        1,
    );
    // 15.A: placed at the corner, too near the edge, on purpose (drc_edge_clearance)
    p.ok(&[
        "board",
        "place",
        "main",
        "s2/u1",
        "--at",
        "1,1",
        "--allow-errors",
    ]);
}

#[test]
fn a_boards_pads_are_listed_with_their_nets() {
    let p = Pair::breakout();
    p.ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
    ]);
    p.ok(&["board", "place", "main", "R1", "--at", "10,10"]);
    let s = p.ok(&["board", "show", "main", "--pads"]);
    let pads = s["pads"].as_array().unwrap();
    assert_eq!(pads.len(), 2, "{s}");
    assert_eq!(pads[0]["reference"], "main:R1/1");
    assert_eq!(pads[0]["layers"], json!(["copper.top"]));
    // The breakout's 0402 pads sit at ±480 µm.
    assert_eq!(pads[0]["at"], json!([10_000_000 - 480_000, 10_000_000]));
    assert_eq!(pads[0]["size"], json!([560_000, 620_000]));
    assert!(pads.iter().all(|p| p["net"].is_string()), "{pads:?}");
    assert_eq!(s["notices"], json!([]));
    // Without --pads, no pads, but still the notices.
    let s = p.ok(&["board", "show", "main"]);
    assert!(s.get("pads").is_none());
    assert_eq!(s["notices"], json!([]));
}

/// The breakout with R1's footprint (R_0402) jumpering its two pads
/// inside the part (ryueda 22.C): its two nets meet in the part, a short
/// no copper makes, and the second pad's net is the first's.
#[test]
fn a_jumper_between_two_nets_is_a_short_inside_the_part() {
    let p = Pair::projects();
    for (path, text) in breakout::footprints() {
        let text = if path.ends_with("/r_0402.json") {
            let mut v: Value = serde_json::from_str(&text).unwrap();
            v["jumpers"] = json!([["1", "2"]]);
            v["format"] = json!(4);
            serde_json::to_string_pretty(&v).unwrap()
        } else {
            text
        };
        p.write(&format!("board/{path}"), &text);
    }
    for args in breakout::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    p.ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
    ]);
    // 15.A: the short is the point, so the write takes --allow-errors.
    p.ok(&[
        "board",
        "place",
        "main",
        "R1",
        "--at",
        "10,10",
        "--allow-errors",
    ]);
    let (_, drc) = p.both_in("board", &["board", "drc", "main"]);
    let report = &drc["error"]["details"]["report"];
    let shorts: Vec<&Value> = report["findings"]
        .as_array()
        .unwrap_or_else(|| panic!("{drc}"))
        .iter()
        .filter(|f| f["code"] == "net_short")
        .collect();
    assert_eq!(shorts.len(), 1, "{report}");
    let refs = shorts[0]["refs"].to_string();
    assert!(
        refs.contains("main:R1/1") && refs.contains("main:R1/2"),
        "{refs}"
    );
}

/// The plan's Task 9 (ryueda 22.C): a jumpered pad with no pin of its
/// own takes its group's net, and copper reaching it reaches the rest of
/// the group, with no `net_open`. The breakout's R_0402 gains pad 3, no
/// symbol pin, jumpered to pad 2; R2/2 is routed to R1/3 only, so R1/2
/// meets the route through the jumper alone.
#[test]
fn jumpered_pads_need_no_copper_between_them() {
    let p = Pair::projects();
    for (path, text) in breakout::footprints() {
        let text = if path.ends_with("/r_0402.json") {
            let mut v: Value = serde_json::from_str(&text).unwrap();
            let mut pad = v["pads"]["p2"].clone();
            pad["number"] = json!("3");
            pad["at"] = json!([0, -1_200_000]);
            pad["size"] = json!([400_000, 400_000]);
            v["pads"]["p3"] = pad;
            v["jumpers"] = json!([["2", "3"]]);
            v["format"] = json!(4);
            serde_json::to_string_pretty(&v).unwrap()
        } else {
            text
        };
        p.write(&format!("board/{path}"), &text);
    }
    for args in breakout::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    p.ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
    ]);
    p.ok(&["board", "place", "main", "R1", "--at", "10,10"]);
    p.ok(&["board", "place", "main", "R2", "--at", "16,10"]);
    let pads = p.ok(&["board", "show", "main", "--pads"])["pads"].clone();
    let net_of = |r: &str| {
        pads.as_array()
            .unwrap()
            .iter()
            .find(|x| x["reference"] == r)
            .unwrap_or_else(|| panic!("{r}: {pads}"))["net"]
            .clone()
    };
    let v33 = net_of("main:R1/2");
    assert!(v33.is_string(), "{pads}");
    assert_eq!(net_of("main:R1/3"), v33, "{pads}");
    assert_eq!(net_of("main:R2/2"), v33, "{pads}");
    p.ok(&[
        "board",
        "route",
        "main",
        "--net",
        v33.as_str().unwrap(),
        "--from",
        "R2/2",
        "--to",
        "R1/3",
        "--layer",
        "top",
    ]);
    let (_, drc) = p.both_in("board", &["board", "drc", "main"]);
    let report = if drc["error"].is_null() {
        drc.clone()
    } else {
        drc["error"]["details"]["report"].clone()
    };
    let findings = report["findings"]
        .as_array()
        .unwrap_or_else(|| panic!("{drc}"));
    let on_v33: Vec<&Value> = findings
        .iter()
        .filter(|f| {
            let refs = f["refs"].to_string();
            (f["code"] == "net_open" || f["code"] == "net_short")
                && (refs.contains("R1/2") || refs.contains("R1/3") || refs.contains("R2/2"))
        })
        .collect();
    assert_eq!(on_v33, Vec::<&Value>::new(), "{report}");
}

#[test]
fn boards_render_to_png_and_svg() {
    let p = Pair::breakout();
    p.ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
    ]);
    p.ok(&["board", "place", "main", "U1", "--at", "10,10"]);
    // 15.A: J1 hangs off the edge on purpose (drc_edge_clearance)
    p.ok(&[
        "board",
        "place",
        "main",
        "J1",
        "--at",
        "3,10",
        "--rotation",
        "90",
        "--allow-errors",
    ]);
    let r = p.ok(&[
        "board", "render", "main", "--out", "top.png", "--size", "800",
    ]);
    assert_eq!(r["binary"]["encoding"], "image/png");
    assert_eq!(r["width"], 800);
    assert_eq!(
        r["layers"],
        json!(["copper.top", "mask.top", "silk.top", "drill", "outline"])
    );
    for top in [&p.direct, &p.daemon] {
        let png = fs::read(top.join("board/top.png")).unwrap();
        assert_eq!(&png[1..4], b"PNG");
    }
    let r = p.ok(&[
        "board",
        "render",
        "main",
        "--out",
        "bottom.svg",
        "--side",
        "bottom",
    ]);
    assert_eq!(r["binary"]["encoding"], "image/svg+xml");
    assert_eq!(r["side"], "bottom");
    assert_eq!(
        r["layers"],
        json!([
            "copper.bottom",
            "mask.bottom",
            "silk.bottom",
            "drill",
            "outline"
        ])
    );
    let svg = fs::read_to_string(p.direct.join("board/bottom.svg")).unwrap();
    assert!(svg.starts_with("<svg") || svg.starts_with("<?xml"), "{svg}");
    let r = p.ok(&[
        "board",
        "render",
        "main",
        "--out",
        "n.png",
        "--net",
        "rail:gnd",
        "--layer",
        "copper.top",
        "--layer",
        "outline",
    ]);
    assert_eq!(r["net"], "rail:gnd");
    let r = p.ok(&[
        "board",
        "render",
        "main",
        "--out",
        "w.png",
        "--window",
        "0,0,15,15",
    ]);
    assert_eq!(r["window"], json!([0, 0, 15_000_000, 15_000_000]));
    p.fails(
        &[
            "board", "render", "main", "--out", "x.png", "--layer", "nope",
        ],
        "invalid_param",
        1,
    );
    p.fails(
        &["board", "render", "main", "--out", "x.png", "--net", "nope"],
        "not_found",
        1,
    );
    p.fails(
        &["board", "render", "main", "--out", "x.png", "--size", "0"],
        "invalid_param",
        1,
    );
}

#[test]
fn routes_are_added_edited_and_deleted_from_the_cli() {
    let p = Pair::breakout();
    p.ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
    ]);
    p.ok(&["board", "place", "main", "R1", "--at", "10,10"]);
    p.ok(&["board", "place", "main", "R2", "--at", "14,10"]);
    let pads = p.ok(&["board", "show", "main", "--pads"])["pads"].clone();
    let net_of = |r: &str| {
        pads.as_array()
            .unwrap()
            .iter()
            .find(|x| x["reference"] == r)
            .unwrap()["net"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    // R1/2 and R2/2 are both on the 3V3 rail.
    let v33 = net_of("main:R1/2");
    assert_eq!(v33, net_of("main:R2/2"));
    let t = p.ok(&[
        "board",
        "track",
        "add",
        "main",
        "--net",
        &v33,
        "--layer",
        "top",
        "--path",
        "R1/2",
        "12,10.48",
        "main:R2/2",
        "--id",
        "t1",
        // Its bend crosses R2/1, a short #1565 would refuse; the test
        // reads the points it was given.
        "--allow-errors",
    ]);
    assert_eq!(t["tracks"][0]["reference"], "main:track/t1");
    let pts = &t["tracks"][0]["track"]["points"];
    assert_eq!(pts[0], json!([10_480_000, 10_000_000]));
    assert_eq!(pts[1], json!([12_000_000, 10_480_000]));
    assert_eq!(pts[2], json!([14_480_000, 10_000_000]));
    assert_eq!(t["tracks"][0]["track"]["width_nm"], 250_000);
    assert!(p.direct.join("board/boards/main/tracks/t1.json").is_file());
    p.fails(
        &[
            "board", "track", "add", "main", "--net", "nope", "--layer", "top", "--path", "1,1",
            "2,2",
        ],
        "board_net_not_found",
        1,
    );
    p.fails(
        &[
            "board", "track", "add", "main", "--net", &v33, "--layer", "inner", "--path", "1,1",
            "2,2",
        ],
        "invalid_param",
        1,
    );
    p.fails(
        &[
            "board", "track", "add", "main", "--net", &v33, "--layer", "top", "--path", "Q9/1",
            "2,2",
        ],
        "not_found",
        1,
    );
    p.fails(
        &[
            "board", "track", "add", "main", "--net", &v33, "--layer", "top", "--path", "1,1",
            "1,1",
        ],
        "invalid_document",
        1,
    );
    p.fails(
        &[
            "board", "track", "add", "main", "--net", &v33, "--layer", "top", "--width", "0",
            "--path", "1,1", "2,2",
        ],
        "invalid_param",
        1,
    );
    let e = p.ok(&[
        "board", "track", "edit", "main", "t1", "--layer", "bottom", "--width", "0.3",
    ]);
    assert_eq!(e["tracks"][0]["track"]["layer"], "bottom");
    assert_eq!(e["tracks"][0]["track"]["width_nm"], 300_000);
    // Several, all or nothing.
    let ops = format!(
        r#"[{{"net":"{v33}","layer":"top","path":[["1","1"],["2","1"]],"id":"t2"}},{{"net":"nope","layer":"top","path":[["1","2"],["2","2"]]}}]"#
    );
    p.fails(
        &["board", "track", "add", "main", "--ops", &ops],
        "board_net_not_found",
        1,
    );
    assert!(!p.direct.join("board/boards/main/tracks/t2.json").exists());
    let v = p.ok(&[
        "board", "via", "add", "main", "--net", &v33, "--at", "12,12", "--id", "v1",
    ]);
    assert_eq!(v["vias"][0]["via"]["drill_nm"], 300_000);
    assert_eq!(v["vias"][0]["via"]["diameter_nm"], 600_000);
    p.ok(&[
        "board", "track", "add", "main", "--net", &v33, "--layer", "bottom", "--path", "via/v1",
        "12,15", "--id", "t3",
    ]);
    let h = p.ok(&[
        "board", "hole", "add", "main", "--at", "27,17", "--drill", "3.2", "--id", "h1",
    ]);
    assert_eq!(h["holes"][0]["hole"]["drill_nm"], 3_200_000);
    p.fails(
        &[
            "board", "hole", "add", "main", "--at", "27,17", "--drill", "3.2", "--id", "h1",
        ],
        "duplicate_id",
        1,
    );
    // Locks (ryueda 8.A): written only when set, at format 2.
    let read = |f: &str| -> Value {
        serde_json::from_slice(&fs::read(p.direct.join("board/boards/main").join(f)).unwrap())
            .unwrap()
    };
    let l = p.ok(&["board", "track", "edit", "main", "t1", "--lock"]);
    assert_eq!(l["tracks"][0]["track"]["locked"], true);
    assert_eq!(read("tracks/t1.json")["locked"], true);
    assert_eq!(read("tracks/t1.json")["format"], 2);
    p.ok(&["board", "track", "edit", "main", "t1", "--unlock"]);
    assert!(read("tracks/t1.json").get("locked").is_none());
    p.ok(&["board", "via", "edit", "main", "v1", "--lock"]);
    assert_eq!(read("vias/v1.json")["locked"], true);
    p.ok(&["board", "via", "edit", "main", "v1", "--unlock"]);
    assert!(read("vias/v1.json").get("locked").is_none());
    assert_eq!(read("vias/v1.json")["format"], 1);
    // A path with an arc (ryueda 8.A), added and edited by --ops.
    let arc = format!(
        r#"[{{"net":"{v33}","layer":"top","id":"ta","path":{{"start":["1","5"],"edges":[{{"type":"line","to":["3","5"]}},{{"type":"arc","mid":["4","6"],"to":["5","5"]}}]}}}}]"#
    );
    let a = p.ok(&["board", "track", "add", "main", "--ops", &arc]);
    assert_eq!(a["tracks"][0]["track"]["format"], 2);
    assert_eq!(read("tracks/ta.json")["path"]["edges"][1]["type"], "arc");
    assert!(read("tracks/ta.json").get("points").is_none());
    p.ok(&[
        "board",
        "track",
        "edit",
        "main",
        "ta",
        "--ops",
        r#"{"path":{"start":["1","5"],"edges":[{"type":"arc","mid":["2","6"],"to":["3","5"]}]}}"#,
    ]);
    assert_eq!(
        read("tracks/ta.json")["path"]["edges"][0]["mid"],
        serde_json::json!([2_000_000, 6_000_000])
    );
    p.fails(
        &[
            "board", "track", "edit", "main", "ta", "--ops",
            r#"{"path":{"start":["1","5"],"edges":[{"type":"arc","mid":["2","5"],"to":["3","5"]}]}}"#,
        ],
        "invalid_document",
        1,
    );
    p.ok(&[
        "board", "track", "edit", "main", "ta", "--path", "1,5", "3,5",
    ]);
    assert!(read("tracks/ta.json").get("path").is_none());
    assert_eq!(read("tracks/ta.json")["format"], 1);
    p.ok(&["board", "track", "delete", "main", "ta"]);
    p.ok(&["board", "track", "delete", "main", "t1", "t3"]);
    p.fails(&["board", "track", "delete", "main", "t1"], "not_found", 1);
    p.ok(&["board", "via", "delete", "main", "v1"]);
    p.ok(&["board", "hole", "delete", "main", "h1"]);
    assert!(
        !p.direct.join("board/boards/main/vias").exists()
            || fs::read_dir(p.direct.join("board/boards/main/vias"))
                .unwrap()
                .next()
                .is_none()
    );
    // Deleting the board deletes its routes.
    p.ok(&[
        "board", "track", "add", "main", "--net", &v33, "--layer", "top", "--path", "1,1", "2,1",
    ]);
    p.ok(&["board", "delete", "main"]);
    assert!(!p.direct.join("board/boards/main").exists());
}

/// `board route` (ryueda 8.B) shoves another net's track by default: it
/// answers what it pushed, undoes in one step, treats a locked track as
/// fixed, and refuses to cross one.
#[test]
fn board_route_shoves_another_nets_track() {
    let p = Pair::breakout();
    p.ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
    ]);
    p.ok(&["board", "place", "main", "R1", "--at", "10,10"]);
    p.ok(&["board", "place", "main", "R2", "--at", "14,10"]);
    let pads = p.ok(&["board", "show", "main", "--pads"])["pads"].clone();
    let net_of = |r: &str| {
        pads.as_array()
            .unwrap()
            .iter()
            .find(|x| x["reference"] == r)
            .unwrap()["net"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let (v33, other) = (net_of("main:R1/2"), net_of("main:R2/1"));
    // Another net's track along y = 5, longer than the route at both
    // ends, so walkaround can't pass it.
    p.ok(&[
        "board", "track", "add", "main", "--net", &other, "--layer", "top", "--path", "2,5",
        "28,5", "--id", "pushme",
    ]);
    let route = |extra: &[&str]| {
        let mut a = vec![
            "board",
            "route",
            "main",
            "--net",
            &v33,
            "--from",
            "R1/2",
            "--to",
            "R2/2",
            "--layer",
            "top",
            "--through",
            "8,5.3",
            "--through",
            "16,5.3",
        ];
        a.extend_from_slice(extra);
        a.iter().map(|x| x.to_string()).collect::<Vec<String>>()
    };
    fn args(v: &[String]) -> Vec<&str> {
        v.iter().map(String::as_str).collect()
    }
    let walk = route(&["--mode", "walkaround"]);
    let e = p.fails(&args(&walk), "route_blocked", 1);
    assert_eq!(e["details"]["by"], "main:track/pushme", "{e}");
    let rel = "boards/main/tracks/pushme.json";
    let original = fs::read_to_string(p.daemon.join("board").join(rel)).unwrap();
    let shove = route(&[]);
    let v = p.ok(&args(&shove));
    let shoved = v["shoved"]
        .as_array()
        .expect("the answer names what it shoved");
    assert_eq!(shoved.len(), 1, "{v}");
    assert_eq!(shoved[0]["reference"], "main:track/pushme");
    assert_ne!(shoved[0]["was"], shoved[0]["now"]);
    let added_errors = v["drc"]["added"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["severity"] == "error" && f["code"] != "net_open")
        .count();
    assert_eq!(added_errors, 0, "{v}");
    // One undo (the daemon's) puts the route and the shove back; the
    // in-process side is put back by hand to stay in step.
    let (code, u) = p.run_in(&p.daemon, "board", &["undo"]);
    assert_eq!(code, 0, "{u}");
    assert_eq!(
        fs::read_to_string(p.daemon.join("board").join(rel)).unwrap(),
        original
    );
    for t in v["tracks"].as_array().unwrap() {
        let (code, d) = p.run_in(
            &p.direct,
            "board",
            &[
                "board",
                "track",
                "delete",
                "main",
                t["id"].as_str().unwrap(),
            ],
        );
        assert_eq!(code, 0, "{d}");
    }
    p.write(&format!("board/{rel}"), &original);
    // A locked track is a fixed obstacle.
    p.ok(&["board", "track", "edit", "main", "pushme", "--lock"]);
    let e = p.fails(&args(&shove), "route_blocked", 1);
    assert_eq!(e["details"]["by"], "main:track/pushme", "{e}");
    // Crossing it has no side.
    p.ok(&["board", "track", "edit", "main", "pushme", "--unlock"]);
    let e = p.fails(
        &[
            "board", "route", "main", "--net", &v33, "--from", "R1/2", "--to", "11,2", "--layer",
            "top", "--search", "off",
        ],
        "route_crosses",
        1,
    );
    assert_eq!(e["details"]["by"], "main:track/pushme", "{e}");
}

/// `board track drag` and `board via move` (ryueda 8.B): a drag shoves
/// another net's track (or refuses in strict mode), a via moves with its
/// track following, a dry run answers as the write, a locked via stays.
#[test]
fn board_track_drag_and_via_move_shove() {
    let p = Pair::breakout();
    p.ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
    ]);
    p.ok(&["board", "place", "main", "R1", "--at", "10,10"]);
    p.ok(&["board", "place", "main", "R2", "--at", "14,10"]);
    let pads = p.ok(&["board", "show", "main", "--pads"])["pads"].clone();
    let net_of = |r: &str| {
        pads.as_array()
            .unwrap()
            .iter()
            .find(|x| x["reference"] == r)
            .unwrap()["net"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let (a, b) = (net_of("main:R1/2"), net_of("main:R2/1"));
    p.ok(&[
        "board", "track", "add", "main", "--net", &a, "--layer", "top", "--path", "6,5", "24,5",
        "--id", "d1",
    ]);
    p.ok(&[
        "board", "track", "add", "main", "--net", &b, "--layer", "top", "--path", "2,4.2",
        "28,4.2", "--id", "d2",
    ]);
    p.ok(&[
        "board", "via", "add", "main", "--net", &a, "--at", "24,5", "--id", "dv",
    ]);
    let e = p.fails(
        &[
            "board",
            "track",
            "drag",
            "main",
            "d1",
            "--segment",
            "0",
            "--by",
            "0,-0.5",
            "--mode",
            "strict",
        ],
        "route_blocked",
        1,
    );
    assert_eq!(e["details"]["by"], "main:track/d2", "{e}");
    let v = p.ok(&["board", "track", "drag", "main", "d1", "--by", "0,-0.5"]);
    assert_eq!(v["track"]["reference"], "main:track/d1", "{v}");
    assert_eq!(v["shoved"][0]["reference"], "main:track/d2", "{v}");
    let errors = |v: &Value| {
        v["drc"]["added"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["severity"] == "error" && f["code"] != "net_open")
            .count()
    };
    assert_eq!(errors(&v), 0, "{v}");
    let mv = ["board", "via", "move", "main", "dv", "--to", "24.4,5"];
    let mut dry_args = mv.to_vec();
    dry_args.push("--dry-run");
    let mut dry = p.ok(&dry_args);
    assert_eq!(dry["dry_run"], true);
    let mut real = p.ok(&mv);
    assert_eq!(real["via"]["reference"], "main:via/dv", "{real}");
    assert!(
        real["shoved"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["reference"] == "main:track/d1"),
        "d1 follows its via: {real}"
    );
    assert_eq!(errors(&real), 0, "{real}");
    for x in [&mut dry, &mut real] {
        let o = x.as_object_mut().unwrap();
        o.remove("dry_run");
        o.remove("revision");
        // A dry run adds the ERC delta a write leaves out (15.A).
        o["checks"].as_object_mut().unwrap().remove("erc");
    }
    assert_eq!(dry, real, "a dry run answers what the write answers");
    p.ok(&["board", "via", "edit", "main", "dv", "--lock"]);
    p.fails(
        &["board", "via", "move", "main", "dv", "--to", "24,5"],
        "invalid_param",
        1,
    );
}

/// Every refusal of `board track drag` and `board via move` (review of
/// 8.B), each with its code and the parameter or object it names.
#[test]
fn board_track_drag_and_via_move_refusals() {
    let p = Pair::breakout();
    p.ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
    ]);
    p.ok(&["board", "place", "main", "R1", "--at", "10,10"]);
    let pads = p.ok(&["board", "show", "main", "--pads"])["pads"].clone();
    let a = pads
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["reference"] == "main:R1/2")
        .unwrap()["net"]
        .as_str()
        .unwrap()
        .to_owned();
    p.ok(&[
        "board", "track", "add", "main", "--net", &a, "--layer", "top", "--path", "2,3", "8,3",
        "--id", "t1",
    ]);
    p.ok(&[
        "board", "track", "add", "main", "--net", &a, "--layer", "top", "--path", "20,3", "24,3",
        "--id", "tl",
    ]);
    p.ok(&["board", "track", "edit", "main", "tl", "--lock"]);
    // A track whose arc turns three quarters: no tangent corner stands
    // for it.
    p.ok(&[
        "board",
        "track",
        "add",
        "main",
        "--ops",
        &format!(
            r#"[{{"net":"{a}","layer":"top","id":"ta","path":{{"start":["6mm","15mm"],"edges":[{{"type":"arc","mid":["4mm","15mm"],"to":["5mm","14mm"]}}]}}}}]"#
        ),
    ]);
    p.ok(&[
        "board", "via", "add", "main", "--net", &a, "--at", "24,3", "--id", "vl",
    ]);
    p.ok(&[
        "board", "via", "add", "main", "--net", &a, "--at", "8,3", "--id", "v1",
    ]);
    let param = |args: &[&str], code: &str, param: &str| {
        let e = p.fails(args, code, 1);
        assert_eq!(e["details"]["param"], param, "{args:?}: {e}");
        e
    };
    let e = param(
        &["board", "track", "drag", "main", "tl", "--by", "0,0.5"],
        "invalid_param",
        "track",
    );
    assert!(e["message"].as_str().unwrap().contains("--unlock"), "{e}");
    param(
        &["board", "track", "drag", "main", "ta", "--by", "0,0.5"],
        "invalid_param",
        "track",
    );
    param(
        &[
            "board",
            "track",
            "drag",
            "main",
            "t1",
            "--segment",
            "1",
            "--by",
            "0,0.5",
        ],
        "invalid_param",
        "segment",
    );
    param(
        &["board", "track", "drag", "main", "t1"],
        "invalid_param",
        "by",
    );
    // Along its own segment: nothing moves.
    param(
        &["board", "track", "drag", "main", "t1", "--by", "1,0"],
        "invalid_param",
        "by",
    );
    let e = p.fails(
        &["board", "track", "drag", "main", "nope", "--by", "0,0.5"],
        "not_found",
        1,
    );
    assert_eq!(e["details"]["track"], "nope", "{e}");
    let e = p.fails(
        &["board", "via", "move", "main", "nope", "--to", "1,1"],
        "not_found",
        1,
    );
    assert_eq!(e["details"]["via"], "nope", "{e}");
    // A locked track ends on vl: the via is held.
    let e = param(
        &["board", "via", "move", "main", "vl", "--to", "24,4"],
        "invalid_param",
        "via",
    );
    assert!(e["message"].as_str().unwrap().contains("locked"), "{e}");
    param(
        &["board", "via", "move", "main", "v1", "--to", "8,3"],
        "invalid_param",
        "to",
    );
    // Both --by and --to, and a move without --to: refused by the
    // command line itself (exit 2, before any request).
    for args in [
        &[
            "board", "track", "drag", "main", "t1", "--by", "0,1", "--to", "1,1",
        ][..],
        &["board", "via", "move", "main", "v1"][..],
    ] {
        let out = p.command_in(&p.direct, "board", args).output().unwrap();
        assert_eq!(out.status.code(), Some(2), "{args:?}");
    }
}

/// `board route` (ryueda 8.A): walks round another net's pad, writes
/// what DRC accepts, refuses what it can't make legal, and closes the
/// ratsnest's connection.
#[test]
fn board_route_from_the_cli() {
    let p = Pair::breakout();
    p.ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
    ]);
    p.ok(&["board", "place", "main", "R1", "--at", "10,10"]);
    p.ok(&["board", "place", "main", "R2", "--at", "14,10"]);
    let pads = p.ok(&["board", "show", "main", "--pads"])["pads"].clone();
    let net_of = |r: &str| {
        pads.as_array()
            .unwrap()
            .iter()
            .find(|x| x["reference"] == r)
            .unwrap()["net"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let v33 = net_of("main:R1/2");
    let other = net_of("main:R2/1");
    assert_ne!(v33, other);
    let errors = |v: &Value| -> Vec<Value> {
        v["drc"]["added"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["severity"] == "error" && f["code"] != "net_open")
            .cloned()
            .collect()
    };
    // R2/1 lies between R1/2 and R2/2: strict refuses, walkaround goes round.
    let e = p.fails(
        &[
            "board", "route", "main", "--net", &v33, "--from", "R1/2", "--to", "R2/2", "--layer",
            "top", "--mode", "strict",
        ],
        "route_blocked",
        1,
    );
    assert_eq!(e["details"]["by"], "main:R2/1", "{e}");
    p.fails(
        &[
            "board", "route", "main", "--net", &v33, "--from", "R1/2", "--to", "R2/2", "--mode",
            "bogus",
        ],
        "invalid_param",
        1,
    );
    p.fails(
        &[
            "board", "route", "main", "--net", &v33, "--from", "R1/2", "--to", "R2/1", "--layer",
            "top",
        ],
        "route_net_mismatch",
        1,
    );
    // A start on the top routed on the bottom would connect nothing.
    let off = p.fails(
        &[
            "board", "route", "main", "--net", &v33, "--from", "R1/2", "--to", "15,15", "--layer",
            "bottom",
        ],
        "invalid_param",
        1,
    );
    assert_eq!(off["details"]["param"], "layer", "{off}");
    assert!(off["message"].as_str().unwrap().contains("R1/2"), "{off}");
    // Without --net, the net its ends are on (ryueda 11.F, gate-kicad-1):
    // R1/2 to R2/2 is v33's and strict finds the same block; ends on two
    // nets are a mismatch; ends on none ask for --net.
    let e = p.fails(
        &[
            "board", "route", "main", "--from", "R1/2", "--to", "R2/2", "--layer", "top", "--mode",
            "strict",
        ],
        "route_blocked",
        1,
    );
    assert_eq!(e["details"]["by"], "main:R2/1", "{e}");
    p.fails(
        &[
            "board", "route", "main", "--from", "R1/2", "--to", "R2/1", "--layer", "top",
        ],
        "route_net_mismatch",
        1,
    );
    let none = p.fails(
        &[
            "board", "route", "main", "--from", "15,15", "--to", "16,16", "--layer", "top",
        ],
        "invalid_param",
        1,
    );
    assert_eq!(none["details"]["param"], "net", "{none}");
    let open = p.ok(&["board", "ratsnest", "main", "--net", &v33]);
    assert_eq!(open["connections"].as_array().unwrap().len(), 1, "{open}");
    let conn = format!("ratsnest:{v33}:0");
    // R2/1 sits square on the line: both sides are as short. With the
    // search off the router asks for a waypoint rather than pick one; with
    // it on (ryueda 17.B, question 1887) the guide picks by its cost
    // order and says so.
    let amb = p.fails(
        &[
            "board",
            "route",
            "main",
            "--net",
            &v33,
            "--connection",
            &conn,
            "--layer",
            "top",
            "--search",
            "off",
        ],
        "route_ambiguous",
        1,
    );
    assert_eq!(amb["details"]["by"], "main:R2/1", "{amb}");
    let searched = p.ok(&[
        "--dry-run",
        "board",
        "route",
        "main",
        "--net",
        &v33,
        "--connection",
        &conn,
        "--layer",
        "top",
    ]);
    assert!(searched["searched"]["chose"].is_u64(), "{searched}");
    assert!(searched["searched"]["steps"].is_array(), "{searched}");
    let dry = p.ok(&[
        "board",
        "route",
        "main",
        "--net",
        &v33,
        "--connection",
        &conn,
        "--layer",
        "top",
        "--through",
        "13.5,9",
        "--dry-run",
    ]);
    assert_eq!(dry["dry_run"], true);
    let r = p.ok(&[
        "board",
        "route",
        "main",
        "--net",
        &v33,
        "--connection",
        &conn,
        "--layer",
        "top",
        "--through",
        "13.5,9",
        "--id",
        "r1",
    ]);
    assert!(errors(&r).is_empty(), "{r}");
    let t = &r["tracks"][0]["track"];
    assert!(
        t["points"].as_array().unwrap().len() > 2,
        "it went round R2/1: {r}"
    );
    assert!(r["length_nm"]["top"].as_i64().unwrap() > 4_000_000, "{r}");
    assert!(
        p.ok(&["board", "ratsnest", "main", "--net", &v33])["connections"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    // The certified route is the write itself (its checked state kept):
    // on disk, and undone as any write is.
    for top in [&p.direct, &p.daemon] {
        assert!(
            top.join("board/boards/main/tracks/r1-0.json").is_file(),
            "{}",
            top.display()
        );
    }
    // Undo is the daemon's; in process, the track is deleted instead.
    let (code, u) = p.run_in(&p.daemon, "board", &["undo"]);
    assert_eq!(code, 0, "{u}");
    let (code, d) = p.run_in(
        &p.direct,
        "board",
        &["board", "track", "delete", "main", "r1-0"],
    );
    assert_eq!(code, 0, "{d}");
    for top in [&p.direct, &p.daemon] {
        assert!(!top.join("board/boards/main/tracks/r1-0.json").exists());
    }
    assert_eq!(
        p.ok(&["board", "ratsnest", "main", "--net", &v33])["connections"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    // With arc corners: a path, at format 2.
    let a = p.ok(&[
        "board",
        "route",
        "main",
        "--net",
        &v33,
        "--from",
        "R1/2",
        "--to",
        "R2/2",
        "--layer",
        "top",
        "--through",
        "13.5,9",
        "--corners",
        "arc",
        "--radius",
        "0.3",
        "--id",
        "r2",
    ]);
    assert!(errors(&a).is_empty(), "{a}");
    assert_eq!(a["tracks"][0]["track"]["format"], 2, "{a}");
    assert!(
        a["tracks"][0]["track"]["path"]["edges"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["type"] == "arc"),
        "{a}"
    );
    // A via to the bottom and back is two runs and two vias.
    p.ok(&["board", "track", "delete", "main", "r2-0"]);
    let v = p.ok(&[
        "board", "route", "main", "--ops",
        &format!(r#"{{"net":"{v33}","from":"R1/2","to":"R2/2","layer":"top","id":"r3","steps":[{{"via":["12","13"],"to_layer":"bottom"}},{{"via":["15.5","13"],"to_layer":"top"}}]}}"#),
    ]);
    assert!(errors(&v).is_empty(), "{v}");
    assert_eq!(v["tracks"].as_array().unwrap().len(), 3, "{v}");
    assert_eq!(v["vias"].as_array().unwrap().len(), 2, "{v}");
    // Each layer's run takes that layer's resolved width (ryueda 8.C):
    // the class's per-layer width on the bottom, the default elsewhere.
    assert_eq!(v33, "rail:v3v3");
    p.ok(&["class", "add", "Power", "--id", "power"]);
    p.ok(&["rail", "edit", "v3v3", "--class", "power"]);
    p.ok(&[
        "board",
        "rules",
        "set",
        "main",
        "--class",
        "power",
        "layer.bottom.track_width=0.3mm",
    ]);
    for t in ["r3-0", "r3-1", "r3-2"] {
        p.ok(&["board", "track", "delete", "main", t]);
    }
    p.ok(&["board", "via", "delete", "main", "r3-v0", "r3-v1"]);
    let w = p.ok(&[
        "board", "route", "main", "--ops",
        &format!(r#"{{"net":"{v33}","from":"R1/2","to":"R2/2","layer":"top","id":"r4","steps":[{{"via":["12","13"],"to_layer":"bottom"}},{{"via":["15.5","13"],"to_layer":"top"}}]}}"#),
    ]);
    let widths: Vec<(String, i64)> = w["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| {
            (
                t["track"]["layer"].as_str().unwrap().to_owned(),
                t["track"]["width_nm"].as_i64().unwrap(),
            )
        })
        .collect();
    assert_eq!(widths[1], ("bottom".to_owned(), 300_000), "{w}");
    assert_ne!(widths[0].1, 300_000, "{w}");
    assert_eq!(widths[0].1, widths[2].1, "{w}");
}

/// An empty copper layer (ryueda 8.A, #1173) is a `board_layer_empty`
/// warning, and its file in the package's manifest says `empty: true`.
#[test]
fn an_empty_copper_layer_is_a_warning_and_marked_in_the_manifest() {
    let p = Pair::breakout();
    p.ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "30,20", "--layers", "4", "--id",
        "main",
    ]);
    p.ok(&["board", "place", "main", "R1", "--at", "10,10"]);
    // The other parts are unplaced, errors: the report comes with check_failed.
    let d = p.fails(&["board", "drc", "main"], "check_failed", 1)["details"]["report"].clone();
    let mut empty: Vec<&str> = d["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["code"] == "board_layer_empty")
        .map(|f| {
            assert_eq!(f["severity"], "warning", "{f}");
            assert_eq!(
                f["refs"][0],
                format!("main:layer/{}", f["details"]["layer"].as_str().unwrap())
            );
            f["details"]["layer"].as_str().unwrap()
        })
        .collect();
    empty.sort();
    assert_eq!(empty, ["bottom", "in1", "in2"], "{d}");
    p.ok(&["board", "export", "main", "--out", "fab", "--allow-errors"]);
    for top in [&p.direct, &p.daemon] {
        let m: Value =
            serde_json::from_str(&fs::read_to_string(top.join("board/fab/manifest.json")).unwrap())
                .unwrap();
        let mut marked: Vec<&str> = m["files"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["empty"] == true)
            .map(|f| f["function"].as_str().unwrap())
            .collect();
        marked.sort();
        assert_eq!(marked, ["copper-bottom", "copper-in1", "copper-in2"], "{m}");
        assert!(
            m["files"]
                .as_array()
                .unwrap()
                .iter()
                .all(|f| f.get("empty").is_none_or(|e| e == true)),
            "written only when true: {m}"
        );
    }
}

/// A dry run (ryueda 8.A, #1172) answers what the write answers, with
/// `dry_run: true`, and writes nothing; undo then undoes the real write.
#[test]
fn a_dry_run_answers_what_the_write_answers_and_writes_nothing() {
    let p = Pair::breakout();
    p.ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
    ]);
    p.ok(&["board", "place", "main", "R1", "--at", "10,10"]);
    p.ok(&["board", "place", "main", "R2", "--at", "14,10"]);
    let pads = p.ok(&["board", "show", "main", "--pads"])["pads"].clone();
    let net = pads[0]["net"].as_str().unwrap().to_owned();
    let tracks = |top: &Path| {
        let d = top.join("board/boards");
        if d.is_dir() {
            tree(&d)
        } else {
            Default::default()
        }
    };
    let (direct, daemon) = (tracks(&p.direct), tracks(&p.daemon));
    let add = [
        "board", "track", "add", "main", "--net", &net, "--layer", "top", "--path", "1,1", "2,1",
        "--id", "tz",
    ];
    let mut dry_args = add.to_vec();
    dry_args.push("--dry-run");
    let mut dry = p.ok(&dry_args);
    assert_eq!(dry["dry_run"], true);
    assert_eq!(tracks(&p.direct), direct, "nothing written in process");
    assert_eq!(tracks(&p.daemon), daemon, "nothing written by the daemon");
    // A dry run that a real write would refuse is refused alike.
    p.fails(
        &[
            "board",
            "track",
            "add",
            "main",
            "--net",
            "nope",
            "--layer",
            "top",
            "--path",
            "1,1",
            "2,1",
            "--dry-run",
        ],
        "board_net_not_found",
        1,
    );
    let real = p.ok(&add);
    dry.as_object_mut().unwrap().remove("dry_run");
    // A dry run adds the ERC delta a write leaves out (15.A).
    dry["checks"].as_object_mut().unwrap().remove("erc");
    assert_eq!(dry, real);
    // Undo undoes the real write, not the dry one.
    let (code, _) = p.run_in(&p.daemon, "board", &["undo"]);
    assert_eq!(code, 0);
    assert_eq!(tracks(&p.daemon), daemon);
    // A read is no dry run.
    p.fails(&["board", "show", "main", "--dry-run"], "invalid_param", 1);
}

/// `board place --dry-run` (#1172, shipped by 8.A's global flag): the
/// would-be courtyard overlap and DRC delta, answered as the write then
/// answers, nothing written.
#[test]
fn a_board_place_dry_run_answers_its_overlaps_as_the_write_does() {
    let p = Pair::breakout();
    p.ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
    ]);
    p.ok(&["board", "place", "main", "R1", "--at", "10,10"]);
    let mut dry = p.ok(&[
        "board",
        "place",
        "main",
        "R2",
        "--at",
        "10.5,10",
        "--dry-run",
    ]);
    assert_eq!(dry["dry_run"], true);
    let codes: Vec<&str> = dry["drc"]["added"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["code"].as_str().unwrap())
        .collect();
    assert!(codes.contains(&"drc_courtyard_overlap"), "{codes:?}");
    // 15.A: writes the overlap its dry run answered (drc_courtyard_overlap)
    let real = p.ok(&[
        "board",
        "place",
        "main",
        "R2",
        "--at",
        "10.5,10",
        "--allow-errors",
    ]);
    dry.as_object_mut().unwrap().remove("dry_run");
    // The write lists what --allow-errors let through; the dry run, which
    // is never refused, doesn't (15.A).
    let mut real = real;
    let allowed = real.as_object_mut().unwrap().remove("allowed").unwrap();
    assert!(
        allowed
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["code"] == "drc_courtyard_overlap"),
        "{allowed}"
    );
    // A dry run adds the ERC delta a write leaves out (15.A).
    dry["checks"].as_object_mut().unwrap().remove("erc");
    assert_eq!(dry, real);
}

/// Brief answers (ryueda 8.A, #1170): counts by code and the first five.
#[test]
fn brief_answers_count_by_code_and_show_five() {
    let p = Pair::breakout();
    let b = p.ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
        "--brief",
    ]);
    let d = &b["drc"];
    let unplaced = d["by_code"]["board_unplaced"].as_u64().unwrap();
    assert!(unplaced >= 1, "{d}");
    // And both copper layers empty (ryueda 8.A's board_layer_empty).
    assert_eq!(d["by_code"]["board_layer_empty"], 2, "{d}");
    assert_eq!(d["added_count"].as_u64().unwrap(), unplaced + 2, "{d}");
    assert_eq!(
        d["added"].as_array().unwrap().len() as u64,
        (unplaced + 2).min(5),
        "{d}"
    );
    assert!(d["added"][0].get("details").is_none(), "{d}");
    // Unplaced parts are errors: `board drc` answers through check_failed.
    let full = p.fails(&["board", "drc", "main"], "check_failed", 1)["details"]["report"].clone();
    let short =
        p.fails(&["board", "drc", "main", "--brief"], "check_failed", 1)["details"]["report"]
            .clone();
    assert_eq!(
        short["findings_count"],
        json!(full["findings"].as_array().unwrap().len())
    );
    assert!(short["findings"].as_array().unwrap().len() <= 5);
    assert_eq!(short["counts"], full["counts"]);
}

/// #1363: a brief write's `by_code` counts every finding its totals count,
/// those it didn't add too (`board_unplaced` while parts wait), and a
/// failed `board drc`'s report carries `by_code`, brief or not.
#[test]
fn brief_by_code_counts_what_the_totals_count() {
    let p = Pair::breakout();
    p.ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
    ]);
    // R1 placed: its own board_unplaced goes, the other seven stay, and
    // the write adds none of them.
    let d = p.ok(&["board", "place", "main", "R1", "--at", "10,10", "--brief"])["drc"].clone();
    let errors = d["errors"].as_u64().unwrap();
    assert!(errors >= 7, "{d}");
    assert_eq!(d["by_code"]["board_unplaced"], 7, "{d}");
    let counted: u64 = d["by_code"]
        .as_object()
        .unwrap()
        .values()
        .map(|v| v.as_u64().unwrap())
        .sum();
    assert_eq!(counted, errors + d["warnings"].as_u64().unwrap(), "{d}");
    // A failed drc's report, full and brief. A brief one leaves the rules
    // out and says where they are (#1683); a full one keeps them.
    for brief in [false, true] {
        let mut args = vec!["board", "drc", "main"];
        if brief {
            args.push("--brief");
        }
        let r = p.fails(&args, "check_failed", 1)["details"]["report"].clone();
        assert_eq!(r["by_code"]["board_unplaced"], 7, "{r}");
        assert_eq!(r["by_code"], r["counts"], "{r}");
        if brief {
            for k in ["rules", "board_rules", "layer_rules"] {
                assert!(r.get(k).is_none(), "{k} in a brief report: {r}");
            }
            assert_eq!(r["rules_at"], "ryueda board rules show main", "{r}");
            assert_eq!(r["board"], "board/main", "{r}");
        } else {
            assert!(r.get("rules").is_some(), "{r}");
            assert!(r.get("rules_at").is_none(), "{r}");
        }
    }
}

#[test]
fn a_boards_drc_and_status_say_what_is_left() {
    let p = Pair::breakout();
    p.ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
    ]);
    p.ok(&["board", "place", "main", "R1", "--at", "10,10"]);
    // Seven parts unplaced: errors, so drc fails with its report.
    let e = p.fails(&["board", "drc", "main"], "check_failed", 1);
    let report = &e["details"]["report"];
    assert_eq!(report["counts"]["board_unplaced"], 7, "{report}");
    assert_eq!(report["rules"]["preset"], "jlc-2l");
    assert!(
        report["findings"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["id"].as_str().unwrap().len() == 16)
    );
    // Filtered to a code with no finding: clean.
    let ok = p.ok(&["board", "drc", "main", "--code", "drc_clearance"]);
    assert_eq!(ok["findings"], json!([]));
    assert_eq!(ok["errors"], 0);
    p.fails(
        &["board", "drc", "main", "--code", "nope"],
        "invalid_param",
        1,
    );
    let s = p.ok(&["board", "status", "main"]);
    assert_eq!(s["placed"], 1);
    assert_eq!(s["unplaced"], 7);
    assert_eq!(s["findings"]["board_unplaced"], 7);
    assert!(s["nets"]["total"].as_u64().unwrap() >= s["nets"]["open"].as_u64().unwrap());
}

#[test]
fn every_board_write_answers_what_it_did_to_drc() {
    let p = Pair::breakout();
    let c = p.ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
    ]);
    assert_eq!(
        c["drc"]["added"].as_array().unwrap().len(),
        10,
        "eight unplaced, and both copper layers empty: {}",
        c["drc"]
    );
    assert_eq!(c["drc"]["removed"], json!([]));
    let r = p.ok(&["board", "place", "main", "R1", "--at", "10,10"]);
    assert_eq!(
        r["drc"]["removed"].as_array().unwrap().len(),
        2,
        "R1 placed, and the top layer no longer empty: {}",
        r["drc"]
    );
    p.ok(&["board", "place", "main", "R2", "--at", "14,10"]);
    let pads = p.ok(&["board", "show", "main", "--pads"])["pads"].clone();
    let net = |r: &str| {
        pads.as_array()
            .unwrap()
            .iter()
            .find(|x| x["reference"] == r)
            .unwrap()["net"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    // Drawn straight across R2's other pad: a short, said at once.
    let t = p.ok(&[
        "board",
        "track",
        "add",
        "main",
        "--net",
        &net("main:R1/2"),
        "--layer",
        "top",
        "--path",
        "R1/2",
        "main:R2/1",
        "main:R2/2",
        "--id",
        "t1",
        // The short is the point (#1565 would refuse it otherwise).
        "--allow-errors",
    ]);
    let added: Vec<&str> = t["drc"]["added"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["code"].as_str().unwrap())
        .collect();
    assert!(added.contains(&"net_short"), "{}", t["drc"]);
    assert!(t["drc"]["errors"].as_u64().unwrap() > 0);
    let d = p.ok(&["board", "track", "delete", "main", "t1"]);
    let removed = d["drc"]["removed"].as_array().unwrap();
    assert!(!removed.is_empty(), "{}", d["drc"]);
    assert!(
        removed.iter().all(|x| x.is_string()),
        "removed findings are IDs"
    );
}

#[test]
fn check_has_a_boards_section_only_with_boards() {
    let p = Pair::breakout();
    let report = |v: (i32, Value)| -> Value {
        if v.1["ok"] == true {
            v.1["result"].clone()
        } else {
            v.1["error"]["details"]["report"].clone()
        }
    };
    let before = report(p.both_in("board", &["check"]));
    assert!(before.get("boards").is_none(), "{before}");
    p.ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
    ]);
    let (code, v) = p.both_in("board", &["check"]);
    assert_eq!(
        (code, &v["error"]["code"]),
        (1, &json!("check_failed")),
        "{v}"
    );
    let r = report((code, v));
    let main = &r["boards"][0];
    assert_eq!(main["board"], "board/main");
    assert_eq!(main["errors"], 8, "eight unplaced: {main}");
    assert!(r["errors"].as_u64().unwrap() >= 8);
}

/// The breakout's parts as the determinism golden places them.
const BREAKOUT_PLACES: [(&str, &str, &str); 8] = [
    ("U1", "8,10", "0"),
    ("C1", "8,14", "90"),
    ("U2", "18,10", "0"),
    ("C2", "15,6", "0"),
    ("C3", "21,6", "0"),
    ("R1", "12,15", "90"),
    ("R2", "14,15", "90"),
    ("J1", "3,10", "0"),
];

/// [`BREAKOUT_PLACES`] placed on `main`. R2's designator, turned with
/// it, lay on R1's pads (silk_over_pad, ryueda 16.B): it takes DRC's
/// first fix in the same write.
fn place_breakout(p: &Pair) {
    for (r, xy, rot) in BREAKOUT_PLACES {
        let mut args = vec!["board", "place", "main", r, "--at", xy, "--rotation", rot];
        if r == "R2" {
            args.extend(["--ref-at", "0,-1.9225", "--ref-rotation", "270"]);
        }
        p.ok(&args);
    }
}

#[test]
fn a_board_exports_its_fabrication_package() {
    let p = Pair::breakout();
    p.ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "26,20", "--id", "main",
    ]);
    place_breakout(&p);
    // Unrouted: DRC errors, so the export is refused with them, and
    // nothing is written.
    let e = p.fails(
        &["board", "export", "main", "--out", "fab"],
        "drc_failed",
        1,
    );
    assert!(
        e["details"]["report"]["drc"]["errors"].as_u64().unwrap() > 0,
        "{e}"
    );
    for top in [&p.direct, &p.daemon] {
        assert!(!top.join("board/fab").exists());
    }
    let r = p.ok(&["board", "export", "main", "--out", "fab", "--allow-errors"]);
    assert_eq!(r["out"], "fab");
    assert_eq!(r["allow_errors"], true);
    assert!(r.get("assembly").is_none(), "no bottom parts: {r}");
    let files = r["files"].as_array().unwrap();
    assert!(files.iter().all(|f| f.get("text").is_none()), "{r}");
    let names: Vec<&str> = files.iter().map(|f| f["name"].as_str().unwrap()).collect();
    let form = ryueda::board::preset::JLC_2L.assembly.unwrap().name;
    for want in [
        "main-copper-top.gtl".to_owned(),
        "main-copper-bottom.gbl".into(),
        "main-mask-top.gts".into(),
        "main-paste-top.gtp".into(),
        "main-silk-top.gto".into(),
        "main-profile.gm1".into(),
        "main-pth.drl".into(),
        "main-bom.csv".into(),
        "main-pos.csv".into(),
        format!("main-bom-{form}.csv"),
        format!("main-pos-{form}.csv"),
        "manifest.json".into(),
    ] {
        assert!(names.contains(&want.as_str()), "{want} in {names:?}");
    }
    for top in [&p.direct, &p.daemon] {
        let dir = top.join("board/fab");
        let m: Value =
            serde_json::from_str(&fs::read_to_string(dir.join("manifest.json")).unwrap()).unwrap();
        assert_eq!(m["allow_errors"], true);
        assert_eq!(m["board"], "board/main");
        assert_eq!(m["slots"], ryueda::board::export::slots_name());
        for f in m["files"].as_array().unwrap() {
            let bytes = fs::read(dir.join(f["name"].as_str().unwrap())).unwrap();
            assert_eq!(
                &blake3::hash(&bytes).to_hex()[..32],
                f["blake3"].as_str().unwrap(),
                "{f}"
            );
        }
        let gtl = fs::read_to_string(dir.join("main-copper-top.gtl")).unwrap();
        assert!(gtl.contains("%TF.FileFunction,Copper,L1,Top*%"));
        assert!(gtl.contains("%TO.P,R1,1*%"), "{gtl}");
        assert!(!gtl.contains("CreationDate"));
        // The footprints' reference fields, drawn in the stroke font.
        let gto = fs::read_to_string(dir.join("main-silk-top.gto")).unwrap();
        assert!(gto.contains("D01*"), "designators on the silk: {gto}");
        let pos = fs::read_to_string(dir.join("main-pos.csv")).unwrap();
        assert!(pos.starts_with("Designator,Value,Footprint,X,Y,Rotation,Side\n"));
        let left = m["left_out"].as_array().unwrap().len();
        assert_eq!(pos.lines().count() - 1 + left, 8, "{pos}");
        assert!(pos.contains("\nR1,"), "{pos}");
    }
    // Again into the same folder: the earlier files are replaced.
    p.ok(&["board", "export", "main", "--out", "fab", "--allow-errors"]);
    // A folder of other files is refused, and kept.
    for top in [&p.direct, &p.daemon] {
        fs::create_dir_all(top.join("board/other")).unwrap();
        fs::write(top.join("board/other/keep.txt"), "x").unwrap();
    }
    p.fails(
        &[
            "board",
            "export",
            "main",
            "--out",
            "other",
            "--allow-errors",
        ],
        "invalid_param",
        1,
    );
    for top in [&p.direct, &p.daemon] {
        assert!(top.join("board/other/keep.txt").exists());
    }
    p.fails(
        &["board", "export", "nope", "--out", "x"],
        "board_not_found",
        1,
    );
}

/// #1475: `--via near:<pad>` picks the nearest place off a surface pad of
/// its own net, clear of its mask, and the route is written DRC clean of
/// vias in pads.
#[test]
fn a_near_via_lands_off_its_surface_pad() {
    let p = Pair::breakout();
    p.ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
    ]);
    p.ok(&[
        "board",
        "place",
        "main",
        "R1",
        "--at",
        "10,10",
        "--rotation",
        "90",
    ]);
    p.ok(&["board", "place", "main", "J1", "--at", "20,15"]);
    let pads = p.ok(&["board", "show", "main", "--pads"])["pads"].clone();
    let pad = |r: &str| {
        pads.as_array()
            .unwrap()
            .iter()
            .find(|x| x["reference"] == r)
            .unwrap()
            .clone()
    };
    let (r1, j1) = (pad("main:R1/1"), pad("main:J1/4"));
    assert_eq!(r1["net"], j1["net"], "R1/1 and J1/4 share sda");
    let net = r1["net"].as_str().unwrap();
    // Before #1475 this route put its via 20 µm off R1/1's centre and was
    // refused by drc_mask_clearance against R1/1 itself.
    let v = p.ok(&[
        "board",
        "route",
        "main",
        "--net",
        net,
        "--from",
        "J1/4",
        "--to",
        "R1/1",
        "--layer",
        "bottom",
        "--via",
        "near:R1/1",
        "--to-layer",
        "top",
    ]);
    let at = &v["vias"][0]["via"]["at"];
    let (vx, vy) = (at[0].as_i64().unwrap(), at[1].as_i64().unwrap());
    let (px, py) = (r1["at"][0].as_i64().unwrap(), r1["at"][1].as_i64().unwrap());
    // R1 turned 90°: its pad's extent across x is size[1], along y size[0].
    let (hw, hh) = (
        r1["size"][1].as_i64().unwrap() / 2,
        r1["size"][0].as_i64().unwrap() / 2,
    );
    let radius = v["vias"][0]["via"]["diameter_nm"].as_i64().unwrap() / 2;
    assert!(
        (vx - px).abs() >= hw + radius || (vy - py).abs() >= hh + radius,
        "via at {vx},{vy}, pad at {px},{py} ±{hw},{hh}: {v}"
    );
    let (_, d) = p.both_in("board", &["board", "drc", "main"]);
    let r = if d["ok"] == true {
        d["result"].clone()
    } else {
        d["error"]["details"]["report"].clone()
    };
    for f in r["findings"].as_array().unwrap() {
        assert!(
            !matches!(
                f["code"].as_str().unwrap(),
                "drc_via_in_pad" | "drc_mask_clearance" | "copper_contact_uncertain"
            ),
            "{f}"
        );
    }
}

/// ryueda 15.A: --allow-errors is one global flag; before a command's
/// words or after, it means the same.
#[test]
fn allow_errors_is_global() {
    let p = Pair::breakout();
    let (c, v) = p.both_in("board", &["--allow-errors", "board", "list"]);
    assert_eq!(c, 1, "a read refuses --allow-errors: {v}");
    assert_eq!(v["error"]["code"], json!("invalid_param"), "{v}");
    assert_eq!(
        v["error"]["details"]["flag"],
        json!("--allow-errors"),
        "{v}"
    );
    let (c, v) = p.both_in(
        "board",
        &["--allow-errors", "net", "add", "sensor", "SPARE"],
    );
    assert_eq!(c, 0, "{v}");
    let (c, v) = p.both_in(
        "board",
        &["net", "add", "sensor", "SPARE2", "--allow-errors"],
    );
    assert_eq!(c, 0, "{v}");
}

/// ryueda 15.A: a placement that adds a DRC error is refused like a
/// route; --allow-errors writes it and lists what it let through.
#[test]
fn a_placement_that_adds_an_error_is_refused() {
    let p = Pair::breakout();
    p.ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
    ]);
    p.ok(&["board", "place", "main", "R1", "--at", "10,10"]);
    let e = p.fails(
        &["board", "place", "main", "R2", "--at", "10,10"],
        "route_blocked",
        1,
    );
    assert_eq!(e["details"]["board"], json!("board/main"), "{e}");
    assert!(
        e["details"]["fix"]
            .as_str()
            .unwrap()
            .contains("--allow-errors"),
        "{e}"
    );
    let codes: Vec<&str> = e["details"]["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["code"].as_str().unwrap())
        .collect();
    for top in [&p.direct, &p.daemon] {
        let placed = fs::read_dir(top.join("board/boards/main/placements"))
            .unwrap()
            .count();
        assert_eq!(placed, 1, "refused, nothing written");
    }
    let v = p.ok(&[
        "board",
        "place",
        "main",
        "R2",
        "--at",
        "10,10",
        "--allow-errors",
    ]);
    let allowed: Vec<&str> = v["allowed"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["code"].as_str().unwrap())
        .collect();
    assert_eq!(allowed, codes, "{v}");
}

/// ryueda 15.A: design and library writes that break a board are
/// refused; one that only leaves work to do (a component added, so a
/// part unplaced) isn't; rules writes report without refusing.
#[test]
fn design_and_library_writes_are_guarded_by_the_boards() {
    let p = Pair::breakout();
    p.ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
    ]);
    p.ok(&["board", "place", "main", "R1", "--at", "10,10"]);
    // 15.A: R2 beside R1, courtyards touching (drc_courtyard_overlap)
    p.ok(&[
        "board",
        "place",
        "main",
        "R2",
        "--at",
        "11.5,10",
        "--allow-errors",
    ]);
    // Completeness: a component added leaves it unplaced; written.
    p.ok(&["component", "add", "breakout", "--of", "r_4k7"]);
    // A footprint grown into its neighbour: refused, then allowed.
    let grow = r#"[{"op": "set", "pad": "p1", "size": ["1.2mm", "1.2mm"]}, {"op": "set", "pad": "p2", "size": ["1.2mm", "1.2mm"]}]"#;
    let e = p.fails(
        &["footprint", "edit", "r_0402", "--ops", grow],
        "route_blocked",
        1,
    );
    assert_eq!(e["details"]["board"], json!("board/main"), "{e}");
    let v = p.ok(&[
        "footprint",
        "edit",
        "r_0402",
        "--ops",
        grow,
        "--allow-errors",
    ]);
    assert!(!v["allowed"].as_array().unwrap().is_empty(), "{v}");
    // The let-through is in the activity entry's params.
    let (_, h) = p.run_in(&p.daemon, "board", &["history"]);
    assert!(h.to_string().contains("\"allow_errors\":true"), "{h}");
    // A rule tightened reports what it finds and is written.
    let r = p.ok(&["board", "rules", "set", "main", "clearance=10mm"]);
    assert!(r.get("allowed").is_none(), "{r}");
    assert!(
        r["checks"]["boards"][0]["drc"]["errors"].as_u64().unwrap() > 0,
        "{r}"
    );
}

/// #1565: board writes refuse a write that adds a DRC error, as `route`
/// does, unless --allow-errors; nothing is written when refused.
#[test]
fn board_writes_refuse_new_drc_errors_unless_allowed() {
    let p = Pair::breakout();
    p.ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
    ]);
    p.ok(&["board", "place", "main", "R1", "--at", "10,10"]);
    let pads = p.ok(&["board", "show", "main", "--pads"])["pads"].clone();
    let net = pads
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["reference"] == "main:R1/2")
        .unwrap()["net"]
        .as_str()
        .unwrap()
        .to_owned();
    p.ok(&[
        "board", "via", "add", "main", "--net", &net, "--at", "20,10", "--id", "v1",
    ]);
    // 0.3 mm from v1: their holes overlap (drc_hole_spacing).
    let e = p.fails(
        &[
            "board", "via", "add", "main", "--net", &net, "--at", "20.3,10", "--id", "v2",
        ],
        "route_blocked",
        1,
    );
    assert!(
        e["details"]["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["code"] == "drc_hole_spacing"),
        "{e}"
    );
    for top in [&p.direct, &p.daemon] {
        assert!(!top.join("board/boards/main/vias/v2.json").exists());
    }
    let h = p.fails(
        &[
            "board", "hole", "add", "main", "--at", "20,10.2", "--drill", "1",
        ],
        "route_blocked",
        1,
    );
    assert!(h["details"]["findings"].is_array(), "{h}");
    let ok = p.ok(&[
        "board",
        "via",
        "add",
        "main",
        "--net",
        &net,
        "--at",
        "20.3,10",
        "--id",
        "v2",
        "--allow-errors",
    ]);
    assert!(
        ok["drc"]["added"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["code"] == "drc_hole_spacing"),
        "{ok}"
    );
    for top in [&p.direct, &p.daemon] {
        assert!(top.join("board/boards/main/vias/v2.json").exists());
    }
}

/// #1487: a board's preset is changed by `board edit --preset`, and a layer
/// count its preset isn't made for is warned of, naming the presets that are.
#[test]
fn a_boards_preset_is_edited_and_a_layer_mismatch_warned() {
    let p = Pair::breakout();
    p.ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "36,26", "--id", "main",
    ]);
    let e = p.ok(&["board", "edit", "main", "--layers", "4"]);
    let w = e["warnings"]
        .as_array()
        .unwrap_or_else(|| panic!("warnings: {e}"));
    assert!(
        w.iter().any(|x| x["code"] == "preset_layers_mismatch"
            && x["details"]["presets"]
                .as_array()
                .unwrap()
                .contains(&json!("jlc-4l"))),
        "{e}"
    );
    assert_eq!(
        p.ok(&["board", "rules", "show", "main"])["rules"]["preset"],
        "jlc-2l"
    );
    let e = p.ok(&["board", "edit", "main", "--preset", "jlc-4l"]);
    assert!(e["warnings"].as_array().is_none_or(|w| w.is_empty()), "{e}");
    let r = p.ok(&["board", "rules", "show", "main"]);
    assert_eq!(r["rules"]["preset"], "jlc-4l", "{r}");
    for top in [&p.direct, &p.daemon] {
        let b: Value = serde_json::from_str(
            &fs::read_to_string(top.join("board/boards/main/board.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(b["preset"], "jlc-4l", "{b}");
    }
    p.fails(
        &["board", "edit", "main", "--preset", "nope"],
        "board_preset_not_found",
        1,
    );
}

/// `board edit --preset` names a project preset and writes no stackup
/// into the board (#1617: 3p2.A's copy is gone): the board follows its
/// preset, so a later preset edit of the stackup reaches it.
#[test]
fn board_edit_preset_names_a_project_preset_without_copying_it() {
    let p = Pair::buck_board();
    let id = buck_board::BOARD;
    p.ok(&["preset", "create", "jlc-4l-vip", "--from", "jlc-4l"]);
    p.ok(&["board", "edit", id, "--preset", "jlc-4l-vip"]);
    let rel = format!("board/boards/{id}/board.json");
    let file: Value =
        serde_json::from_str(&fs::read_to_string(p.direct.join(&rel)).unwrap()).unwrap();
    assert_eq!(file["preset"], "jlc-4l-vip", "{file}");
    assert!(
        file.get("stackup").is_none(),
        "no copy of the preset's stackup: {file}"
    );
    // in2 is the preset's: the write resolves it (a dry run, so the buck's
    // own vias' clearance doesn't decide the answer).
    p.ok(&[
        "board",
        "track",
        "add",
        id,
        "--net",
        "n_r7_1",
        "--layer",
        "in2",
        "--path",
        "2,2",
        "4,2",
        "--id",
        "t-in2",
        "--dry-run",
    ]);
}

/// #1474: a part tagged `dnp` leaves JLC's BOM and CPL and the generic pick
/// and place, is marked in the BOM, and keeps its footprint on the board.
#[test]
fn a_dnp_tagged_part_leaves_jlcs_bom_and_cpl() {
    let p = Pair::breakout();
    p.ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "26,20", "--id", "main",
    ]);
    place_breakout(&p);
    p.ok(&["tag", "J1", "--block", "breakout", "--add", "dnp"]);
    let bom = p.ok(&["bom"]);
    let lines = bom["lines"].as_array().unwrap();
    let j1 = lines
        .iter()
        .find(|l| {
            l["dnp"]
                .as_str()
                .unwrap_or("")
                .split(',')
                .any(|d| d == "J1")
        })
        .unwrap_or_else(|| panic!("J1 marked dnp: {bom}"));
    assert!(!j1["refdes"].as_str().unwrap().split(',').any(|d| d == "J1"));
    // Nothing to buy, so no part number wanted.
    assert!(
        bom["findings"]
            .as_array()
            .is_none_or(|f| f.iter().all(|x| x["refdes"] != "J1")),
        "{bom}"
    );
    p.ok(&["board", "export", "main", "--out", "fab", "--allow-errors"]);
    let form = ryueda::board::preset::JLC_2L.assembly.unwrap().name;
    for top in [&p.direct, &p.daemon] {
        let dir = top.join("board/fab");
        let jlc_pos = fs::read_to_string(dir.join(format!("main-pos-{form}.csv"))).unwrap();
        let jlc_bom = fs::read_to_string(dir.join(format!("main-bom-{form}.csv"))).unwrap();
        let pos = fs::read_to_string(dir.join("main-pos.csv")).unwrap();
        assert!(!jlc_pos.lines().any(|l| l.starts_with("J1,")), "{jlc_pos}");
        assert!(!jlc_bom.contains("J1"), "{jlc_bom}");
        assert!(!pos.lines().any(|l| l.starts_with("J1,")), "{pos}");
        let m: Value =
            serde_json::from_str(&fs::read_to_string(dir.join("manifest.json")).unwrap()).unwrap();
        assert!(
            m["left_out"]
                .as_array()
                .unwrap()
                .iter()
                .any(|l| l["designator"] == "J1" && l["why"] == "dnp"),
            "{m}"
        );
        // The footprint stays on the board: its pads are in the copper.
        let gtl = fs::read_to_string(dir.join("main-copper-top.gtl")).unwrap();
        assert!(gtl.contains("%TO.P,J1,"), "J1's pads in the copper");
    }
}

/// #1280's regression, kept since 16.B repaired the breakout: a
/// designator put across the outline by command is `silk_off_board`
/// (ryueda 2.C), a warning naming its part, and DRC offers fixes for it.
#[test]
fn a_designator_across_the_outline_is_silk_off_board() {
    let p = Pair::breakout();
    for args in breakout_board::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let id = breakout_board::BOARD;
    // C1 stands at (14.98, 9.4) mm on the 20 by 15 mm board: 5.6 mm
    // above it is the top edge.
    p.ok(&[
        "board",
        "place",
        id,
        "C1",
        "--ref-at",
        "0,5.6",
        "--ref-rotation",
        "0",
    ]);
    let drc = p.ok(&["board", "drc", id]);
    let off: Vec<&Value> = drc["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["code"] == "silk_off_board")
        .collect();
    assert_eq!(off.len(), 1, "{drc}");
    assert_eq!(off[0]["refs"][0], format!("{id}:C1"), "{drc}");
    assert_eq!(off[0]["severity"], "warning", "{drc}");
    assert!(
        off[0]["details"]["fixes"]
            .as_array()
            .is_some_and(|x| !x.is_empty()),
        "{drc}"
    );
}

/// The breakout's findings as agent round 5.D left it: no error, and
/// v33_main off C1/1's centre. C1's and J1's designators, which crossed
/// its outline (ryueda 2.C's `silk_off_board`, #1280), DRC's fixes
/// moved in ryueda 16.B (C1's) or hid (J1's: no room).
fn assert_breakout_silk_only(findings: &Value) {
    let got: Vec<(&Value, &Value)> = findings
        .as_array()
        .unwrap()
        .iter()
        .map(|f| (&f["code"], &f["refs"][0]))
        .collect();
    let id = breakout_board::BOARD;
    assert_eq!(
        got,
        [
            // v33_main runs through C1/1 500 µm off its centre (ryueda
            // 22.B's interchange warning).
            (
                &json!("drc_connect_off_centre"),
                &json!(format!("{id}:track/v33_main"))
            ),
        ],
        "{findings}"
    );
}

/// The breakout's board as agent round 5.D laid it out
/// (`support/breakout_board.rs`), replayed both ways: every part placed,
/// every net routed, no error (one warning: v33_main off C1/1's centre),
/// `check`'s boards section likewise, and the package
/// written without `--allow-errors`.
#[test]
fn the_breakout_board_is_clean_and_exports() {
    let p = Pair::breakout();
    for args in breakout_board::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let id = breakout_board::BOARD;
    let s = p.ok(&["board", "status", id]);
    assert_eq!(s["unplaced"], 0, "{s}");
    assert_eq!(s["nets"]["open"], 0, "{s}");
    // v33_main off C1/1's centre (ryueda 22.B).
    assert_eq!(
        (&s["errors"], &s["warnings"]),
        (&json!(0), &json!(1)),
        "{s}"
    );
    // ryueda 8.A: no copper layer is empty (in2 holds the through vias'
    // and pads' discs), so no board_layer_empty.
    let d = p.ok(&["board", "drc", id]);
    assert_breakout_silk_only(&d["findings"]);
    assert_eq!(d["incomplete"], false, "{d}");
    let (_, v) = p.both_in("board", &["check"]);
    let report = if v["ok"] == true {
        &v["result"]
    } else {
        &v["error"]["details"]["report"]
    };
    let ours = report["boards"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["board"] == format!("board/{id}"))
        .unwrap();
    assert_breakout_silk_only(&ours["findings"]);
    let r = p.ok(&["board", "export", id, "--out", "fab"]);
    assert_eq!(r["allow_errors"], false, "{r}");
    for top in [&p.direct, &p.daemon] {
        let dir = top.join("board/fab");
        let m: Value =
            serde_json::from_str(&fs::read_to_string(dir.join("manifest.json")).unwrap()).unwrap();
        assert_eq!(m["allow_errors"], false, "{m}");
        assert_eq!(m["left_out"], json!([]), "{m}");
        assert!(m["files"].as_array().unwrap().len() >= 14, "{m}");
    }
}

/// The notch board (ryueda 9.A): the breakout's round replayed with a pin
/// header that notches the board, both ways. Nothing is refused, the
/// notch is 0.45 mm clear of J1's pads so DRC finds no new error, and the
/// profile Gerber draws the outline with its notch: 8 corners.
#[test]
fn the_notch_board_cuts_its_outline() {
    let p = Pair::notch();
    for args in breakout_board::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let id = notch_board::BOARD;
    let show = p.ok(&["board", "show", id]);
    assert!(
        !show.to_string().contains("board_footprint_unsupported"),
        "{show}"
    );
    let d = p.ok(&["board", "drc", id]);
    assert_eq!(d["errors"], 0, "{d}");
    assert!(!d.to_string().contains("drc_edge_clearance"), "{d}");
    p.ok(&["board", "export", id, "--out", "fab"]);
    for top in [&p.direct, &p.daemon] {
        let dir = top.join("board/fab");
        let profile = fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .find(|e| e.file_name().to_string_lossy().ends_with("-profile.gm1"))
            .unwrap();
        let text = fs::read_to_string(profile.path()).unwrap();
        // A region's or stroke's every corner is one D01 draw.
        assert_eq!(text.matches("D01*").count(), 8, "{text}");
    }
}

/// `board export --format` (ryueda 9.A): IPC-2581 alone, beside the
/// Gerber package, or refused as an unknown format; the default still
/// writes the Gerber package alone, its manifest saying no `formats`.
/// Both ways, with a fixed time stamp.
#[test]
fn a_board_exports_as_ipc2581_alone_or_beside_gerber() {
    let p = Pair::breakout();
    for args in breakout_board::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let id = breakout_board::BOARD;
    let t = "2026-11-30T00:00:00Z";
    let a = p.ok(&[
        "board",
        "export",
        id,
        "--out",
        "x",
        "--format",
        "ipc2581",
        "--time-stamp",
        t,
    ]);
    let names: Vec<&str> = a["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["breakout.ipc2581.xml", "manifest.json"], "{a}");
    let g = p.ok(&["board", "export", id, "--out", "g"]);
    let gerbers = g["files"].as_array().unwrap().len();
    let both = p.ok(&[
        "board",
        "export",
        id,
        "--out",
        "y",
        "--format",
        "gerber",
        "--format",
        "ipc2581",
        "--time-stamp",
        t,
    ]);
    assert_eq!(
        both["files"].as_array().unwrap().len(),
        gerbers + 1,
        "{both}"
    );
    p.fails(
        &["board", "export", id, "--out", "z", "--format", "odb"],
        "invalid_param",
        1,
    );
    p.fails(
        &[
            "board",
            "export",
            id,
            "--out",
            "z",
            "--format",
            "ipc2581",
            "--time-stamp",
            "2026-11-30",
        ],
        "invalid_param",
        1,
    );
    for top in [&p.direct, &p.daemon] {
        let read = |d: &str| -> Value {
            serde_json::from_str(
                &fs::read_to_string(top.join("board").join(d).join("manifest.json")).unwrap(),
            )
            .unwrap()
        };
        assert_eq!(read("x")["formats"], json!(["ipc2581"]));
        assert!(read("g").get("formats").is_none());
        let xml = fs::read_to_string(top.join("board/x/breakout.ipc2581.xml")).unwrap();
        assert!(xml.contains(&format!("origination=\"{t}\"")));
        let back = ryu_ipc2581::read::read(&xml).unwrap();
        assert!(
            back.components.iter().any(|c| c.0 == "U1"),
            "{:?}",
            back.components
        );
    }
}

/// `board mcad` (ryueda 9.B): the breakout's PCBA document and its one
/// model, both ways; `--check` holds until a part moves, then names it;
/// `--vias` adds the vias' holes.
#[test]
fn a_ryucad_model_leaving_the_repository_is_refused() {
    let p = Pair::breakout();
    p.ok(&[
        "footprint",
        "edit",
        "r_0402",
        "--ops",
        r#"[{"op": "add", "model": null, "ryucad": {"project": "../../../../../../../../../../../../elsewhere", "part": "x", "rev": "working"}}]"#,
    ]);
    for args in breakout_board::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let e = p.fails(
        &["board", "mcad", breakout_board::BOARD, "--out", "m"],
        "model_project_missing",
        1,
    );
    assert_eq!(e["details"]["reason"], "outside", "{e}");
}

#[test]
fn the_breakout_writes_its_pcba() {
    let p = Pair::breakout();
    let model =
        fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/models/box_1x2x3.step"))
            .unwrap();
    for top in [&p.direct, &p.daemon] {
        let dir = top.join("board/library/models");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("box_1x2x3.step"), &model).unwrap();
    }
    p.ok(&[
        "footprint",
        "edit",
        "r_0402",
        "--ops",
        r#"[{"op": "add", "model": null, "path": "library/models/box_1x2x3.step", "rotation": [0, 0, "90 deg"]}]"#,
    ]);
    for args in breakout_board::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let id = breakout_board::BOARD;
    let a = p.ok(&["board", "mcad", id, "--out", "m"]);
    assert_eq!(a["counts"]["models"], 1, "{a}");
    assert!(
        a.get("document").is_none(),
        "the text goes to the file: {a}"
    );
    let b3 = blake3::hash(&model).to_hex().to_string();
    for top in [&p.direct, &p.daemon] {
        let m = top.join("board/m");
        let doc = fs::read(m.join("breakout.pcba.json")).unwrap();
        let d = ryu_mcad::read(&doc).unwrap();
        assert!(d.parts.values().any(|x| !x.models.is_empty()));
        assert!(!d.board.vias);
        assert_eq!(
            fs::read(m.join(format!("models/{b3}.step"))).unwrap(),
            model
        );
    }
    let c = p.ok(&["board", "mcad", id, "--check", "m/breakout.pcba.json"]);
    assert_eq!(c["current"], true, "{c}");
    p.ok(&["board", "place", id, "R1", "--at", "9,8"]);
    let e = p.fails(
        &["board", "mcad", id, "--check", "m/breakout.pcba.json"],
        "mcad_stale",
        1,
    );
    assert!(
        e["details"]["differs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d.as_str().unwrap().starts_with("/parts/")),
        "{e}"
    );
    let v = p.ok(&["board", "mcad", id, "--out", "v", "--vias"]);
    assert!(
        v["counts"]["holes"].as_u64().unwrap() > a["counts"]["holes"].as_u64().unwrap(),
        "{v}"
    );
}

/// The buck made ready for its board (ryueda 7.G): every part has a
/// footprint whose pads all have a pin, every pad has a net, the lint
/// finds no unmapped pad, and +5V, +3V3, GND and PH are in `power`.
/// The RP2040's board as agent round 8.D routed it
/// (`support/rp2040_board.rs`), replayed both ways (design 1036's gate):
/// four layers on `jlc-4l`, GND on `in1` and +3V3 on `in2`, both USB
/// pairs on the top by `board pair`, `qspi` matched to 1 mm, every track
/// by `route`, `pair` or `tune`; every part placed, every net routed,
/// nothing found, and the package written without `--allow-errors`.
/// Release only: in ci.yml's `ci` profile it passed nextest's 300 s on
/// cox-worker-2 (243 s) but not on GitHub's runners; full.yml runs it.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test cli the_rp2040"
)]
fn the_rp2040_board_is_routed_clean_and_exports() {
    use ryueda::board::file::CopperLayer;
    let p = Pair::rp2040();
    let script = rp2040_board::script();
    let verb = |c: &Vec<String>| {
        c.iter()
            .skip(1)
            .take(2)
            .cloned()
            .collect::<Vec<_>>()
            .join(" ")
    };
    // The only waivers: U3's thermal vias in its exposed pad (#1475).
    assert!(!script.iter().any(|c| (verb(c) == "waive"
        || c.get(1).map(String::as_str) == Some("waive"))
        && !c.iter().any(|a| a == "thermal vias in EP, intended")));
    assert!(
        !script
            .iter()
            .any(|c| matches!(verb(c).as_str(), "track add" | "track edit")),
        "a track written by hand"
    );
    assert!(
        script
            .iter()
            .filter(|c| verb(c).starts_with("pair"))
            .count()
            >= 2
    );
    for args in &script {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let id = rp2040_board::BOARD;
    let s = p.ok(&["board", "status", id]);
    assert_eq!(s["unplaced"], 0, "{s}");
    assert_eq!(s["nets"]["open"], 0, "{s}");
    // No error. The only warnings are 22.B's drc_connect_off_centre (#1664,
    // added after the round), each named: Allegro connects a track only at
    // a pad's or via's centre, and round 8.D's tracks touch these off it.
    assert_eq!(s["errors"], 0, "{s}");
    let d = p.ok(&["board", "drc", id]);
    let mut found: Vec<String> = unwaived(&d["findings"])
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            format!(
                "{} {}",
                f["code"].as_str().unwrap(),
                f["message"].as_str().unwrap()
            )
        })
        .collect();
    found.sort();
    let (off, routed): (Vec<String>, Vec<String>) = found
        .into_iter()
        .partition(|f| f.starts_with("drc_connect_off_centre "));
    assert_eq!(off, RP2040_OFF_CENTRE, "{d}");
    // ryueda 16.E's drc_under_part warnings, by part: tracks and vias of
    // nets a part has no pad on, under its courtyard, which the default
    // (`warn`) reports (the coxswain's Task 28 ruling: cause A). None is
    // under a fine-pitch part, which would be an error.
    let (under, routed): (Vec<String>, Vec<String>) = routed
        .into_iter()
        .partition(|f| f.starts_with("drc_under_part "));
    let mut by_part: std::collections::BTreeMap<String, usize> = Default::default();
    for f in unwaived(&d["findings"]).as_array().unwrap() {
        if f["code"] == "drc_under_part" {
            let part = f["details"]["part"].as_str().unwrap();
            *by_part
                .entry(part.rsplit(':').next().unwrap().to_owned())
                .or_default() += 1;
        }
    }
    let by_part: Vec<(&str, usize)> = by_part.iter().map(|(c, n)| (c.as_str(), *n)).collect();
    assert_eq!(by_part, RP2040_UNDER_PART, "{d}");
    assert_eq!(
        under.len(),
        RP2040_UNDER_PART.iter().map(|(_, n)| n).sum::<usize>()
    );
    // ryueda 16.D's copper and SMT pad rules, on by default, find these
    // warnings in round 8.D's routing (the coxswain's Task 22 ruling: no
    // waiver, they stay in `board drc`). 16.F's router is to route them
    // clear (#1883): then this list is empty.
    let mut by_code: std::collections::BTreeMap<String, usize> = Default::default();
    for f in &routed {
        *by_code
            .entry(f.split(' ').next().unwrap().to_owned())
            .or_default() += 1;
    }
    let by_code: Vec<(&str, usize)> = by_code.iter().map(|(c, n)| (c.as_str(), *n)).collect();
    assert_eq!(by_code, RP2040_16D, "{d}");
    assert_eq!(
        s["warnings"],
        RP2040_OFF_CENTRE.len()
            + RP2040_16D.iter().map(|(_, n)| n).sum::<usize>()
            + RP2040_UNDER_PART.iter().map(|(_, n)| n).sum::<usize>(),
        "{s}"
    );
    // And no waiver: the EP's nine thermal vias, waived as drc_via_in_pad
    // under #1475, lie wholly in a pad jlc-4l fills (ryueda 16.A).
    assert_eq!(s.get("waived"), None, "{s}");
    // The pairs' numbers, from the board's own reads.
    for net in ["usb_dp", "n_r5_2"] {
        let z = p.ok(&["board", "impedance", id, "--net", net, "--layer", "top"]);
        assert!(z.to_string().contains("coupled-coated-microstrip"), "{z}");
    }
    let l = p.ok(&["board", "length", id, "--class", "qspi"]);
    assert_eq!(l["nets"].as_array().map(Vec::len), Some(6), "{l}");
    for top in [&p.direct, &p.daemon] {
        let proj = ryueda::project::Project::load(&top.join("board")).unwrap();
        let bid = ryueda::id::Id::parse(id, "board").unwrap();
        let b = &proj.boards[&bid];
        let board = b.board.item.as_ref().unwrap();
        assert_eq!(board.preset, "jlc-4l");
        assert_eq!(
            ryueda::board::stackup::copper_count(&proj.presets, board),
            4
        );
        let pours: Vec<(String, CopperLayer)> = b
            .pours
            .values()
            .map(|l| {
                let x = l.item.as_ref().unwrap();
                (x.net.clone(), x.layer)
            })
            .collect();
        let on = |net: &str, l: CopperLayer| {
            pours
                .iter()
                .any(|(n, x)| n.rsplit([':', '/']).next() == Some(net) && *x == l)
        };
        assert!(on("gnd", CopperLayer::Inner(1)), "GND on in1: {pours:?}");
        assert!(on("v3v3", CopperLayer::Inner(2)), "+3V3 on in2: {pours:?}");
        for t in b.tracks.values() {
            let t = t.item.as_ref().unwrap();
            if ["usb_dp", "usb_dm", "n_r5_2", "n_r6_2"].contains(&t.net.as_str()) {
                assert_eq!(t.layer, CopperLayer::Top, "a USB track off the top: {t:?}");
            }
        }
        let rules = b.rules.as_ref().unwrap().item.as_ref().unwrap();
        // No waivers: the exposed pad's thermal vias were (#1475) until
        // ryueda 16.A's `filled` default on jlc-4l let them in.
        assert!(rules.waivers.is_empty(), "{:?}", rules.waivers.keys());
        let qspi = rules
            .classes
            .iter()
            .find(|(k, _)| k.as_str() == "qspi")
            .map(|(_, r)| r);
        let qspi = serde_json::to_value(qspi.expect("qspi's rules")).unwrap();
        assert_eq!(qspi["length"]["match_nm"], 1_000_000, "{qspi}");
    }
    let r = p.ok(&["board", "export", id, "--out", "fab"]);
    assert_eq!(r["allow_errors"], false, "{r}");
    for top in [&p.direct, &p.daemon] {
        let dir = top.join("board/fab");
        let m: Value =
            serde_json::from_str(&fs::read_to_string(dir.join("manifest.json")).unwrap()).unwrap();
        assert_eq!(m["allow_errors"], false, "{m}");
        assert_eq!(m["left_out"], json!([]), "{m}");
        // Named after the board's name (`pico`), as the buck's are.
        for f in ["copper-in1.g2", "copper-in2.g3"] {
            assert!(dir.join(format!("pico-{f}")).is_file(), "{f}");
        }
    }
}

/// The four warnings 8.D's routed RP2040 carries since ryueda 22.B added
/// The RP2040's warnings under ryueda 16.D's default rules, by code: what
/// 16.F's router is to clear (#1883).
const RP2040_16D: &[(&str, usize)] = &[
    ("copper_acute_angle", 9),
    ("smd_entry", 39),
    ("smd_neck", 2),
    // 29 since ryueda 16.E: the router keeps off parts' courtyards, so
    // r40's search (C2/1 to via/v23) takes a path whose first corner is
    // 127 µm from C2/1; and r207's (D3/2 to via/v3led) bends near D3/2
    // now that v3led sits clear of J6.
    ("smd_to_corner", 29),
    ("smd_to_plane", 4),
];

/// The RP2040's drc_under_part warnings under ryueda 16.E's default
/// (`warn`), by part.
const RP2040_UNDER_PART: &[(&str, usize)] = &[
    ("C3", 2),
    ("J10", 1),
    ("R10", 1),
    ("R5", 1),
    ("SW1", 8),
    ("SW2", 3),
    ("U1", 3),
];

/// `drc_connect_off_centre` (#1664): each by its message, sorted.
const RP2040_OFF_CENTRE: [&str; 4] = [
    "drc_connect_off_centre track r112-0 touches vdosv2vn6l:J7/1 on bottom 762 µm from its centre: connected here and in Altium and KiCad; only a board handed to Allegro needs it at the centre",
    "drc_connect_off_centre track r114-0 touches vdosv2vn6l:C13/1 on top 3257 µm from its centre: connected here and in Altium and KiCad; only a board handed to Allegro needs it at the centre",
    "drc_connect_off_centre track r218-0 touches vdosv2vn6l:J6/6@p6 on top 600 µm from its centre: connected here and in Altium and KiCad; only a board handed to Allegro needs it at the centre",
    "drc_connect_off_centre track r219-0 touches vdosv2vn6l:J6/6@p13 on top 600 µm from its centre: connected here and in Altium and KiCad; only a board handed to Allegro needs it at the centre",
];

/// The RP2040 with its Tag-Connect as agent round 17.D routed it
/// (`support/rp2040_searched.rs`, round `rp2040-searched-2`, design
/// 1358's gate), replayed both ways: planes reached by `board fanout`,
/// routes searched or laid through the agent's waypoints, both USB pairs
/// and the n_r5_2 pair by `board pair` (one USB pair along the bottom to
/// J6 and up by a via pair), `qspi` matched to 1 mm, J11 where it was
/// put, no track by hand, no waiver; every net routed, nothing found, and
/// the package written without `--allow-errors`. Release only, as 8.D's
/// replay.
#[test]
// Recorded under 7c6ef44fb's rules: #1475's via spacing in shoves
// (`RouteWorld::via_floor`) refuses round 2's call 12 (r2-v0 moved to
// 20.95,10.95), and its finished board has 7 `drc_via_in_pad` errors
// on jlc-4l. Ignored until the round is recorded again (#1725).
#[ignore = "recorded under the rules before #1475 (via_floor, drc_via_in_pad); re-record per #1725"]
fn the_rp2040_searched_board_is_routed_clean_and_exports() {
    use ryueda::board::file::CopperLayer;
    let p = Pair::fixture("rp2040-round");
    let script = rp2040_searched::script();
    let verb = |c: &Vec<String>| {
        c.iter()
            .skip(1)
            .take(2)
            .cloned()
            .collect::<Vec<_>>()
            .join(" ")
    };
    assert!(
        !script
            .iter()
            .any(|c| c.get(1).map(String::as_str) == Some("waive"))
    );
    assert!(
        !script
            .iter()
            .any(|c| matches!(verb(c).as_str(), "track add" | "track edit")),
        "a track written by hand"
    );
    assert!(
        script.iter().any(|c| verb(c).starts_with("fanout")),
        "no fanout"
    );
    assert!(
        script
            .iter()
            .filter(|c| verb(c).starts_with("pair"))
            .count()
            >= 2
    );
    for c in script.iter().filter(|c| verb(c).starts_with("place")) {
        for r in ["J11", "J2", "J3", "J4"] {
            assert!(
                !c.iter()
                    .any(|a| a == r || a.contains(&format!("\"ref\":\"{r}\""))),
                "{r} moved: {c:?}"
            );
        }
    }
    let mut searched = 0;
    for args in &script {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let v = p.ok(&args);
        if args.get(1) == Some(&"route") && v.get("searched").is_some() {
            searched += 1;
        }
    }
    assert!(searched >= 1, "no route searched");
    let id = rp2040_searched::BOARD;
    let s = p.ok(&["board", "status", id]);
    assert_eq!(s["unplaced"], 0, "{s}");
    assert_eq!(s["nets"]["open"], 0, "{s}");
    assert_eq!(
        (&s["errors"], &s["warnings"]),
        (&json!(0), &json!(0)),
        "{s}"
    );
    let d = p.ok(&["board", "drc", id]);
    assert_eq!(d["findings"], json!([]), "{d}");
    let l = p.ok(&["board", "length", id, "--class", "qspi"]);
    assert_eq!(l["nets"].as_array().map(Vec::len), Some(6), "{l}");
    for top in [&p.direct, &p.daemon] {
        let proj = ryueda::project::Project::load(&top.join("board")).unwrap();
        let bid = ryueda::id::Id::parse(id, "board").unwrap();
        let b = &proj.boards[&bid];
        let rules = b.rules.as_ref().unwrap().item.as_ref().unwrap();
        assert!(rules.waivers.is_empty(), "{:?}", rules.waivers.keys());
        let pours: Vec<(String, CopperLayer)> = b
            .pours
            .values()
            .map(|l| {
                let x = l.item.as_ref().unwrap();
                (x.net.clone(), x.layer)
            })
            .collect();
        let on = |net: &str, l: CopperLayer| {
            pours
                .iter()
                .any(|(n, x)| n.rsplit([':', '/']).next() == Some(net) && *x == l)
        };
        assert!(on("gnd", CopperLayer::Inner(1)), "GND on in1: {pours:?}");
        assert!(on("v3v3", CopperLayer::Inner(2)), "+3V3 on in2: {pours:?}");
    }
    let r = p.ok(&["board", "export", id, "--out", "fab"]);
    assert_eq!(r["allow_errors"], false, "{r}");
}

/// The RP2040 made ready for its board (ryueda 8.D): every pad of every
/// part has a net or is mechanical, the library lint finds no unmapped
/// pad or pin, the four USB nets are paired at 90 Ω, and the six QSPI
/// nets are in `qspi`.
#[test]
fn the_rp2040_is_ready_for_its_board() {
    let p = Pair::rp2040();
    p.ok(&[
        "board", "create", "Pico", "--design", "pico", "--rect", "52,22", "--preset", "jlc-4l",
        "--id", "b",
    ]);
    // Pads are listed once placed: here every occurrence has its
    // footprint.
    let s = p.ok(&["board", "show", "b"]);
    let occ = s["occurrences"].as_array().unwrap();
    assert_eq!(occ.len(), 53, "{s}");
    assert!(occ.iter().all(|o| o["footprint"].is_string()), "{s}");
    let check = p.ok(&["lib", "check"]).to_string();
    for code in [
        "footprint_pad_unmapped",
        "footprint_pin_unmapped",
        "libcomp_no_footprint",
    ] {
        assert!(!check.contains(code), "{code}: {check}");
    }
    let netlist = p.ok(&["netlist", "pico"]).to_string();
    assert_eq!(
        netlist.matches("\"class\":\"qspi\"").count(),
        6,
        "{netlist}"
    );
    assert_eq!(
        netlist.matches("\"polarity\":\"p\"").count(),
        2,
        "{netlist}"
    );
    assert_eq!(
        netlist.matches("\"polarity\":\"n\"").count(),
        2,
        "{netlist}"
    );
    for net in ["usb_dp", "usb_dm", "n_r5_2", "n_r6_2"] {
        let z = p.ok(&["board", "impedance", "b", "--net", net]);
        assert_eq!(z["target_mohm"], 90_000, "{net}: {z}");
    }
    p.ok(&["board", "delete", "b"]);
}

/// The TC2030-IDC-FP Tag-Connect (ryueda 17.D's round) as transcribed
/// from KiCad 9.0.9: six contact pads on the top copper and mask, four
/// leg holes and three alignment holes unplated, KiCad's keepout of vias
/// and pours over the pads; the library checks it clean.
#[test]
fn the_tag_connect_footprint_is_kicads() {
    let (path, text) = rp2040_parts::tag_connect_footprint();
    assert_eq!(path, "library/footprints/tc2030_idc_fp.json");
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["name"], "Tag-Connect_TC2030-IDC-FP_2x03_P1.27mm_Vertical");
    let pads: Vec<&Value> = v["pads"].as_object().unwrap().values().collect();
    let smd: Vec<&&Value> = pads.iter().filter(|p| p["kind"] == "smd").collect();
    let npth: Vec<&&Value> = pads.iter().filter(|p| p["kind"] == "npth").collect();
    assert_eq!((smd.len(), npth.len(), pads.len()), (6, 7, 13), "{v}");
    for p in &smd {
        assert_eq!(p["shape"]["type"], "circle", "{p}");
        assert_eq!(p["size"], json!([787_000, 787_000]), "{p}");
        assert_eq!(p["layers"], json!(["copper.top", "mask.top"]), "{p}");
    }
    let legs = npth
        .iter()
        .filter(|p| p["drill"]["diameter_nm"] == 2_375_000)
        .count();
    let pins = npth
        .iter()
        .filter(|p| p["drill"]["diameter_nm"] == 991_000)
        .count();
    assert_eq!((legs, pins), (4, 3), "{v}");
    let one = smd.iter().find(|p| p["number"] == "1").unwrap();
    assert_eq!(one["at"], json!([-1_270_000, -635_000]), "{one}");
    let k = &v["keepouts"]["k1"];
    assert_eq!(k["keeps"], json!(["vias", "pours"]), "{v}");
    assert_eq!(k["layers"], json!(["copper.top"]), "{v}");
    // The library reads it clean.
    let p = Pair::rp2040();
    p.write(&format!("board/{path}"), &text);
    let check = p.ok(&["lib", "check"]);
    let ours = check["footprints"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["path"] == path)
        .unwrap_or_else(|| panic!("{check}"));
    assert_eq!(ours["findings"], json!([]), "{ours}");
}

/// J11, the TC2030 (ryueda 17.D), added to the RP2040 after 8.D's
/// script: a six-pin library component on the TC2030 footprint, wired as
/// Tag-Connect's Cortex pinout (+3V3, SWDIO, RUN, SWCLK, GND, pin 6 not
/// connected), the SWD lines shared with J5.
#[test]
fn the_tag_connect_is_in_the_design() {
    let p = Pair::rp2040();
    let (path, text) = rp2040_parts::tag_connect_footprint();
    p.write(&format!("board/{path}"), &text);
    for args in rp2040_parts::tag_connect() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let check = p.ok(&["lib", "check"]).to_string();
    for code in [
        "footprint_pad_unmapped",
        "footprint_pin_unmapped",
        "libcomp_no_footprint",
    ] {
        assert!(!check.contains(code), "{code}: {check}");
    }
    let netlist = p.ok(&["netlist", "pico"]);
    // Each net's ID by the pins on it: `J11/1` …
    let mut on: std::collections::BTreeMap<String, String> = Default::default();
    for n in netlist["nets"].as_array().unwrap() {
        for m in n["members"].as_array().unwrap() {
            let pin = format!(
                "{}/{}",
                m["refdes"].as_str().unwrap(),
                m["number"].as_str().unwrap()
            );
            on.insert(pin, n["id"].as_str().unwrap().to_owned());
        }
    }
    for pin in ["J11/1", "J11/2", "J11/3", "J11/4", "J11/5"] {
        assert!(on.contains_key(pin), "{pin}: {netlist}");
    }
    assert!(!on.contains_key("J11/6"), "{netlist}");
    assert_eq!(on["J11/2"], on["J5/3"], "SWDIO shared with J5: {netlist}");
    assert_eq!(on["J11/5"], on["U1/4"], "GND: {netlist}");
    p.ok(&[
        "board", "create", "Pico", "--design", "pico", "--rect", "52,22", "--preset", "jlc-4l",
        "--id", "b",
    ]);
    let s = p.ok(&["board", "show", "b"]);
    let occ = s["occurrences"].as_array().unwrap();
    assert_eq!(occ.len(), 54, "{s}");
    p.ok(&["board", "delete", "b"]);
}

/// J11 placed for 17.D's round (`rp2040_parts::tag_connect_placed`): on
/// the bottom, the board otherwise 8.D's placed one, DRC finding nothing
/// but the open nets of a board with no copper, and some of J11's holes
/// within 2.5 mm of a QSPI pad of U1 or U3.
#[test]
fn the_tag_connect_crowds_the_qspi_escape() {
    let p = Pair::fixture("rp2040-round");
    let id = rp2040_board::BOARD;
    let s = p.ok(&["board", "status", id]);
    assert_eq!(s["unplaced"], 0, "{s}");
    // A board with no copper fails its check on open nets alone.
    let (_, d) = p.both_in("board", &["board", "drc", id]);
    let findings = d["error"]["details"]["report"]["findings"]
        .as_array()
        .unwrap_or_else(|| panic!("{d}"));
    assert!(!findings.is_empty(), "{d}");
    // Open nets, and (ryueda 16.D) `smd_to_plane` warnings: with no
    // copper yet, no decoupling capacitor's pad reaches a via into its
    // plane.
    for f in findings {
        let code = f["code"].as_str().unwrap();
        assert!(
            code == "net_open" || (code == "smd_to_plane" && f["severity"] == "warning"),
            "only open nets: {f}"
        );
    }
    let show = p.ok(&["board", "show", id]);
    let j11 = show["occurrences"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["refdes"] == "J11")
        .unwrap();
    assert_eq!(j11["placement"]["side"], "bottom", "{j11}");
    let mut crowded = Vec::new();
    for pad in [
        "U1/1", "U1/2", "U1/3", "U1/5", "U1/6", "U1/7", "U3/51", "U3/52", "U3/53", "U3/54",
        "U3/55", "U3/56",
    ] {
        let n = p.ok(&[
            "board", "near", id, pad, "--within", "2.5mm", "--kind", "hole",
        ]);
        for e in n["items"].as_array().unwrap() {
            if e["reference"].as_str().unwrap().contains("J11") {
                crowded.push(format!("{pad}: {}", e["reference"]));
            }
        }
    }
    assert!(
        !crowded.is_empty(),
        "no J11 hole within 2.5 mm of a QSPI pad"
    );
}

/// The RP2040 with its Tag-Connect placed, as 17.D's round starts.
fn searched_round_start() -> Pair {
    Pair::fixture("rp2040-round")
}

/// ryueda 17.D's round (finding 1): route's search and `--candidates`
/// never lay a signal on an inner layer another net's plane pours (GND
/// on in1, +3V3 on in2): a track there cuts the plane, and no one routing
/// would put it there. The round's agent was offered `["in1","top"]` for
/// SWD and gave up on search.
#[test]
fn board_route_search_keeps_off_the_planes() {
    let p = searched_round_start();
    let id = rp2040_board::BOARD;
    for (from, to) in [("U3/24", "J5/1"), ("U3/25", "J5/3"), ("U3/30", "J4/19")] {
        let v = p.ok(&[
            "board",
            "route",
            id,
            "--from",
            from,
            "--to",
            to,
            "--layer",
            "top",
            "--width",
            "0.15",
            "--candidates",
            "3",
        ]);
        let c = v["candidates"].as_array().unwrap();
        assert!(!c.is_empty(), "{from}: {v}");
        for x in c {
            let layers = x["layers"].to_string();
            assert!(
                !layers.contains("in1") && !layers.contains("in2"),
                "{from} to {to} offered a plane layer: {x}"
            );
        }
    }
}

/// ryueda 17.D's round (finding 7): moving a placed part (`at` without
/// `side`, by flag or in `--ops`) keeps its side; the round's agent moved
/// the bottom C10 to the top by leaving `side` out. A new placement is on
/// the top unless asked, as stage 5's are.
#[test]
fn board_place_keeps_a_moved_parts_side() {
    let p = searched_round_start();
    let id = rp2040_board::BOARD;
    let side_of = |r: &str| {
        let show = p.ok(&["board", "show", id]);
        let o = show["occurrences"]
            .as_array()
            .unwrap()
            .iter()
            .find(|o| o["refdes"] == r)
            .cloned()
            .unwrap();
        (o["placement"]["side"].clone(), o["placement"]["at"].clone())
    };
    let (side, at) = side_of("U1");
    assert_eq!(side, "bottom");
    let x = at[0].as_i64().unwrap();
    let y = at[1].as_i64().unwrap();
    let ops = json!([{"ref": "U1", "at": [x, y]}]).to_string();
    let v = p.ok(&["--dry-run", "board", "place", id, "--ops", &ops]);
    assert_eq!(v["placed"][0]["side"], "bottom", "{v}");
    let to = format!("{}mm,{}mm", x as f64 / 1e6, y as f64 / 1e6);
    let v = p.ok(&["--dry-run", "board", "place", id, "U1", "--at", &to]);
    assert_eq!(v["placed"][0]["side"], "bottom", "{v}");
    let v = p.ok(&[
        "--dry-run",
        "board",
        "place",
        id,
        "U1",
        "--at",
        &to,
        "--side",
        "top",
    ]);
    // A top placement's JSON leaves `side` out.
    assert_ne!(v["placed"][0]["side"], "bottom", "{v}");
}

/// ryueda 17.D's round (finding 9): in `--ops`, an end given as a bare
/// "X,Y" string is a point, as the flags take it, never `not_found`
/// against the pads (the round's agent wrote `"to":"7.42,17.45"`).
#[test]
fn board_route_ops_take_a_bare_point_as_an_end() {
    let p = searched_round_start();
    let id = rp2040_board::BOARD;
    let ops = json!({
        "from": "U3/24", "to": "30mm,12mm", "layer": "top", "width": "0.15",
        "steps": [{"through": ["30mm", "11mm"]}, {"via": ["30mm", "12mm"], "to_layer": "bottom"}],
    })
    .to_string();
    let (_, v) = p.both_in("board", &["--dry-run", "board", "route", id, "--ops", &ops]);
    assert_ne!(v["error"]["code"], "not_found", "{v}");
}

/// ryueda 17.D's round (finding 4): a route refused by something names
/// it as `board near` takes it, and says to look there; J11's unplated
/// legs, which the router names `J11/@p5`, are readable by `board near`.
#[test]
fn a_blocked_route_points_at_board_near() {
    let p = searched_round_start();
    let id = rp2040_board::BOARD;
    let n = p.ok(&["board", "near", id, "J11/@p5", "--within", "1mm"]);
    assert!(n["items"].as_array().is_some(), "{n}");
    // Straight across J11's leg on the bottom, strict: refused by it.
    let (code, v) = p.both_in(
        "board",
        &[
            "--dry-run",
            "board",
            "route",
            id,
            "--from",
            "J11/5",
            "--to",
            "J11/1",
            "--layer",
            "bottom",
            "--mode",
            "strict",
        ],
    );
    assert_ne!(code, 0, "{v}");
    if v["error"]["code"] == "route_blocked" && v["error"]["details"]["by"].is_string() {
        let fix = v["error"]["details"]["fix"].as_str().unwrap();
        assert!(fix.contains(&format!("ryueda board near {id} ")), "{v}");
        let by = v["error"]["details"]["by"].as_str().unwrap();
        let item = by.split_once(':').unwrap().1;
        p.ok(&["board", "near", id, item, "--within", "1mm"]);
    }
}

/// ryueda 17.D's round (findings 10 to 12): the usage the round's agent
/// reached for: `board ratsnest --net` repeated, `board describe B REF`,
/// and `find-site --part P --near X,Y` refused saying --near is a part.
#[test]
fn the_rounds_usage_is_taken_or_explained() {
    let p = searched_round_start();
    let id = rp2040_board::BOARD;
    let one = |n: &str| {
        p.ok(&["board", "ratsnest", id, "--net", n])["connections"]
            .as_array()
            .unwrap()
            .len()
    };
    let both = p.ok(&["board", "ratsnest", id, "--net", "swdio", "--net", "swclk"]);
    assert_eq!(
        both["connections"].as_array().unwrap().len(),
        one("swdio") + one("swclk"),
        "{both}"
    );
    let a = p.ok(&["board", "describe", id, "U2"]);
    let b = p.ok(&["board", "describe", id, "--ref", "U2"]);
    assert_eq!(a, b);
    let (_, v) = p.both_in(
        "board",
        &[
            "board",
            "find-site",
            id,
            "--part",
            "R10",
            "--near",
            "28.4,12.8",
        ],
    );
    assert_eq!(v["error"]["code"], "invalid_param", "{v}");
    assert!(
        v["error"]["message"]
            .as_str()
            .unwrap()
            .contains("part or pad"),
        "{v}"
    );
}

/// ryueda 17.D's round 2 (its central finding): a route whose end is on
/// another layer is searched across layers by vias, as design 1358 says,
/// rather than refused up front with "add a via step"; candidates too.
/// The round's agent was refused nine times so (J2/A5 to R3/1, U3/45 to
/// C3/1 …). With --search off or --mode strict it is refused as before.
#[test]
fn board_route_searches_to_an_end_on_another_layer() {
    let p = searched_round_start();
    let id = rp2040_board::BOARD;
    let ask = [
        "board", "route", id, "--from", "J2/A5", "--to", "R3/1", "--layer", "top",
    ];
    let mut cand = ask.to_vec();
    cand.extend(["--candidates", "3"]);
    let v = p.ok(&cand);
    let c = v["candidates"].as_array().unwrap();
    assert!(!c.is_empty(), "{v}");
    assert!(c.iter().all(|x| x["vias"].as_u64() >= Some(1)), "{v}");
    let mut dry = vec!["--dry-run"];
    dry.extend(ask);
    let r = p.ok(&dry);
    assert!(r["searched"].is_object(), "{r}");
    let mut off = dry.clone();
    off.extend(["--search", "off"]);
    let (code, e) = p.both_in("board", &off);
    assert_ne!(code, 0, "{e}");
    assert!(
        e["error"]["message"]
            .as_str()
            .unwrap()
            .contains("add a via step"),
        "{e}"
    );
}

/// ryueda 17.D's round 2: a pair's vias at the default pitch (via plus
/// gap) cut the plane under the other half, so the pair wrote with four
/// `drc_reference_void`s its own vias made and the agent moved them by
/// hand. The certificate refuses a void a write's vias make; the pair
/// widens its default via pitch until its vias void nothing, and keeps
/// a pitch the rules set, refused if it voids.
#[test]
fn a_pairs_vias_never_void_its_reference() {
    let p = searched_round_start();
    let id = rp2040_board::BOARD;
    // 16.B: J8 and J9 here land on R4's and JP6's designators
    // (silk_over_pad); the pair's vias are this test's point, not silk.
    p.ok(&[
        "board",
        "place",
        id,
        "J8",
        "--at",
        "3.8,11.6",
        "--side",
        "bottom",
        "--allow-errors",
    ]);
    p.ok(&[
        "board",
        "place",
        id,
        "J9",
        "--at",
        "3.8,10.0",
        "--side",
        "bottom",
        "--allow-errors",
    ]);
    let ops = r#"{"from":"J8/1,J9/1","to":"J6","layer":"bottom","mode":"strict","id":"up","steps":[{"through":[2900000,10800000]},{"through":[2900000,16979000]},{"through":[31500000,16979000]},{"through":[32480000,17959000]},{"through":[43330000,17959000]},{"through":[43330000,10600000]},{"via":[45150000,10600000],"to_layer":"top"}]}"#;
    let ask = ["board", "pair", id, "usb_dp", "--ops", ops, "--dry-run"];
    let v = p.ok(&ask);
    let added = v["drc"]["added"].as_array().unwrap();
    assert!(
        !added.iter().any(|f| f["code"] == "drc_reference_void"),
        "{v}"
    );
    let at: Vec<&Value> = v["vias"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| &x["via"]["at"])
        .collect();
    assert_eq!(at.len(), 2, "{v}");
    let pitch = (at[0][1].as_i64().unwrap() - at[1][1].as_i64().unwrap()).abs();
    assert!(pitch > 758_000, "{v}");
    assert_eq!(v["via_pitch_nm"]["widened_from"], 758_000, "{v}");
    assert_eq!(v["via_pitch_nm"]["value"], pitch, "{v}");
    // A pitch the rules set is kept: refused, naming the void.
    p.ok(&["board", "rules", "set", id, "pair.via_pitch=0.758mm"]);
    let (code, e) = p.both_in("board", &ask);
    assert_ne!(code, 0, "{e}");
    assert_eq!(e["error"]["code"], "route_blocked", "{e}");
    let findings = e["error"]["details"]["findings"].as_array().unwrap();
    assert!(
        findings.iter().any(|f| f["code"] == "drc_reference_void"
            && f["details"]["by"].as_array().is_some_and(|b| !b.is_empty())),
        "{e}"
    );
}

/// A refused certificate leaves everything as it was (ryueda 21.C,
/// question 2044: the dry run edits the board's kept state in place; a
/// state an update replaced is put back on refusal, one edited in place
/// is carried back by the next check). After a pair the certificate
/// refuses, twice:
/// - every file under both projects is byte for byte what it was;
/// - every read in between (`board drc`, `board show`, `--pads`) answers
///   exactly what it answered before, the daemon's carried check equal to
///   the in-process rebuild;
/// - an undo undoes the write before the refusal (the rules set), never
///   the refused pair, and the check is then what it was before that write;
/// - a write after it answers as the rebuild's.
#[test]
fn a_refused_certificate_leaves_every_answer_and_file_as_before() {
    let p = searched_round_start();
    let id = rp2040_board::BOARD;
    // As in `a_pairs_vias_never_void_its_reference`: J8 and J9 here land
    // on R4's and JP6's designators (silk_over_pad); the certificate is
    // this test's point, not silk.
    p.ok(&[
        "board",
        "place",
        id,
        "J8",
        "--at",
        "3.8,11.6",
        "--side",
        "bottom",
        "--allow-errors",
    ]);
    p.ok(&[
        "board",
        "place",
        id,
        "J9",
        "--at",
        "3.8,10.0",
        "--side",
        "bottom",
        "--allow-errors",
    ]);
    // `board drc` exits 1 on this board's errors: each read is compared
    // whole, its exit code with its answer.
    let drc_before_rules = p.both_in("board", &["board", "drc", id]);
    // A pitch the rules set is kept, so the pair's vias void the plane
    // and the certificate refuses it (as in
    // `a_pairs_vias_never_void_its_reference`).
    p.ok(&["board", "rules", "set", id, "pair.via_pitch=0.758mm"]);
    let reads: [&[&str]; 3] = [
        &["board", "drc", id],
        &["board", "show", id],
        &["board", "show", id, "--pads"],
    ];
    let answers: Vec<(i32, Value)> = reads.iter().map(|a| p.both_in("board", a)).collect();
    let files = (tree(&p.direct), tree(&p.daemon));
    let ops = r#"{"from":"J8/1,J9/1","to":"J6","layer":"bottom","mode":"strict","id":"up","steps":[{"through":[2900000,10800000]},{"through":[2900000,16979000]},{"through":[31500000,16979000]},{"through":[32480000,17959000]},{"through":[43330000,17959000]},{"through":[43330000,10600000]},{"via":[45150000,10600000],"to_layer":"top"}]}"#;
    let ask = ["board", "pair", id, "usb_dp", "--ops", ops];
    for round in 0..2 {
        let e = p.fails(&ask, "route_blocked", 1);
        assert!(
            e["details"]["findings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f["code"] == "drc_reference_void"),
            "round {round}: {e}"
        );
        assert_eq!(
            changed(&files.0, &tree(&p.direct)),
            Vec::<String>::new(),
            "round {round}: in process"
        );
        assert_eq!(
            changed(&files.1, &tree(&p.daemon)),
            Vec::<String>::new(),
            "round {round}: daemon"
        );
        for (a, before) in reads.iter().zip(&answers) {
            assert_eq!(&p.both_in("board", a), before, "round {round}: {a:?}");
        }
    }
    // The daemon's undo takes back the rules set, the last write: the
    // refused pair was never one.
    let (code, u) = p.run_in(&p.daemon, "board", &["undo"]);
    assert_eq!(code, 0, "{u}");
    let d = p.run_in(&p.daemon, "board", &["board", "drc", id]);
    assert_eq!(d, drc_before_rules);
    // The in-process side put back by hand to stay in step, as
    // `board_route_shoves_another_nets_track` does.
    for rel in changed(&tree(&p.direct), &tree(&p.daemon)) {
        let (src, dst) = (p.daemon.join(&rel), p.direct.join(&rel));
        if src.exists() {
            fs::write(&dst, fs::read(&src).unwrap()).unwrap();
        } else {
            fs::remove_file(&dst).unwrap();
        }
    }
    // Now the pair writes (its pitch widened); both ways agree, so the
    // state the refusals left is the one a rebuild makes.
    let v = p.ok(&ask);
    assert!(v["vias"].as_array().is_some_and(|x| x.len() == 2), "{v}");
}

/// `board find-site --part` judges a site as if the part stood there and
/// nowhere else (ryueda 17.D, found making room for J11): with J11 placed
/// badly on the bottom (its holes on U1's pads), every site it answers,
/// placed from J11 unplaced, adds no error but its own open nets; a site
/// isn't excused by the part's present faults, nor by naming only its
/// pads or holes.
#[test]
fn find_site_part_answers_only_sites_clean_on_their_own() {
    let p = Pair::fixture("rp2040-tc-placed");
    let id = rp2040_board::BOARD;
    // 15.A: J11 placed badly on purpose.
    let v = p.ok(&[
        "board",
        "place",
        id,
        "J11",
        "--side",
        "bottom",
        "--at",
        "16,7",
        "--allow-errors",
    ]);
    assert_ne!(v["drc"]["added"], json!([]), "J11 placed badly: {v}");
    let (code, sites) = p.both_in(
        "board",
        &[
            "board",
            "find-site",
            id,
            "--part",
            "J11",
            "--near",
            "U1",
            "--count",
            "8",
        ],
    );
    p.ok(&["board", "unplace", id, "J11"]);
    if code != 0 {
        assert_eq!(sites["error"]["code"], "site_none", "{sites}");
        return;
    }
    for s in sites["result"]["sites"].as_array().unwrap() {
        let at = format!(
            "{},{}",
            s["at"][0].as_i64().unwrap() as f64 / 1e6,
            s["at"][1].as_i64().unwrap() as f64 / 1e6
        );
        let rot = (s["rotation_mdeg"].as_i64().unwrap() / 1000).to_string();
        let v = p.ok(&[
            "--dry-run",
            "board",
            "place",
            id,
            "J11",
            "--side",
            "bottom",
            "--at",
            &at,
            "--rotation",
            &rot,
        ]);
        for f in v["drc"]["added"].as_array().unwrap() {
            assert_eq!(f["code"], "net_open", "site {at} {rot}: {f}");
        }
    }
}

#[test]
fn the_buck_is_ready_for_its_board() {
    let p = Pair::buck();
    p.ok(&[
        "board", "create", "Buck", "--design", "supply", "--rect", "40,30", "--preset", "jlc-4l",
        "--id", "b",
    ]);
    let s = p.ok(&["board", "show", "b"]);
    let occ = s["occurrences"].as_array().unwrap();
    assert_eq!(occ.len(), 20, "{s}");
    assert!(occ.iter().all(|o| o["footprint"].is_string()), "{s}");
    // Every part on a grid, only to count the pads and their nets.
    let ops: Vec<Value> = occ
        .iter()
        .enumerate()
        .map(|(i, o)| {
            json!({"ref": o["refdes"], "at": [format!("{}", 4 + (i % 5) * 8), format!("{}", 4 + (i / 5) * 7)]})
        })
        .collect();
    p.ok(&["board", "place", "b", "--ops", &json!(ops).to_string()]);
    let s = p.ok(&["board", "show", "b", "--pads"]);
    let pads = s["pads"].as_array().unwrap();
    assert_eq!(pads.len(), 46, "{s}");
    assert!(pads.iter().all(|x| x["net"].is_string()), "{s}");
    let check = p.ok(&["lib", "check"]);
    assert!(
        !check.to_string().contains("footprint_pad_unmapped"),
        "{check}"
    );
    let netlist = p.ok(&["netlist", "supply"]).to_string();
    for net in ["+5V", "+3V3", "GND", "PH"] {
        assert!(
            netlist.contains(&format!("\"name\":\"{net}\"")),
            "{net}: {netlist}"
        );
    }
    assert!(
        netlist.matches("\"class\":\"power\"").count() >= 4,
        "{netlist}"
    );
    // A footprint's courtyard spans its pads, wherever its origin is: the
    // header's origin is pad 1 (round 7.G, buck-1 finding 1).
    let h = p.ok(&["footprint", "show", "pinheader_1x02"]);
    let g = &h["footprint"]["graphics"]["g1"];
    assert_eq!(
        (&g["start"], &g["end"]),
        (
            &json!([-1_100_000, 1_100_000]),
            &json!([1_100_000, -3_640_000])
        ),
        "{h}"
    );
    p.ok(&["board", "delete", "b"]);
}

/// `view.show` of a board reference moves a person's window to the board
/// (design 1035): the side the pad is on, a camera framing it, the pad
/// selected. A sheet shown afterwards stops showing the board.
#[test]
fn an_agent_shows_a_person_a_pad_on_the_board() {
    let p = Pair::buck_board();
    let run = |args: &[&str]| p.run_in(&p.daemon, "board", args);
    // A second participant, looking at a sheet.
    let (code, v) = run(&["--as", "person", "view", "set", "--design", "supply"]);
    assert_eq!(code, 0, "{v}");
    let person = v["result"]["participant"].as_str().unwrap().to_owned();
    let view = || run(&["view", "--of", &person]).1["result"]["view"].clone();
    assert!(view()["board"].is_null());
    // By the board's name; the view and selection name it by ID.
    let (code, shown) = run(&["view", "show", "buck:U1/1", "--for", &person]);
    assert_eq!(code, 0, "{shown}");
    assert_eq!(shown["result"]["shown"], json!([person]));
    let v = view();
    assert_eq!(v["board"]["id"], buck_board::BOARD, "{v}");
    assert_eq!(v["board"]["side"], "top");
    assert!(v["board"]["camera"]["zoom_nm_per_pt"].as_i64().unwrap() > 0);
    // The sheet stays, for when the board is left.
    assert_eq!(v["design"], "supply", "{v}");
    let (_, sel) = run(&["selection", "--of", &person]);
    assert_eq!(
        sel["result"]["selection"],
        json!([format!("{}:U1/1", buck_board::BOARD)])
    );
    // A part: its own box, or its pads'.
    let (code, part) = run(&[
        "view",
        "show",
        &format!("{}:U1", buck_board::BOARD),
        "--for",
        &person,
    ]);
    assert_eq!(code, 0, "{part}");
    let pad = &shown["result"]["box"];
    let whole = &part["result"]["box"];
    assert!(whole[0][0].as_i64() <= pad[0][0].as_i64(), "{whole} {pad}");
    assert!(whole[1][0].as_i64() >= pad[1][0].as_i64(), "{whole} {pad}");
    let (code, gone) = run(&[
        "view",
        "show",
        &format!("{}:Q99", buck_board::BOARD),
        "--for",
        &person,
    ]);
    assert_eq!(code, 1, "{gone}");
    assert_eq!(gone["error"]["code"], "board_reference_not_found");
    assert_eq!(gone["error"]["details"]["board"], buck_board::BOARD);
    // A prefix that is no board is a sheet reference.
    assert_eq!(
        run(&["view", "show", "nope:U1"]).1["error"]["code"],
        "ref_unresolved"
    );
    // A person's pick on the board: selected by the board's ID, kept
    // over a write that leaves it drawn; a reference the board doesn't
    // draw is refused.
    let (code, v) = run(&["--as", "person", "select", "buck:U1/1"]);
    assert_eq!(code, 0, "{v}");
    let pad = format!("{}:U1/1", buck_board::BOARD);
    assert_eq!(v["result"]["selection"], json!([pad]), "{v}");
    let (code, v) = run(&["board", "place", "buck", "C1", "--at", "5.3,11.7"]);
    assert_eq!(code, 0, "{v}");
    let (_, sel) = run(&["selection", "--of", &person]);
    assert_eq!(sel["result"]["selection"], json!([pad]), "{sel}");
    let (code, v) = run(&[
        "--as",
        "person",
        "select",
        &format!("{}:Q99", buck_board::BOARD),
    ]);
    assert_eq!(code, 1, "{v}");
    assert_eq!(v["error"]["code"], "board_reference_not_found", "{v}");
    // A net picked on the board (Alt): `<board>:net:<name>`, selectable
    // while something on the board claims the net, kept over a write,
    // and shown by every owner on it.
    let (code, v) = run(&["--as", "person", "select", "buck:net:rail:gnd"]);
    assert_eq!(code, 0, "{v}");
    let gnd = format!("{}:net:rail:gnd", buck_board::BOARD);
    assert_eq!(v["result"]["selection"], json!([gnd]), "{v}");
    // Not 11.8: there C1/2 lies 50 µm from a ground via, under 16.A's
    // same-net spacing, and the write would be refused (#1565).
    let (code, v) = run(&["board", "place", "buck", "C1", "--at", "5.3,11.5"]);
    assert_eq!(code, 0, "{v}");
    let (_, sel) = run(&["selection", "--of", &person]);
    assert_eq!(sel["result"]["selection"], json!([gnd]), "{sel}");
    let (code, net) = run(&["view", "show", &gnd, "--for", &person]);
    assert_eq!(code, 0, "{net}");
    let (b, u1) = (&net["result"]["box"], &shown["result"]["box"]);
    assert!(
        b[0][0].as_i64() <= u1[0][0].as_i64() && b[1][0].as_i64() >= u1[1][0].as_i64(),
        "gnd's pours cover U1/1: {b} {u1}"
    );
    let (code, v) = run(&["--as", "person", "select", "buck:net:nope"]);
    assert_eq!(code, 1, "{v}");
    assert_eq!(v["error"]["code"], "board_reference_not_found", "{v}");
    // A query sets the selection to every match (ryueda 19.C).
    let (code, v) = run(&[
        "--as", "person", "select", "--query", "kind=via", "--board", "buck",
    ]);
    assert_eq!(code, 0, "{v}");
    let sel = v["result"]["selection"].as_array().unwrap().clone();
    assert!(!sel.is_empty(), "{v}");
    assert!(
        sel.iter().all(|r| r
            .as_str()
            .unwrap()
            .starts_with(&format!("{}:via/", buck_board::BOARD))),
        "{v}"
    );
    let (code, v) = run(&[
        "--as",
        "person",
        "select",
        "--query",
        "kind=smd_pad part=U1",
        "--board",
        "buck",
        "--add",
    ]);
    assert_eq!(code, 0, "{v}");
    assert!(
        v["result"]["selection"].as_array().unwrap().len() > sel.len(),
        "{v}"
    );
    let (code, v) = run(&[
        "--as", "person", "select", "--query", "kind=via", "--board", "buck", "--remove",
    ]);
    assert_eq!(code, 0, "{v}");
    assert!(
        v["result"]["selection"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r.as_str().unwrap().contains(":U1/")),
        "{v}"
    );
    let (code, v) = run(&["--as", "person", "select", "--query", "kind=via"]);
    assert_eq!(
        (code, v["error"]["code"].as_str()),
        (2, Some("usage")),
        "{v}"
    );
    // A sheet shown afterwards clears the board.
    let (code, v) = run(&["view", "show", "buck/u1", "--for", &person]);
    assert_eq!(code, 0, "{v}");
    assert!(view()["board"].is_null());
}

/// The buck's board as ryueda-app draws it, alike in process and through
/// the daemon: its four copper layers, and owners sent without polygons
/// once their hashes are held.
#[test]
fn the_buck_boards_scene_both_ways() {
    let p = Pair::buck_board();
    let sc = p.ok(&["board", "scene", "buck"]);
    assert_eq!(sc["name"], "buck", "{sc}");
    assert_eq!(sc["copper"].as_array().unwrap().len(), 4, "{sc}");
    let owners = sc["owners"].as_array().unwrap();
    assert!(!owners.is_empty());
    assert!(owners.iter().all(|o| o.get("layers").is_some()));
    let mut args = vec!["board".to_string(), "scene".into(), "buck".into()];
    for o in owners {
        args.push("--have".into());
        args.push(o["hash"].as_str().unwrap().to_owned());
    }
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let lean = p.ok(&args);
    let lean_owners = lean["owners"].as_array().unwrap();
    assert_eq!(lean_owners.len(), owners.len());
    assert!(
        lean_owners.iter().all(|o| o.get("layers").is_none()),
        "{lean}"
    );
    let top = p.ok(&["board", "scene", "buck", "--layer", "copper.top"]);
    assert!(
        top["layers"]
            .as_array()
            .unwrap()
            .iter()
            .all(|l| l["name"] == "copper.top"),
        "{top}"
    );
    // Binary planes, both ways: the same bytes, read back to the JSON
    // answer's polygons.
    let bin = p.ok(&[
        "board",
        "scene",
        "buck",
        "--planes",
        "binary",
        "--out",
        "planes.bin",
    ]);
    assert_eq!(
        bin["binary"]["encoding"],
        ryueda::board::scene::PLANES,
        "{bin}"
    );
    assert_eq!(bin["token"], sc["token"]);
    let bytes = fs::read(p.daemon.join("board/planes.bin")).unwrap();
    assert_eq!(bytes, fs::read(p.direct.join("board/planes.bin")).unwrap());
    let names: Vec<Vec<String>> = bin["owners"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| serde_json::from_value(o["layers"].clone()).unwrap())
        .collect();
    let got = ryueda::board::scene::decode_planes(&bytes, &names).expect("every byte read");
    let want: Vec<ryueda::board::scene::OwnerPlanes> = owners
        .iter()
        .map(|o| {
            o["layers"]
                .as_object()
                .unwrap()
                .iter()
                .map(|(l, ps)| (l.clone(), serde_json::from_value(ps.clone()).unwrap()))
                .collect()
        })
        .collect();
    assert_eq!(got, want);
    p.fails(
        &["board", "scene", "buck", "--planes", "binary"],
        "usage",
        2,
    );
    // Since the first answer's token, through the warm daemon: nothing
    // moved, nothing sent; with --have too, refused.
    let token = sc["token"].as_str().unwrap();
    let (code, delta) = p.run_in(
        &p.daemon,
        "board",
        &["board", "scene", "buck", "--since", token],
    );
    assert_eq!(code, 0, "{delta}");
    let delta = &delta["result"];
    assert_eq!(delta["since"], token, "{delta}");
    assert_eq!(delta["owners"], json!([]), "{delta}");
    assert_eq!(delta["removed"], json!([]), "{delta}");
    let have = owners[0]["hash"].as_str().unwrap();
    p.fails(
        &["board", "scene", "buck", "--since", token, "--have", have],
        "invalid_param",
        1,
    );
}
/// The buck's board as agent round 7.G laid it out
/// (`support/buck_board.rs`), replayed both ways: four layers on
/// `jlc-4l`, a GND plane on `in1`, pours of +5V, PH and +3V3 on an outer
/// layer, `power`'s own width and clearance, R8, R9 and C7 placed near
/// and J4 on an edge, no waiver; every part placed, every net routed,
/// nothing found, and the package written without `--allow-errors`.
impl Pair {
    /// The buck's board with BOOT and PH paired at 90 Ω (they meet at C7
    /// and U1), PH out of the `power` class (whose 1 mm width would make
    /// the pair 1 mm wide), and BOOT's track deleted (ryueda 8.C).
    fn buck_paired() -> Pair {
        let p = Pair::buck_board();
        p.ok(&[
            "net",
            "edit",
            "buck/boot",
            "--pair-with",
            "ph",
            "--polarity",
            "p",
            "--impedance",
            "90 Ohm",
        ]);
        p.ok(&[
            "net",
            "edit",
            "buck/ph",
            "--impedance",
            "90 Ohm",
            "--class",
            "",
        ]);
        p.ok(&["board", "track", "delete", buck_board::BOARD, "bjp6knfuuh"]);
        p
    }
}

/// `board pair`'s waypoints on the buck: down from C7, the pads at U1
/// too far apart for a midpoint (its exposed pad lies between them).
const BUCK_PAIR: &[&str] = &[
    "--from",
    "C7",
    "--to",
    "U1",
    "--through",
    "14,11.7",
    "--through",
    "14,11.1",
];

/// A route whose via lands on another net's copper joins the two: no
/// clearance finding names the via (they're one island), only a
/// connectivity error (`net_short`, `net_claim_mismatch`) whose
/// references are the other net's items. The certificate refuses it all
/// the same (ryueda 8.D, round 1's finding 1: eight such routes were
/// written).
#[test]
fn a_route_that_shorts_two_nets_is_refused() {
    let p = Pair::buck_board();
    let id = buck_board::BOARD;
    // Another net's stub on the bottom, under the via the route ends on:
    // the legs (on the top) never touch it, only the via's barrel does,
    // as in round 1's calls 311 to 349.
    p.ok(&[
        "board",
        "track",
        "add",
        id,
        "--net",
        "ss",
        "--layer",
        "bottom",
        "--path",
        "20.225,3.6",
        "20.225,3.0",
        "--id",
        "stub",
    ]);
    let args = [
        "board",
        "route",
        id,
        "--net",
        "n_r7_1",
        "--from",
        "R8/2",
        "--to",
        "20.225,3.6",
        "--layer",
        "top",
        "--via",
        "20.225,3.6",
        "--to-layer",
        "bottom",
        "--corners",
        "any",
        "--mode",
        "strict",
    ];
    let (_, v) = p.both_in("board", &args);
    assert_eq!(v["ok"], false, "the route was written: {v}");
    assert_eq!(v["error"]["code"], "route_blocked", "{v}");
    // The stub itself is copper reaching none of ss's pads (#1388): the
    // board's one error, and nothing the refused route wrote. U1's thermal
    // vias lie wholly in its exposed pad, which jlc-4l fills (ryueda 16.A).
    let (_, s) = p.both_in("board", &["board", "drc", id]);
    for code in ["net_short", "net_claim_mismatch"] {
        assert!(!s.to_string().contains(code), "nothing written: {s}");
    }
    assert_eq!(
        s["error"]["details"]["report"]["by_code"],
        // Its two open ends are 16.D's antennae, warnings beside the
        // dangling error. (The off-centre warning this once counted was the
        // buck's GND track from U1/7, which 16.D deleted.)
        json!({"copper_antenna": 2, "copper_dangling": 1}),
        "{s}"
    );
}

/// `keepout add --ops` refuses a key it doesn't know rather than drop it
/// (ryueda 8.D, round 1's finding 7: `layers` for `layer` wrote a
/// keepout on every layer).
#[test]
fn a_keepouts_unknown_key_is_refused() {
    let p = Pair::breakout();
    p.ok(&[
        "board", "create", "B", "--design", "board", "--rect", "20,20", "--id", "b",
    ]);
    let ops = r#"[{"rect":[1,1,2,2],"keep":["vias"],"layers":["top"]}]"#;
    let e = p.fails(
        &["board", "keepout", "add", "b", "--ops", ops],
        "invalid_param",
        1,
    );
    // ryueda 15.C: the typed read refuses it, pointing at it with the keys.
    assert_eq!(e["details"]["pointer"], "/ops/0/layers", "{e}");
    assert!(
        e["details"]["known"]
            .as_array()
            .unwrap()
            .contains(&json!("layer")),
        "{e}"
    );
    let ops = r#"[{"rect":[1,1,2,2],"keep":["vias"],"layer":["top"]}]"#;
    p.ok(&["board", "keepout", "add", "b", "--ops", ops]);
}

/// A route starts at a point on a track (`track/<id>@X,Y`, design 1036's
/// anchor), from the CLI and in `--ops` alike (ryueda 8.D, round 1's
/// finding 5: the CLI took the comma for a point, and `--ops` wanted
/// `[x, y]`).
#[test]
fn a_route_starts_at_a_point_on_a_track() {
    let p = Pair::buck_board();
    let id = buck_board::BOARD;
    p.ok(&["board", "track", "delete", id, "m4nmut3ikf"]);
    // A first leg, R8/2 to R7/1, named rq-0.
    p.ok(&[
        "board",
        "route",
        id,
        "--net",
        "n_r7_1",
        "--connection",
        "ratsnest:n_r7_1:0",
        "--mode",
        "walkaround",
        "--id",
        "rq",
    ]);
    let flag = p.ok(&[
        "board",
        "route",
        id,
        "--net",
        "n_r7_1",
        "--from",
        "track/rq-0@20.9,4.8",
        "--to",
        "20.9,3.9",
        "--layer",
        "top",
        "--mode",
        "walkaround",
        "--dry-run",
    ]);
    let ops = serde_json::json!({
        "net": "n_r7_1", "from": "track/rq-0@20.9,4.8", "to": [20_900_000, 3_900_000],
        "layer": "top", "mode": "walkaround",
    })
    .to_string();
    let by_ops = p.ok(&["board", "route", id, "--ops", &ops, "--dry-run"]);
    let bodies = |v: &Value| -> Vec<Value> {
        v["tracks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["track"].clone())
            .collect()
    };
    assert_eq!(bodies(&flag), bodies(&by_ops));
    assert_eq!(
        bodies(&flag)[0]["points"][0],
        serde_json::json!([20_900_000, 4_800_000]),
        "{flag}"
    );
}

/// The RP2040's USB-C receptacle meets jlc-4l's 200 µm hole clearance on
/// its own: its outer GND pads, as transcribed, keep clear of its own
/// locating pegs (ryueda 8.D, round 1's finding 9; the owner: "a drc is a
/// drc", so the footprint passes, DRC isn't relaxed).
#[test]
fn the_usb_c_footprint_keeps_its_own_hole_clearance() {
    let p = Pair::rp2040();
    p.ok(&[
        "board", "create", "Pico", "--design", "pico", "--rect", "52,22", "--preset", "jlc-4l",
        "--id", "b",
    ]);
    p.ok(&[
        "board",
        "place",
        "b",
        "J2",
        "--at",
        "3,11",
        "--rotation",
        "270",
    ]);
    let (_, v) = p.both_in("board", &["board", "drc", "b"]);
    let d = &v["error"]["details"]["report"];
    let bad: Vec<&Value> = d["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["code"] == "drc_hole_clearance")
        .collect();
    assert!(bad.is_empty(), "{bad:?}");
}

/// ryueda 16.C (#1549): a scoped clearance on pours is filled, not only
/// judged: the fill clears other nets' copper by it, so DRC finds no
/// clearance fault between the pour and them.
#[test]
fn a_scoped_pour_clearance_is_filled() {
    let p = Pair::breakout();
    for args in breakout_board::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let id = breakout_board::BOARD;
    let clearance = |p: &Pair| -> Vec<Value> {
        let drc = p.run_in(&p.direct, "board", &["board", "drc", id]).1;
        let report = if drc["ok"] == true {
            drc["result"].clone()
        } else {
            drc["error"]["details"]["report"].clone()
        };
        report["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| {
                f["code"] == "drc_clearance"
                    && f["refs"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|r| r.as_str().is_some_and(|r| r.contains(":pour/g")))
            })
            .cloned()
            .collect()
    };
    p.ok(&[
        "board",
        "pour",
        "add",
        id,
        "--net",
        "rail:gnd",
        "--layer",
        "top",
        "--whole",
        "--id",
        "g",
        "--allow-errors",
    ]);
    assert!(clearance(&p).is_empty());
    p.ok(&[
        "board",
        "rules",
        "add",
        id,
        "wide",
        "--scope",
        r#"{"kind":"pour"}"#,
        "--priority",
        "1",
        "clearance=0.5mm",
    ]);
    assert!(clearance(&p).is_empty(), "{:?}", clearance(&p));
    // And it is the rule DRC holds the pour to: 0.5 mm, the rule's.
    p.ok(&[
        "board",
        "rules",
        "add",
        id,
        "plane",
        "--scope",
        r#"{"kind":"plane"}"#,
        "--priority",
        "2",
        "plane_clearance=0.6mm",
    ]);
    assert!(clearance(&p).is_empty(), "{:?}", clearance(&p));
}

/// ryueda 16.C: a pour states its spokes, their angle, and `connect none`;
/// out-of-range values are refused as parameters.
#[test]
fn a_pour_states_its_spokes_angle_and_none() {
    let p = Pair::breakout();
    for args in breakout_board::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let id = breakout_board::BOARD;
    p.ok(&[
        "board",
        "pour",
        "add",
        id,
        "--net",
        "rail:gnd",
        "--layer",
        "bottom",
        "--whole",
        "--spokes",
        "2",
        "--spoke-angle",
        "45",
        "--id",
        "g",
        "--allow-errors",
    ]);
    let file = || -> Value {
        serde_json::from_str(
            &fs::read_to_string(p.direct.join(format!("board/boards/{id}/pours/g.json"))).unwrap(),
        )
        .unwrap()
    };
    let f = file();
    assert_eq!(
        (&f["spokes"], &f["spoke_angle"]),
        (&json!(2), &json!(45)),
        "{f}"
    );
    p.ok(&[
        "board",
        "pour",
        "edit",
        id,
        "g",
        "--connect",
        "none",
        "--allow-errors",
    ]);
    assert_eq!(file()["connect"], "none");
    p.fails(
        &["board", "pour", "edit", id, "g", "--spokes", "5"],
        "invalid_param",
        1,
    );
    p.fails(
        &["board", "pour", "edit", id, "g", "--spoke-angle", "30"],
        "invalid_param",
        1,
    );
}

/// A pour keeps the hole clearance from a footprint's unplated holes on
/// every copper layer (ryueda 8.D, round 1's finding 4: the in1 plane
/// filled over the USB-C receptacle's two locating pegs).
#[test]
fn a_pour_clears_a_footprints_unplated_holes() {
    let p = Pair::rp2040();
    p.ok(&[
        "board", "create", "Pico", "--design", "pico", "--rect", "52,22", "--preset", "jlc-4l",
        "--id", "b",
    ]);
    p.ok(&[
        "board",
        "place",
        "b",
        "J2",
        "--at",
        "3,11",
        "--rotation",
        "270",
    ]);
    p.ok(&[
        "board", "pour", "add", "b", "--net", "rail:gnd", "--layer", "in1", "--whole", "--id", "g",
    ]);
    // The board has other errors (unplaced parts): DRC's report comes
    // with `check_failed`.
    let (_, v) = p.both_in("board", &["board", "drc", "b"]);
    let d = &v["error"]["details"]["report"];
    let bad: Vec<&Value> = d["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| {
            f["code"] == "drc_hole_clearance"
                && f["refs"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|r| r == "b:pour/g")
        })
        .collect();
    assert!(bad.is_empty(), "{bad:?}");
}

/// A pair's end names a pad per half (ryueda 8.D, round 1): the RP2040's
/// USB-C has two pads of each half (J2/A6 and B6 for D+, A7 and B7 for D-)
/// and its halves end on two series resistors (R5, R6). A part or one pad
/// that leaves a half ambiguous is refused, naming the per-half form.
#[test]
fn a_pair_takes_a_pad_per_half_at_each_end() {
    let p = Pair::rp2040();
    p.ok(&[
        "board", "create", "Pico", "--design", "pico", "--rect", "52,22", "--preset", "jlc-4l",
        "--id", "b",
    ]);
    // J2's pads run B6, A7, A6, B7 (D+, D-, D+, D-) down x = 6.68; R5/1
    // (D+) above R6/1 (D-), so D+ is above D- at both ends.
    p.ok(&[
        "board",
        "place",
        "b",
        "J2",
        "--at",
        "3,11",
        "--rotation",
        "270",
    ]);
    p.ok(&["board", "place", "b", "R5", "--at", "10,11.6"]);
    // 16.B: R6's designator, over R5's pads there, takes DRC's first fix.
    p.ok(&[
        "board",
        "place",
        "b",
        "R6",
        "--at",
        "10,10.4",
        "--ref-at",
        "0,-1.245001",
        "--ref-rotation",
        "0",
    ]);
    for from in ["J2", "J2/B6"] {
        let e = p.fails(
            &[
                "board",
                "pair",
                "b",
                "usb_dp",
                "--from",
                from,
                "--to",
                "R5/1,R6/1",
                "--dry-run",
            ],
            "invalid_param",
            1,
        );
        assert!(
            e["message"]
                .as_str()
                .unwrap()
                .contains("name one pad per half"),
            "{from}: {e}"
        );
    }
    let v = p.ok(&[
        "board",
        "pair",
        "b",
        "usb_dp",
        "--from",
        "J2/A6,J2/A7",
        "--to",
        "R5/1,R6/1",
        "--dry-run",
    ]);
    assert_eq!(v["dry_run"], true, "{v}");
    let nets: std::collections::BTreeSet<&str> = v["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["track"]["net"].as_str().unwrap())
        .collect();
    assert_eq!(
        nets,
        std::collections::BTreeSet::from(["usb_dp", "usb_dm"]),
        "{v}"
    );
}

/// 8.C's form, one pad naming its part (`--from C7/1`), answers as the
/// part does: the single-pad form is unchanged by 8.D's per-half pads.
#[test]
fn a_pairs_single_pad_end_is_its_part_as_before() {
    let p = Pair::buck_paired();
    let id = buck_board::BOARD;
    let ask = |from: &str| {
        let mut args = vec!["board", "pair", id, "boot", "--from", from];
        args.extend(&BUCK_PAIR[2..]);
        args.push("--dry-run");
        let v = p.ok(&args);
        // Fresh IDs each time: the copper, not its names.
        let bodies = |k: &str, body: &str| -> Vec<Value> {
            v[k].as_array()
                .unwrap()
                .iter()
                .map(|t| t[body].clone())
                .collect()
        };
        (bodies("tracks", "track"), bodies("vias", "via"))
    };
    assert_eq!(ask("C7/1"), ask("C7"));
}

/// `--id P` names a route's tracks P-0, P-1 … and its vias P-v0 … in the
/// answer's order with no gaps, so a fixture can pin what a route without
/// `--id` was answered (ryueda 8.D). A via on the start pad leaves the
/// first run empty.
#[test]
fn routed_ids_are_numbered_without_gaps() {
    let p = Pair::buck_board();
    let id = buck_board::BOARD;
    p.ok(&["board", "track", "delete", id, "m4nmut3ikf"]);
    // Its vias land on pad centres, so the process must fill vias in
    // pads (#1475): jlc-4l's copy that does.
    p.ok(&["preset", "create", "jlc-4l-vip", "--from", "jlc-4l"]);
    p.ok(&["preset", "edit", "jlc-4l-vip", "via_in_pad=true"]);
    p.ok(&["board", "edit", id, "--preset", "jlc-4l-vip"]);
    let pads = p.ok(&["board", "show", id, "--pads"]);
    let centre = |pad: &str| {
        let at = pads["pads"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["reference"] == format!("{id}:{pad}"))
            .map(|x| x["at"].clone())
            .unwrap_or_else(|| panic!("{pad}: {pads}"));
        let mm = |v: &Value| v.as_i64().unwrap() as f64 / 1e6;
        format!("{},{}", mm(&at[0]), mm(&at[1]))
    };
    // Down to the bottom on R8/2 and up again on R7/1: the first and last
    // runs are empty.
    let (down, up) = (centre("R8/2"), centre("R7/1"));
    let v = p.ok(&[
        "board",
        "route",
        id,
        "--net",
        "n_r7_1",
        "--from",
        "R8/2",
        "--to",
        "R7/1",
        "--layer",
        "top",
        "--via",
        &down,
        "--to-layer",
        "bottom",
        "--via",
        &up,
        "--to-layer",
        "top",
        "--mode",
        "walkaround",
        "--id",
        "rq",
    ]);
    let tracks: Vec<&str> = v["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_str().unwrap())
        .collect();
    let want: Vec<String> = (0..tracks.len()).map(|k| format!("rq-{k}")).collect();
    assert_eq!(tracks, want, "{v}");
    let vias: Vec<&str> = v["vias"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_str().unwrap())
        .collect();
    let want: Vec<String> = (0..vias.len()).map(|k| format!("rq-v{k}")).collect();
    assert_eq!(vias, want, "{v}");
}

/// A board on a project preset reads that preset's stackup when it has
/// none of its own (#1617): one created on it routes on in1, and the
/// buck's file named onto it by hand keeps its in1 pour.
#[test]
fn a_board_on_a_project_preset_reads_its_stackup() {
    let p = Pair::buck_board();
    let id = buck_board::BOARD;
    p.ok(&["preset", "create", "jlc-4l-vip", "--from", "jlc-4l"]);
    p.ok(&[
        "board",
        "create",
        "--design",
        "supply",
        "--preset",
        "jlc-4l-vip",
        "--rect",
        "20,20",
        "second",
        "--id",
        "second",
    ]);
    p.ok(&[
        "board", "track", "add", "second", "--net", "n_r7_1", "--layer", "in1", "--path", "2,2",
        "8,2", "--id", "t1",
    ]);
    // The buck's own board file, its preset named by hand (it has no
    // stackup of its own): its GND pour on in1 still reads.
    let rel = format!("board/boards/{id}/board.json");
    let mut file: Value =
        serde_json::from_str(&fs::read_to_string(p.direct.join(&rel)).unwrap()).unwrap();
    assert!(file.get("stackup").is_none(), "{file}");
    file["preset"] = json!("jlc-4l-vip");
    p.write(&rel, &serde_json::to_string_pretty(&file).unwrap());
    // The second board's parts are unplaced, so `check` fails; what
    // matters is that no file of the buck is a layer it doesn't have.
    let (_, check) = p.both_in("board", &["check"]);
    assert!(
        !check.to_string().contains("board_layer_not_found"),
        "the in1 pour reads on the project preset: {check}"
    );
    let show = p.ok(&["board", "show", id, "--pours"]);
    let gnd = show["pours"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == "gnd_in1")
        .unwrap_or_else(|| panic!("the in1 pour: {show}"));
    assert_eq!(gnd["layer"], "copper.in1", "{gnd}");
}

/// A via step onto an inner layer on a preset that makes only through
/// vias places a through via, and the route goes on on that layer
/// (#1264: round rp2040-2 was refused "would be blind or buried" and
/// added each via and leg by hand).
#[test]
fn a_via_step_onto_an_inner_layer_is_a_through_via_on_jlc_4l() {
    let p = Pair::buck_board();
    let id = buck_board::BOARD;
    p.ok(&["board", "track", "delete", id, "m4nmut3ikf"]);
    // Its vias land on pad centres, so the process must fill vias in
    // pads (#1475): jlc-4l's copy that does.
    p.ok(&["preset", "create", "jlc-4l-vip", "--from", "jlc-4l"]);
    p.ok(&["preset", "edit", "jlc-4l-vip", "via_in_pad=true"]);
    p.ok(&["board", "edit", id, "--preset", "jlc-4l-vip"]);
    let pads = p.ok(&["board", "show", id, "--pads"]);
    let centre = |pad: &str| {
        let at = pads["pads"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["reference"] == format!("{id}:{pad}"))
            .map(|x| x["at"].clone())
            .unwrap_or_else(|| panic!("{pad}: {pads}"));
        let mm = |v: &Value| v.as_i64().unwrap() as f64 / 1e6;
        format!("{},{}", mm(&at[0]), mm(&at[1]))
    };
    let (down, up) = (centre("R8/2"), centre("R7/1"));
    let v = p.ok(&[
        "board",
        "route",
        id,
        "--net",
        "n_r7_1",
        "--from",
        "R8/2",
        "--to",
        "R7/1",
        "--layer",
        "top",
        "--via",
        &down,
        "--to-layer",
        "in2",
        "--via",
        &up,
        "--to-layer",
        "top",
        "--mode",
        "walkaround",
        "--id",
        "rin",
    ]);
    let vias = v["vias"].as_array().unwrap();
    assert_eq!(vias.len(), 2, "{v}");
    for x in vias {
        // A through via's file names no span.
        assert!(x["via"].get("from").is_none(), "{v}");
        assert!(x["via"].get("to").is_none(), "{v}");
    }
    let layers: Vec<&str> = v["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["track"]["layer"].as_str().unwrap())
        .collect();
    assert!(layers.contains(&"in2"), "the route goes on on in2: {v}");
    assert!(
        !v["drc"]["added"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["code"] == "drc_via_span"),
        "{v}"
    );
}

#[test]
fn a_pair_is_routed_coupled_with_its_fan_outs() {
    let p = Pair::buck_paired();
    let id = buck_board::BOARD;
    let mut args = vec!["board", "pair", id, "boot"];
    args.extend(BUCK_PAIR);
    let dry = {
        let mut a = args.clone();
        a.push("--dry-run");
        p.ok(&a)
    };
    assert_eq!(dry["dry_run"], true, "{dry}");
    let v = p.ok(&args);
    let tracks = v["tracks"].as_array().unwrap();
    assert_eq!(tracks.len(), 2, "{v}");
    assert_eq!(tracks[0]["track"]["net"], "boot");
    assert_eq!(tracks[1]["track"]["net"], "ph");
    assert_eq!(v["pair"], json!(["boot", "ph"]));
    assert!(v["uncoupled_nm"]["boot"].as_i64().unwrap() > 0, "{v}");
    assert_eq!(v["drc"]["errors"], 0, "{v}");
    // The dry run answered what the write did.
    let mut d = dry.clone();
    d.as_object_mut().unwrap().remove("dry_run");
    // A dry run adds the ERC delta a write leaves out (15.A).
    if let Some(c) = d["checks"].as_object_mut() {
        c.remove("erc");
    }
    let mut w = v.clone();
    for x in [&mut d, &mut w] {
        x.as_object_mut().unwrap().remove("revision");
    }
    assert_eq!(d, w);
    // Corners as arcs need room for the inside half.
    let mut tight = args.clone();
    tight.extend(["--corners", "arc", "--radius", "0.1mm", "--dry-run"]);
    let e = p.fails(&tight, "invalid_param", 1);
    assert_eq!(e["details"]["param"], "radius", "{e}");
}

#[test]
fn board_impedance_answers_a_nets_lines_and_the_calculator() {
    let p = Pair::buck_paired();
    let id = buck_board::BOARD;
    let c = p.ok(&[
        "board",
        "impedance",
        id,
        "--calc",
        "--layer",
        "top",
        "--width",
        "0.2mm",
    ]);
    // Coated under jlc-4l's mask (#1246): 65.889 Ω, 67.941 bare.
    assert_eq!(c["single"]["model"], "coated-microstrip", "{c}");
    assert_eq!(c["single"]["impedance_mohm"], 65_889, "{c}");
    assert_eq!(c["inputs"]["h_nm"], 210_400, "{c}");
    assert_eq!(c["inputs"]["mask"]["thickness_nm"], 25_400, "{c}");
    let c = p.ok(&[
        "board",
        "impedance",
        id,
        "--calc",
        "--layer",
        "in1",
        "--width",
        "0.15mm",
        "--gap",
        "0.15mm",
    ]);
    assert_eq!(c["single"]["model"], "offset-stripline", "{c}");
    assert_eq!(c["pair"]["model"], "offset-coupled-stripline", "{c}");
    assert!(c["pair"]["diff_mohm"].as_i64().unwrap() > 0, "{c}");
    let mut args = vec!["board", "pair", id, "boot"];
    args.extend(BUCK_PAIR);
    p.ok(&args);
    let v = p.ok(&["board", "impedance", id, "--net", "boot"]);
    assert_eq!(v["target_mohm"], 90_000, "{v}");
    assert_eq!(v["pair"]["with"], "ph", "{v}");
    let top = &v["layers"][0];
    assert_eq!(top["layer"], "top");
    assert_eq!(top["tracks"].as_array().unwrap().len(), 1, "{v}");
    // A two-layer board's FR-4 has no εr.
    let q = Pair::breakout();
    q.ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
    ]);
    let e = q.fails(
        &[
            "board",
            "impedance",
            "main",
            "--calc",
            "--layer",
            "top",
            "--width",
            "0.2mm",
        ],
        "impedance_no_data",
        1,
    );
    assert_eq!(e["details"]["entry"], 1, "{e}");
}

#[test]
fn board_length_answers_routed_lengths_and_their_rules() {
    let p = Pair::buck_board();
    let id = buck_board::BOARD;
    p.ok(&["board", "track", "delete", id, "m4nmut3ikf"]);
    let r = p.ok(&[
        "board",
        "route",
        id,
        "--net",
        "n_r7_1",
        "--connection",
        "ratsnest:n_r7_1:0",
        "--mode",
        "walkaround",
        "--id",
        "rt",
    ]);
    let routed = r["length_nm"]["top"].as_i64().unwrap();
    let v = p.ok(&["board", "length", id, "--net", "n_r7_1"]);
    let n = &v["nets"][0];
    assert_eq!(n["through_pour"], false, "{v}");
    assert_eq!(n["pairs"].as_array().unwrap().len(), 1, "{v}");
    // The path runs from where the track meets each pad.
    let len = n["length_nm"].as_i64().unwrap();
    assert!(len > 0 && len <= routed, "{len} of {routed}: {v}");
    assert!(n.get("rule").is_none(), "{v}");
    // GND reaches its pads through the planes.
    let g = p.ok(&["board", "length", id, "--net", "rail:gnd"]);
    assert_eq!(g["nets"][0]["length_nm"], Value::Null, "{g}");
    assert_eq!(g["nets"][0]["through_pour"], true, "{g}");
    // A class's length rule, with its source and how far past it.
    p.ok(&[
        "board",
        "rules",
        "set",
        id,
        "--class",
        "power",
        "length.max=1mm",
    ]);
    let c = p.ok(&["board", "length", id, "--class", "power"]);
    let rail = c["nets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["rule"]["max_nm"]["source"] == "class:power")
        .unwrap()
        .clone();
    assert_eq!(rail["rule"]["max_nm"]["value"], 1_000_000, "{c}");
    assert!(c.get("longest_nm").is_some(), "{c}");
}

/// #1364: a pad a track passes through mid-path (the buck's vsns runs
/// U1/5, R9/2, R8/1) is a node of its path, so the net has a length.
#[test]
fn a_pad_met_mid_track_counts_in_board_length() {
    let p = Pair::buck_board();
    let id = buck_board::BOARD;
    let check = |p: &Pair| {
        let v = p.ok(&["board", "length", id, "--net", "vsns"]);
        let n = &v["nets"][0];
        let len = n["length_nm"]
            .as_i64()
            .unwrap_or_else(|| panic!("vsns has no length: {v}"));
        // One track from U1/5 to R8/1: the longest path is all of it.
        let top = n["per_layer_nm"]["top"].as_i64().unwrap();
        assert!((len - top).abs() <= 1, "{len} against {top}: {v}");
        let pairs = n["pairs"].as_array().unwrap();
        assert!(pairs.iter().all(|x| x["length_nm"].is_i64()), "{v}");
        assert!(
            pairs
                .iter()
                .any(|x| x["a"].as_str().unwrap().ends_with("R9/2")
                    || x["b"].as_str().unwrap().ends_with("R9/2")),
            "{v}"
        );
    };
    check(&p);
    // As the merge round had it: straight through R9/2.
    p.ok(&[
        "board",
        "track",
        "edit",
        id,
        "oi325vewri",
        "--path",
        "U1/5",
        "R9/2",
        "R8/1",
    ]);
    check(&p);
}

#[test]
fn a_net_is_tuned_to_its_target_and_refused_when_it_cant_be() {
    let p = Pair::buck_board();
    let id = buck_board::BOARD;
    p.ok(&["board", "track", "delete", id, "m4nmut3ikf"]);
    p.ok(&[
        "board",
        "route",
        id,
        "--net",
        "n_r7_1",
        "--connection",
        "ratsnest:n_r7_1:0",
        "--mode",
        "walkaround",
        "--id",
        "rt",
    ]);
    let length = |p: &Pair| {
        p.ok(&["board", "length", id, "--net", "n_r7_1"])["nets"][0]["length_nm"]
            .as_i64()
            .unwrap()
    };
    let before = length(&p);
    let target = format!("{}nm", before + 400_000);
    let v = p.ok(&[
        "board", "tune", id, "n_r7_1", "--track", "rt-0", "--target", &target,
    ]);
    let got = v["length_nm"].as_i64().unwrap();
    assert!(
        (got - before - 400_000).abs() <= ryu_route::meander::LANDING_NM,
        "{v}"
    );
    assert!(v["meanders"].as_i64().unwrap() >= 1, "{v}");
    assert_eq!(length(&p), got);
    // Already there: refused, nothing moves.
    let again = p.fails(
        &[
            "board", "tune", id, "n_r7_1", "--track", "rt-0", "--target", &target,
        ],
        "invalid_param",
        1,
    );
    assert_eq!(again["details"]["param"], "target", "{again}");
    // Far past what the segment holds.
    let far = p.fails(
        &[
            "board", "tune", id, "n_r7_1", "--track", "rt-0", "--target", "500mm",
        ],
        "tune_short",
        1,
    );
    assert!(
        far["details"]["reached_nm"].as_i64().unwrap() >= got,
        "{far}"
    );
}

#[test]
fn a_pairs_skew_is_tuned_away_from_its_partner() {
    let p = Pair::buck_paired();
    let id = buck_board::BOARD;
    let mut args = vec!["board", "pair", id, "boot"];
    args.extend(BUCK_PAIR);
    let v = p.ok(&args);
    let boot_track = v["tracks"][0]["id"].as_str().unwrap().to_owned();
    // Lengthen BOOT by half a millimetre, then tune the skew back.
    // A half's length is the path among the pads its tracks reach (PH's
    // other pads meet through its pour).
    let len = |p: &Pair, n: &str| {
        p.ok(&["board", "length", id, "--net", n])["nets"][0]["pair"]["reached_nm"]
            .as_i64()
            .unwrap()
    };
    let (b0, p0) = (len(&p, "boot"), len(&p, "ph"));
    let target = format!("{}nm", b0 + 500_000);
    p.ok(&[
        "board",
        "tune",
        id,
        "boot",
        "--track",
        &boot_track,
        "--target",
        &target,
        "--side",
        "right",
    ]);
    p.ok(&["board", "rules", "set", id, "pair.skew_max=0.05mm"]);
    let d = p.fails(&["board", "drc", id], "check_failed", 1)["details"]["report"].clone();
    assert!(
        d["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["code"] == "drc_pair_skew"),
        "{d}"
    );
    let t = p.ok(&["board", "tune", id, "boot", "--pair", "--skew"]);
    assert_eq!(t["net"], "ph", "the shorter half: {t}");
    let (b1, p1) = (len(&p, "boot"), len(&p, "ph"));
    assert!(
        (b1 - b0 - 500_000).abs() <= ryu_route::meander::LANDING_NM,
        "boot untouched by the skew tune: {b0} -> {b1}"
    );
    assert!(p1 > p0, "{p0} -> {p1}");
    assert!((b1 - p1).abs() <= 50_000, "skew {} after: {t}", b1 - p1);
}

#[test]
fn a_net_without_a_pair_intent_is_pair_not_found() {
    let p = Pair::buck_board();
    let e = p.fails(
        &[
            "board",
            "pair",
            buck_board::BOARD,
            "ss",
            "--from",
            "C4",
            "--to",
            "U1",
        ],
        "pair_not_found",
        1,
    );
    assert!(
        e["details"]["fix"]
            .as_str()
            .unwrap()
            .contains("--pair-with"),
        "{e}"
    );
}

#[test]
fn a_pair_intent_reaches_the_netlist() {
    let p = Pair::buck();
    p.ok(&[
        "net",
        "edit",
        "buck/boot",
        "--pair-with",
        "ph",
        "--polarity",
        "p",
        "--impedance",
        "90 Ohm",
    ]);
    p.ok(&["net", "edit", "buck/ph", "--impedance", "90 Ohm"]);
    let v = p.ok(&["netlist"]);
    let nets = v["nets"].as_array().unwrap();
    let boot = nets.iter().find(|n| n["name"] == "BOOT").unwrap();
    let ph = nets.iter().find(|n| n["name"] == "PH").unwrap();
    assert_eq!(boot["pair"]["polarity"], "p", "{boot}");
    assert_eq!(boot["pair"]["with"], ph["id"], "{boot}");
    assert_eq!(ph["pair"]["polarity"], "n", "{ph}");
    assert!(boot.get("impedance").is_none(), "{boot}");
}

#[test]
fn the_buck_board_is_four_layers_clean_and_exports() {
    use ryueda::board::file::{Constraint, CopperLayer};
    let p = Pair::buck();
    let script = buck_board::script();
    // The only waivers: U1's thermal vias in its exposed pad (#1475).
    assert!(
        !script
            .iter()
            .any(|c| c.get(1).map(String::as_str) == Some("waive")
                && !c.iter().any(|a| a == "thermal vias in EP, intended")),
        "the round waived a finding"
    );
    for args in &script {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let id = buck_board::BOARD;
    let s = p.ok(&["board", "status", id]);
    assert_eq!(s["unplaced"], 0, "{s}");
    assert_eq!(s["nets"]["open"], 0, "{s}");
    // No finding at all. 22.B's off-centre warning went with the 1 mm GND
    // track 16.D deleted (U1/7's neck; the top pour joins U1/7), and
    // the_rp2040_board_is_routed_clean_and_exports and the breakout's
    // test still give it end to end.
    assert_eq!(
        (&s["errors"], &s["warnings"]),
        (&json!(0), &json!(0)),
        "{s}"
    );
    let d = p.ok(&["board", "drc", id]);
    assert_eq!(
        codes(&unwaived(&d["findings"])),
        Vec::<String>::new(),
        "{d}"
    );
    assert_eq!(d["incomplete"], false, "{d}");
    for top in [&p.direct, &p.daemon] {
        let proj = ryueda::project::Project::load(&top.join("board")).unwrap();
        let bid = ryueda::id::Id::parse(id, "board").unwrap();
        let b = &proj.boards[&bid];
        let board = b.board.item.as_ref().unwrap();
        assert_eq!(board.preset, "jlc-4l");
        assert_eq!(
            ryueda::board::stackup::copper_count(&proj.presets, board),
            4
        );
        let pours: Vec<(String, CopperLayer)> = b
            .pours
            .values()
            .map(|l| {
                let x = l.item.as_ref().unwrap();
                (x.net.clone(), x.layer)
            })
            .collect();
        let on = |net: &str, inner: bool| {
            pours.iter().any(|(n, l)| {
                n.rsplit([':', '/']).next() == Some(net) && (*l == CopperLayer::Inner(1)) == inner
            })
        };
        assert!(on("gnd", true), "a GND plane on in1: {pours:?}");
        for net in ["v5v", "ph", "v3v3"] {
            assert!(on(net, false), "a {net} pour outside: {pours:?}");
        }
        let rules = b.rules.as_ref().unwrap().item.as_ref().unwrap();
        let power = rules
            .classes
            .iter()
            .find(|(k, _)| k.as_str() == "power")
            .map(|(_, r)| r)
            .expect("the power class's rules");
        let power = serde_json::to_value(power).unwrap();
        for key in ["track_width_nm", "clearance_nm"] {
            assert!(
                power.get(key).is_some_and(|v| !v.is_null()),
                "{key}: {power}"
            );
        }
        // No waivers: the exposed pad's thermal vias were (#1475) until
        // ryueda 16.A's `filled` default on jlc-4l let them in.
        assert!(rules.waivers.is_empty(), "{:?}", rules.waivers.keys());
        let constraints = |r: &str| {
            b.placements
                .iter()
                .find(|(k, _)| k.rsplit('/').next() == Some(r))
                .and_then(|(_, l)| l.item.as_ref().ok())
                .map(|x| x.constraints.clone())
                .unwrap_or_default()
        };
        for r in ["r8", "r9", "c7"] {
            assert!(
                constraints(r)
                    .iter()
                    .any(|c| matches!(c, Constraint::Near { .. })),
                "{r} placed near"
            );
        }
        assert!(
            constraints("j4")
                .iter()
                .any(|c| matches!(c, Constraint::Edge { .. })),
            "J4 on an edge"
        );
    }
    let r = p.ok(&["board", "export", id, "--out", "fab"]);
    assert_eq!(r["allow_errors"], false, "{r}");
    for top in [&p.direct, &p.daemon] {
        let dir = top.join("board/fab");
        let m: Value =
            serde_json::from_str(&fs::read_to_string(dir.join("manifest.json")).unwrap()).unwrap();
        assert_eq!(m["allow_errors"], false, "{m}");
        assert_eq!(m["left_out"], json!([]), "{m}");
        // Files are named for the board, not its ID (#1169).
        let names: Vec<&str> = m["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["name"].as_str().unwrap())
            .collect();
        assert!(names.iter().all(|n| n.starts_with("buck-")), "{names:?}");
        for f in [
            "copper-top.gtl",
            "pth.drl",
            "bom.csv",
            "copper-in1.g2",
            "copper-in2.g3",
        ] {
            assert!(dir.join(format!("buck-{f}")).is_file(), "{f}");
        }
        let empty: Vec<&Value> = m["files"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f.get("empty").is_some())
            .map(|f| &f["function"])
            .collect();
        assert!(empty.is_empty(), "{m}");
    }
}

/// A via's per-layer diameters and unused rule from the CLI (ryueda
/// 22.B, #1402): added, edited, a layer the board lacks refused, undone.
#[test]
fn a_via_takes_per_layer_diameters_and_an_unused_rule() {
    let p = Pair::breakout();
    p.ok(&[
        "board", "create", "Four", "--design", "board", "--rect", "30,20", "--layers", "4", "--id",
        "four",
    ]);
    let net = "rail:gnd";
    let v = p.ok(&[
        "board",
        "via",
        "add",
        "four",
        "--net",
        net,
        "--at",
        "5,5",
        "--id",
        "v1",
        "--diameter-on",
        "in1=0.45",
        "--diameter-on",
        "in2=0.5",
        "--unused",
        "remove_keep_ends",
    ]);
    let made = &v["vias"][0]["via"];
    assert_eq!(
        made["layers"],
        json!({"in1": 450_000, "in2": 500_000}),
        "{v}"
    );
    assert_eq!(made["unused"], "remove_keep_ends");
    assert_eq!(made["format"], 3);
    let e = p.ok(&[
        "board",
        "via",
        "edit",
        "four",
        "v1",
        "--diameter-on",
        "in1=",
        "--unused",
        "keep",
    ]);
    assert_eq!(
        e["vias"][0]["via"]["layers"],
        json!({"in2": 500_000}),
        "{e}"
    );
    assert!(e["vias"][0]["via"].get("unused").is_none(), "{e}");
    let bad = p.fails(
        &[
            "board",
            "via",
            "add",
            "four",
            "--net",
            net,
            "--at",
            "6,5",
            "--diameter-on",
            "in7=0.4",
        ],
        "board_layer_not_found",
        1,
    );
    assert_eq!(bad["details"]["layer"], "in7", "{bad}");
    // A layer the board has but the via's span doesn't.
    let off = p.fails(
        &[
            "board",
            "via",
            "add",
            "four",
            "--net",
            net,
            "--at",
            "6,5",
            "--to",
            "in1",
            "--diameter-on",
            "in2=0.4",
        ],
        "invalid_param",
        1,
    );
    assert_eq!(off["details"]["param"], "diameter-on", "{off}");
    let nothing = p.fails(&["board", "via", "edit", "four", "v1"], "invalid_param", 1);
    assert_eq!(nothing["details"]["param"], "lock", "{nothing}");
    // Undo (the daemon's) takes the edit back: in1's diameter returns.
    let (code, u) = p.run_in(&p.daemon, "board", &["undo"]);
    assert_eq!(code, 0, "{u}");
    let back: Value = serde_json::from_str(
        &fs::read_to_string(p.daemon.join("board/boards/four/vias/v1.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(back["layers"]["in1"], 450_000, "{back}");
    assert_eq!(back["unused"], "remove_keep_ends", "{back}");
}

/// Boards of four copper layers from the CLI (ryueda 7.A): a stackup
/// written only when asked for, tracks on inner layers, vias with spans,
/// and layers a board lacks refused by name.
#[test]
fn four_layer_boards_from_the_cli() {
    let p = Pair::breakout();
    let b = p.ok(&[
        "board", "create", "Four", "--design", "board", "--rect", "30,20", "--layers", "4", "--id",
        "four",
    ]);
    assert_eq!(b["board"]["format"], 2, "{b}");
    assert_eq!(
        b["board"]["stackup"]["layers"].as_array().unwrap().len(),
        7,
        "{b}"
    );
    let two = p.ok(&[
        "board", "create", "Two", "--design", "board", "--rect", "30,20", "--id", "two",
    ]);
    assert_eq!(two["board"]["format"], 1, "{two}");
    assert!(two["board"].get("stackup").is_none(), "{two}");
    let net = "rail:gnd";
    let t = p.ok(&[
        "board", "track", "add", "four", "--net", net, "--layer", "in1", "--path", "1,1", "5,1",
        "--id", "t1",
    ]);
    assert_eq!(t["tracks"][0]["track"]["layer"], "in1", "{t}");
    assert_eq!(t["tracks"][0]["track"]["format"], 2, "{t}");
    let v = p.ok(&[
        "board",
        "via",
        "add",
        "four",
        "--net",
        net,
        "--at",
        "5,1",
        "--to",
        "in1",
        "--id",
        "v1",
        "--allow-errors",
    ]);
    assert_eq!(v["vias"][0]["via"]["to"], "in1", "{v}");
    assert!(
        v["drc"]["added"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["code"] == "drc_via_span"),
        "{v}"
    );
    // Layers the board lacks are refused, naming the ones it has.
    let e = p.fails(
        &[
            "board", "track", "add", "four", "--net", net, "--layer", "in3", "--path", "1,2", "5,2",
        ],
        "board_layer_not_found",
        1,
    );
    assert!(
        e["message"]
            .as_str()
            .unwrap()
            .contains("top, in1, in2, bottom"),
        "{e}"
    );
    p.fails(
        &[
            "board", "track", "add", "two", "--net", net, "--layer", "in1", "--path", "1,2", "5,2",
        ],
        "board_layer_not_found",
        1,
    );
    p.fails(
        &[
            "board", "via", "add", "four", "--net", net, "--at", "9,9", "--from", "in2", "--to",
            "in1",
        ],
        "invalid_param",
        1,
    );
    // Shrinking the stackup under a route is refused: the route's fault.
    p.fails(
        &["board", "edit", "four", "--layers", "2"],
        "board_layer_not_found",
        1,
    );
    let s = p.ok(&["board", "show", "four"]);
    assert_eq!(s["layers"], json!(["top", "in1", "in2", "bottom"]), "{s}");
    let s = p.ok(&["board", "show", "two"]);
    assert!(
        s.get("layers").is_none(),
        "a board without a stackup shows as before: {s}"
    );
    // An explicit stackup, lengths read as lengths.
    let st = r#"{"layers":[{"kind":"copper","thickness_nm":"35 um"},{"kind":"dielectric","thickness_nm":"1.53 mm","material":"FR-4","er_ppm":4500000},{"kind":"copper","thickness_nm":35000}]}"#;
    let b = p.ok(&["board", "edit", "two", "--stackup", st]);
    assert_eq!(
        b["board"]["stackup"]["layers"][0]["thickness_nm"], 35000,
        "{b}"
    );
}

/// An export that fails partway (here a file it writes can't be put in
/// place: a folder holding something stands at its name) keeps the
/// earlier export's manifest. Once the obstacle goes, the next export
/// takes the folder again (5.C's review: it was refused as
/// `invalid_param` until someone cleared it by hand).
#[test]
fn an_export_that_fails_partway_leaves_its_folder_reusable() {
    let p = Pair::breakout();
    p.ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "26,20", "--id", "main",
    ]);
    place_breakout(&p);
    let export = ["board", "export", "main", "--out", "fab", "--allow-errors"];
    p.ok(&export);
    for top in [&p.direct, &p.daemon] {
        let fab = top.join("board/fab");
        fs::remove_file(fab.join("main-pos.csv")).unwrap();
        fs::create_dir_all(fab.join("main-pos.csv")).unwrap();
        fs::write(fab.join("main-pos.csv/in-the-way"), "x").unwrap();
        // The message names the folder, which differs between the two
        // tops, so each is run on its own.
        let (code, v) = p.run_in(top, "board", &export);
        assert_ne!(code, 0, "{v}");
        assert_eq!(v["ok"], false, "{v}");
        assert!(
            fab.join("manifest.json").is_file(),
            "the earlier manifest stays"
        );
        fs::remove_dir_all(fab.join("main-pos.csv")).unwrap();
    }
    p.ok(&export);
    for top in [&p.direct, &p.daemon] {
        let fab = top.join("board/fab");
        assert!(fab.join("main-pos.csv").is_file());
        let m: Value =
            serde_json::from_str(&fs::read_to_string(fab.join("manifest.json")).unwrap()).unwrap();
        for f in m["files"].as_array().unwrap() {
            assert!(fab.join(f["name"].as_str().unwrap()).is_file(), "{f}");
        }
    }
}

#[test]
fn route_writes_are_logged_undone_and_guarded() {
    let p = Pair::breakout();
    let run = |args: &[&str]| p.run_in(&p.daemon, "board", args);
    assert_eq!(
        run(&[
            "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main"
        ])
        .0,
        0
    );
    assert_eq!(run(&["board", "place", "main", "R1", "--at", "10,10"]).0, 0);
    let (_, pads) = run(&["board", "show", "main", "--pads"]);
    let net = pads["result"]["pads"][0]["net"]
        .as_str()
        .unwrap()
        .to_owned();
    let (_, s) = run(&["board", "show", "main"]);
    let rev = s["result"]["revision"].as_str().unwrap().to_owned();
    let (code, v) = run(&[
        "board", "track", "add", "main", "--expect", "stale", "--net", &net, "--layer", "top",
        "--path", "1,1", "2,1",
    ]);
    assert_eq!((code, &v["error"]["code"]), (1, &json!("conflict")), "{v}");
    let (code, v) = run(&[
        "board", "track", "add", "main", "--expect", &rev, "--net", &net, "--layer", "top",
        "--path", "R1/1", "5,10", "--id", "t1",
    ]);
    assert_eq!(code, 0, "{v}");
    let (_, h) = run(&["history"]);
    let last = h["result"]["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["method"] == "board.track.add")
        .unwrap()
        .clone();
    assert_eq!(last["files"][0]["path"], "boards/main/tracks/t1.json");
    let (code, _) = run(&["undo"]);
    assert_eq!(code, 0);
    assert!(!p.daemon.join("board/boards/main/tracks/t1.json").exists());
    let (code, _) = run(&["redo"]);
    assert_eq!(code, 0);
    assert!(p.daemon.join("board/boards/main/tracks/t1.json").is_file());
}

#[test]
fn a_hand_edited_route_with_a_bad_net_is_a_fault_that_check_reports() {
    let p = Pair::breakout();
    p.ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
    ]);
    p.write(
        "board/boards/main/tracks/t9.json",
        r#"{"format":1,"kind":"ryueda.track","layer":"top","net":"gone","points":[[0,0],[1000000,0]],"width_nm":250000}"#,
    );
    let (code, v) = p.both_in("board", &["check"]);
    assert_eq!(code, 1, "{v}");
    let faults = v["error"]["details"]["report"]["faults"]
        .as_array()
        .unwrap();
    assert!(
        faults.iter().any(|f| f["code"] == "board_net_not_found"
            && f["details"]["path"] == "boards/main/tracks/t9.json"),
        "{faults:?}"
    );
}

#[test]
fn a_track_edit_takes_negative_points_through_ops() {
    let p = Pair::breakout();
    p.ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
    ]);
    p.ok(&["board", "place", "main", "R1", "--at", "10,10"]);
    let pads = p.ok(&["board", "show", "main", "--pads"])["pads"].clone();
    let net = pads[0]["net"].as_str().unwrap().to_owned();
    p.ok(&[
        "board",
        "track",
        "add",
        "main",
        "--net",
        &net,
        "--layer",
        "top",
        "--path",
        "1,1",
        "2,1",
        "--id",
        "t1",
        "--allow-errors",
    ]);
    let e = p.ok(&[
        "board",
        "track",
        "edit",
        "main",
        "t1",
        "--allow-errors",
        "--ops",
        r#"{"path": [["-1", "2"], ["3", "-4"]], "width": "0.3"}"#,
    ]);
    assert_eq!(
        e["tracks"][0]["track"]["points"],
        json!([[-1_000_000, 2_000_000], [3_000_000, -4_000_000]])
    );
    assert_eq!(e["tracks"][0]["track"]["width_nm"], 300_000);
    p.fails(
        &[
            "board",
            "track",
            "edit",
            "main",
            "t1",
            "--ops",
            r#"{"colour": "red"}"#,
        ],
        "invalid_param",
        1,
    );
}

#[test]
fn errors_lists_every_code_and_its_keys() {
    let dir = tempfile::tempdir().unwrap();
    let run = |no_daemon: bool, args: &[&str]| {
        let mut cmd = ryueda(&dir.path().join("run"));
        cmd.current_dir(dir.path()).args(args);
        if no_daemon {
            cmd.env("RYUEDA_NO_DAEMON", "1");
        }
        parse(cmd.output().unwrap(), dir.path())
    };
    let (code, v) = run(false, &["errors"]);
    assert_eq!(run(true, &["errors"]), (code, v.clone()));
    assert_eq!(code, 0, "{v}");
    let codes = v["result"]["codes"].as_array().unwrap();
    let drc = codes.iter().find(|c| c["code"] == "drc_failed").unwrap();
    assert_eq!(
        (&drc["declared"], &drc["keys"][0]["name"]),
        (&json!(true), &json!("report"))
    );
    let (code, one) = run(false, &["errors", "not_found"]);
    assert_eq!(
        (code, one["result"]["codes"].as_array().unwrap().len()),
        (0, 1)
    );
    let (code, bad) = run(false, &["errors", "nope"]);
    assert_eq!((code, &bad["error"]["code"]), (1, &json!("invalid_param")));
}

/// The round's board made four layers (ryueda 7.A): a track on `in1`
/// between two of its through vias, still clean, exported a copper file
/// per layer; undone, it is two layers again.
#[test]
fn a_four_layer_board_exports_layer_by_layer() {
    let p = Pair::breakout();
    for args in breakout_board::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let id = breakout_board::BOARD;
    p.ok(&["board", "edit", id, "--layers", "4"]);
    p.ok(&[
        "board", "track", "add", id, "--net", "rail:gnd", "--layer", "in1", "--path", "via/g_u2",
        "via/g_c3", "--id", "gnd_in1",
    ]);
    let d = p.ok(&["board", "drc", id]);
    assert_eq!(d["errors"], 0, "{d}");
    let r = p.ok(&["board", "export", id, "--out", "fab4"]);
    let names: Vec<&str> = r["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"breakout-copper-in1.g2"), "{names:?}");
    assert!(names.contains(&"breakout-copper-in2.g3"), "{names:?}");
    assert!(names.len() >= 16, "{names:?}");
    for top in [&p.direct, &p.daemon] {
        let m: Value = serde_json::from_str(
            &fs::read_to_string(top.join("board/fab4/manifest.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(m["copper_layers"], 4, "{m}");
    }
    // Through the daemon (in process there is no log), undoing the track
    // and then the stackup leaves the board as the round made it: two
    // layers, no stackup.
    let run = |args: &[&str]| p.run_in(&p.daemon, "board", args);
    for _ in 0..2 {
        let (code, u) = run(&["undo"]);
        assert_eq!(code, 0, "{u}");
    }
    let (code, s) = run(&["board", "show", id]);
    assert_eq!(code, 0, "{s}");
    let s = &s["result"];
    assert!(s.get("layers").is_none(), "{s}");
    assert!(s["board"].get("stackup").is_none(), "{s}");
    assert_eq!(s["board"]["format"], 1, "{s}");
}

/// A part moved to the bottom from the CLI (ryueda 7.A): its answer and
/// `board show` say so, its pads are bottom copper, and its pick and
/// place row says `bottom`; a top part reads as stage 5 wrote it.
#[test]
fn parts_on_the_bottom_from_the_cli() {
    let p = Pair::breakout();
    for args in breakout_board::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let id = breakout_board::BOARD;
    let shown = p.ok(&["board", "show", id]);
    let first = shown["occurrences"][0].clone();
    let r = first["refdes"].as_str().unwrap().to_owned();
    assert!(
        first["placement"].get("side").is_none(),
        "a top part shows as before: {first}"
    );
    let at = &first["placement"]["at"];
    let mm = |v: &Value| {
        let n = v.as_i64().unwrap();
        format!("{}.{:06}", n / 1_000_000, n % 1_000_000)
    };
    let xy = format!("{},{}", mm(&at[0]), mm(&at[1]));
    // 15.A: the bottom-side part joins copper of another net, on purpose (net_short)
    let placed = p.ok(&[
        "board",
        "place",
        id,
        &r,
        "--at",
        &xy,
        "--side",
        "bottom",
        "--allow-errors",
    ]);
    assert_eq!(placed["placed"][0]["side"], "bottom", "{placed}");
    // Its pads left the top: whatever was routed to them is open now.
    assert!(
        placed["drc"]["added"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["code"] == "net_open"),
        "{placed}"
    );
    let shown = p.ok(&["board", "show", id, "--pads"]);
    let o = shown["occurrences"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["refdes"] == r.as_str())
        .unwrap();
    assert_eq!(o["placement"]["side"], "bottom", "{o}");
    let pad = shown["pads"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["reference"].as_str().unwrap().contains(&format!(":{r}/")))
        .unwrap();
    assert!(
        pad["layers"]
            .as_array()
            .unwrap()
            .contains(&json!("copper.bottom")),
        "{pad}"
    );
    let exported = p.ok(&["board", "export", id, "--out", "fabb", "--allow-errors"]);
    // ryueda 20.A (#999): the bottom-side convention the form wrote, and
    // when it was checked in the fabricator's viewer.
    assert_eq!(exported["assembly"]["form"], "jlc", "{exported}");
    assert_eq!(
        exported["assembly"]["bottom_rotation"],
        json!({"mirror": true, "offset_mdeg": 0})
    );
    assert_eq!(exported["assembly"]["verified"], "2026-12-15");
    let text = fs::read_to_string(p.direct.join("board/fabb/breakout-pos.csv")).unwrap();
    let line = text
        .lines()
        .find(|l| l.starts_with(&format!("{r},")))
        .unwrap_or_else(|| panic!("no row for {r}: {text}"));
    assert!(line.ends_with(",bottom"), "{line}");
    p.fails(
        &["board", "place", id, &r, "--at", &xy, "--side", "left"],
        "invalid_param",
        1,
    );
}

/// Presets from the CLI (ryueda 7.B): the built-ins listed and shown as
/// documents, a project's own made from one, edited, used by a board and
/// refused deletion while it is.
#[test]
fn presets_from_the_cli() {
    let p = Pair::breakout();
    let l = p.ok(&["preset", "list"]);
    let names: Vec<&str> = l["presets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["jlc-2l", "jlc-4l"], "{l}");
    let s = p.ok(&["preset", "show", "jlc-4l"]);
    assert_eq!(s["preset"]["kind"], "ryueda.fab-preset", "{s}");
    assert_eq!(s["built_in"], true, "{s}");
    assert_eq!(
        s["preset"]["stackup"]["layers"].as_array().unwrap().len(),
        7,
        "{s}"
    );
    let c = p.ok(&["preset", "create", "acme-2l", "--from", "jlc-2l"]);
    assert_eq!(c["path"], "presets/acme-2l.json", "{c}");
    let e = p.ok(&[
        "preset",
        "edit",
        "acme-2l",
        "clearance_nm=0.15mm",
        "blind_vias=true",
    ]);
    assert_eq!(e["preset"]["clearance_nm"], 150_000, "{e}");
    assert_eq!(e["preset"]["blind_vias"], true, "{e}");
    p.fails(
        &["preset", "edit", "jlc-2l", "clearance_nm=0.2mm"],
        "invalid_param",
        1,
    );
    p.fails(
        &["preset", "edit", "acme-2l", "clearence_nm=1"],
        "invalid_param",
        1,
    );
    p.fails(
        &["preset", "create", "jlc-2l", "--from", "jlc-4l"],
        "invalid_param",
        1,
    );
    p.ok(&[
        "board", "create", "Acme", "--design", "board", "--rect", "30,20", "--preset", "acme-2l",
        "--id", "acme",
    ]);
    p.fails(&["preset", "delete", "acme-2l"], "preset_in_use", 1);
    p.ok(&["board", "delete", "acme"]);
    p.ok(&["preset", "delete", "acme-2l"]);
    let l = p.ok(&["preset", "list"]);
    assert_eq!(l["presets"].as_array().unwrap().len(), 2, "{l}");
}

/// ryueda 15.C: preset edit's JSON values (stackup, assembly) read from
/// @FILE or stdin, as the JSON flags do; lengths stay as given.
#[test]
fn preset_edit_reads_json_values_from_a_file_and_stdin() {
    let p = Pair::breakout();
    p.ok(&["preset", "create", "acme-4l", "--from", "jlc-4l"]);
    let stackup = p.ok(&["preset", "show", "jlc-4l"])["preset"]["stackup"].clone();
    assert!(stackup.is_object(), "{stackup}");
    p.write(
        "board/stackup.json",
        &format!("{}\n", serde_json::to_string_pretty(&stackup).unwrap()),
    );
    let e = p.ok(&[
        "preset",
        "edit",
        "acme-4l",
        "stackup=@stackup.json",
        "clearance_nm=0.15mm",
    ]);
    assert_eq!(e["preset"]["stackup"], stackup, "{e}");
    assert_eq!(e["preset"]["clearance_nm"], 150_000, "{e}");
    for top in [&p.direct, &p.daemon] {
        let out = p
            .command_in(top, "board", &["preset", "edit", "acme-4l", "stackup=-"])
            .write_stdin(stackup.to_string())
            .output()
            .unwrap();
        let (code, v) = parse(out, top);
        assert_eq!(code, 0, "{v}");
        assert_eq!(v["result"]["preset"]["stackup"], stackup, "{v}");
    }
    let e = p.fails(
        &["preset", "edit", "acme-4l", "stackup=@nope.json"],
        "invalid_param",
        1,
    );
    assert!(e["message"].as_str().unwrap().contains("nope.json"), "{e}");
}

/// A board's rules from the CLI (ryueda 7.B): a default and a class rule
/// set, refused under the preset, shown with their sources, explained for
/// a pair, unset again; a track drawn with no width takes its class's.
/// ryueda 16.A: the catalogue, scoped rules, severities and vias in pads,
/// from the CLI both ways.
#[test]
fn scoped_rules_and_spacing_from_the_cli() {
    let p = Pair::breakout();
    for args in breakout_board::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let id = breakout_board::BOARD;
    // The catalogue.
    let k = p.ok(&["board", "rules", "kinds"]);
    assert!(
        k["kinds"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["key"] == "same_net"),
        "{k}"
    );
    assert!(
        k["altium"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["rule"] == "Vias Under SMD" && x["status"] == "covered"),
        "{k}"
    );
    let only = p.ok(&["board", "rules", "kinds", "--only", "allegro"]);
    assert!(only.get("altium").is_none(), "{only}");
    // A scoped rule, explained, edited and removed.
    let v = p.ok(&[
        "board",
        "rules",
        "add",
        id,
        "u2",
        "--scope",
        r#"{"part":"U2"}"#,
        "--priority",
        "10",
        "clearance=0.12mm",
    ]);
    assert_eq!(
        v["file"]["scoped"]["u2"]["set"]["clearance_nm"], 120_000,
        "{v}"
    );
    let e = p.ok(&["board", "rules", "explain", id, "U2/1"]);
    assert_eq!(e["items"][0]["clearance_nm"]["source"], "rule:u2", "{e}");
    p.fails(
        &[
            "board",
            "rules",
            "add",
            id,
            "x",
            "--scope",
            r#"{"class":"ghost"}"#,
            "--priority",
            "1",
            "clearance=0.2mm",
        ],
        "board_class_not_found",
        1,
    );
    p.fails(
        &[
            "board",
            "rules",
            "add",
            id,
            "y",
            "--scope",
            "{not json",
            "--priority",
            "2",
            "clearance=0.2mm",
        ],
        "invalid_param",
        1,
    );
    p.ok(&[
        "board",
        "rules",
        "edit",
        id,
        "u2",
        "--priority",
        "11",
        "--unset",
        "clearance",
        "track_width=0.2mm",
    ]);
    p.ok(&["board", "rules", "remove", id, "u2"]);
    // A severity turned off, and back.
    let v = p.ok(&["board", "rules", "severity", id, "silk_ref_overlap=off"]);
    assert_eq!(v["file"]["severity"]["silk_ref_overlap"], "off", "{v}");
    p.fails(
        &["board", "rules", "severity", id, "net_short=warning"],
        "invalid_document",
        1,
    );
    p.ok(&["board", "rules", "severity", id, "silk_ref_overlap=default"]);
    // A via moved onto an SMD pad of its net: drc_via_in_pad on jlc-2l,
    // allowed by a rule scoped to that pad's part.
    // The move is guarded (#1565): refused with the finding it would add.
    let (via, pad, at) = breakout_board::VIA_BESIDE_PAD;
    let v = p.fails(
        &["board", "via", "move", id, via, "--to", at, "--dry-run"],
        "route_blocked",
        1,
    );
    assert!(
        v["details"]["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["code"] == "drc_via_in_pad"
                && f["details"]["rule"] == "preset:jlc-2l"
                && f["details"]["rule_kind"] == "via_in_pad"),
        "{v}"
    );
    let part = pad.split('/').next().unwrap();
    p.ok(&[
        "board",
        "rules",
        "add",
        id,
        "vip",
        "--scope",
        &format!(r#"{{"part":"{part}"}}"#),
        "--priority",
        "3",
        "via_in_pad=allowed",
    ]);
    let v = p.ok(&["board", "via", "move", id, via, "--to", at, "--dry-run"]);
    assert!(
        !v["drc"]["added"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["code"] == "drc_via_in_pad"),
        "{v}"
    );
}

#[test]
fn board_rules_from_the_cli() {
    let p = Pair::breakout();
    for args in breakout_board::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let id = breakout_board::BOARD;
    // A class for the 3V3 rail, in the design.
    p.ok(&["class", "add", "Power", "--id", "power"]);
    p.ok(&["rail", "edit", "v3v3", "--class", "power"]);
    let s = p.ok(&["board", "rules", "set", id, "clearance=0.1mm"]);
    assert_eq!(s["file"]["defaults"]["clearance_nm"], 100_000, "{s}");
    p.fails(
        &["board", "rules", "set", id, "clearance=0.05mm"],
        "rule_below_preset",
        1,
    );
    p.fails(
        &[
            "board",
            "rules",
            "set",
            id,
            "--class",
            "ghost",
            "clearance=0.2mm",
        ],
        "board_class_not_found",
        1,
    );
    p.fails(
        &["board", "rules", "set", id, "clearence=0.2mm"],
        "invalid_param",
        1,
    );
    // 8.C's keys: a pair's, a class's length and meanders, per-layer
    // widths and the impedance tolerance; unset takes each back off.
    let s = p.ok(&[
        "board",
        "rules",
        "set",
        id,
        "--class",
        "power",
        "pair.gap=0.15mm",
        "length.max=50mm",
        "tune.amplitude=0.6mm",
        "layer.top.track_width=0.3mm",
        "layer.top.pair.gap=0.14mm",
        "impedance_tolerance=5%",
    ]);
    let c = &s["file"]["classes"]["power"];
    assert_eq!(c["pair"]["gap_nm"], 150_000, "{s}");
    assert_eq!(c["length"]["max_nm"], 50_000_000, "{s}");
    assert_eq!(c["tune"]["amplitude_nm"], 600_000, "{s}");
    assert_eq!(c["layers"]["top"]["track_width_nm"], 300_000, "{s}");
    assert_eq!(c["layers"]["top"]["pair"]["gap_nm"], 140_000, "{s}");
    assert_eq!(c["impedance_tolerance_ppm"], 50_000, "{s}");
    p.fails(
        &["board", "rules", "set", id, "length.max=50mm"],
        "invalid_document",
        1,
    );
    let s = p.ok(&[
        "board",
        "rules",
        "unset",
        id,
        "--class",
        "power",
        "pair.gap",
        "length.max",
        "tune.amplitude",
        "layer.top.track_width",
        "layer.top.pair.gap",
        "impedance_tolerance",
    ]);
    assert!(s["file"]["classes"]["power"].is_null(), "{s}");
    p.ok(&[
        "board",
        "rules",
        "set",
        id,
        "--class",
        "power",
        "track_width=0.3mm",
        "via=0.3mm,0.6mm",
    ]);
    let show = p.ok(&["board", "rules", "show", id]);
    assert_eq!(
        show["rules"]["classes"]["power"]["track_width_nm"]["value"], 300_000,
        "{show}"
    );
    assert_eq!(
        show["rules"]["classes"]["power"]["track_width_nm"]["source"], "class:power",
        "{show}"
    );
    assert_eq!(
        show["rules"]["board"]["clearance_nm"]["source"], "board",
        "{show}"
    );
    let e = p.ok(&["board", "rules", "explain", id, "R1/2", "U1/1"]);
    assert!(
        e["pair"]["clearance_nm"]["value"].as_i64().unwrap() >= 100_000,
        "{e}"
    );
    assert!(e["items"].as_array().unwrap().len() == 2, "{e}");
    // A track of the power rail drawn with no width takes 0.3 mm.
    let t = p.ok(&[
        "board",
        "track",
        "add",
        id,
        "--net",
        "rail:v3v3",
        "--layer",
        "bottom",
        "--path",
        "10,10",
        "11,10",
        "--id",
        "pw",
    ]);
    assert_eq!(t["tracks"][0]["track"]["width_nm"], 300_000, "{t}");
    // The breakout's 0.25 mm power tracks are now under the class's width.
    let d = p.run_in(&p.direct, "board", &["board", "drc", id]).1;
    assert!(d.to_string().contains("drc_track_width"), "{d}");
    p.ok(&["board", "track", "delete", id, "pw"]);
    p.ok(&[
        "board",
        "rules",
        "unset",
        id,
        "--class",
        "power",
        "track_width",
        "via",
    ]);
    p.ok(&["board", "rules", "unset", id, "clearance"]);
    let show = p.ok(&["board", "rules", "show", id]);
    assert!(
        show["file"].is_null(),
        "an emptied rules.json is deleted: {show}"
    );
    let d = p.ok(&["board", "drc", id]);
    assert_breakout_silk_only(&d["findings"]);
}

/// A finding waived from the CLI (ryueda 7.B): it stops counting, the
/// waiver records its limit, a short can't be waived, an unknown ID is
/// refused, and the waiver is removed again.
#[test]
fn findings_waived_from_the_cli() {
    let p = Pair::breakout();
    for args in breakout_board::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let id = breakout_board::BOARD;
    // A board-wide clearance the round's board doesn't meet everywhere.
    p.ok(&["board", "rules", "set", id, "clearance=0.3mm"]);
    let d = p.both_in("board", &["board", "drc", id]).1;
    let report = &d["error"]["details"]["report"];
    let gap = report["findings"]
        .as_array()
        .unwrap_or_else(|| panic!("errors under 0.3 mm: {d}"))
        .iter()
        .find(|f| f["code"] == "drc_clearance")
        .unwrap_or_else(|| panic!("a gap under 0.3 mm: {d}"))
        .clone();
    let fid = gap["id"].as_str().unwrap();
    let w = p.ok(&[
        "board",
        "waive",
        id,
        fid,
        "--reason",
        "checked against the fab's DFM",
    ]);
    let waiver = &w["file"]["waivers"][fid];
    assert_eq!(waiver["code"], "drc_clearance", "{w}");
    assert_eq!(waiver["limit"], gap["details"]["distance_nm"], "{w}");
    assert_eq!(waiver["by"], "agent", "{w}");
    p.fails(
        &["board", "waive", id, "0123456789abcdef", "--reason", "x"],
        "finding_not_found",
        1,
    );
    p.fails(&["board", "waive", id, fid], "invalid_param", 1); // no reason
    // Every other gap under 0.3 mm waived too: the board passes again.
    let gaps: Vec<String> = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["code"] == "drc_clearance")
        .map(|f| f["id"].as_str().unwrap().to_owned())
        .collect();
    let others: Vec<&Value> = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["severity"] == "error" && f["code"] != "drc_clearance")
        .map(|f| &f["code"])
        .collect();
    assert!(others.is_empty(), "only gaps fail at 0.3 mm: {d}");
    for g in gaps.iter().filter(|g| g.as_str() != fid) {
        p.ok(&[
            "board",
            "waive",
            id,
            g,
            "--reason",
            "checked against the fab's DFM",
        ]);
    }
    let ok = p.ok(&["board", "drc", id]);
    assert_eq!(ok["errors"], 0, "{ok}");
    assert_eq!(ok["waived"], gaps.len(), "{ok}");
    let listed = ok["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["id"] == fid)
        .unwrap_or_else(|| panic!("the waived gap still listed: {ok}"));
    assert!(listed["waived"].is_object(), "{listed}");
    let s = p.ok(&["board", "status", id]);
    assert_eq!(
        (&s["errors"], &s["waived"]),
        (&json!(0), &json!(gaps.len())),
        "{s}"
    );
    let (_, v) = p.both_in("board", &["check"]);
    let creport = if v["ok"] == true {
        &v["result"]
    } else {
        &v["error"]["details"]["report"]
    };
    let ours = creport["boards"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["board"] == format!("board/{id}"))
        .unwrap();
    assert_eq!(
        (&ours["errors"], &ours["waived"]),
        (&json!(0), &json!(gaps.len())),
        "{ours}"
    );
    let r = p.ok(&["board", "export", id, "--out", "fabw"]);
    assert_eq!(r["allow_errors"], false, "{r}");
    for top in [&p.direct, &p.daemon] {
        let m: Value = serde_json::from_str(
            &fs::read_to_string(top.join("board/fabw/manifest.json")).unwrap(),
        )
        .unwrap();
        let ws = m["waivers"].as_array().unwrap_or_else(|| panic!("{m}"));
        assert_eq!(ws.len(), gaps.len(), "{m}");
        let w = ws.iter().find(|w| w["id"] == fid).unwrap();
        for k in ["code", "refs", "reason", "by", "limit"] {
            assert!(!w[k].is_null(), "{k} in {w}");
        }
        assert_eq!(m["drc"]["waived"], gaps.len(), "{m}");
    }

    p.ok(&["board", "waive", id, fid, "--remove"]);
    p.fails(
        &["board", "waive", id, fid, "--remove"],
        "finding_not_found",
        1,
    );
    for g in gaps.iter().filter(|g| g.as_str() != fid) {
        p.ok(&["board", "waive", id, g, "--remove"]);
    }
    p.ok(&["board", "rules", "unset", id, "clearance"]);

    // A short can't be waived: a second board with a track drawn across
    // another net's pad.
    p.ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
    ]);
    p.ok(&["board", "place", "main", "R1", "--at", "10,10"]);
    p.ok(&["board", "place", "main", "R2", "--at", "14,10"]);
    let pads = p.ok(&["board", "show", "main", "--pads"])["pads"].clone();
    let net = pads
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["reference"] == "main:R1/2")
        .unwrap()["net"]
        .as_str()
        .unwrap()
        .to_owned();
    let t = p.ok(&[
        "board",
        "track",
        "add",
        "main",
        "--net",
        &net,
        "--layer",
        "top",
        "--path",
        "R1/2",
        "main:R2/1",
        "main:R2/2",
        "--id",
        "t1",
        // The short is the point (#1565 would refuse it otherwise).
        "--allow-errors",
    ]);
    let short = t["drc"]["added"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["code"] == "net_short")
        .unwrap_or_else(|| panic!("a short: {}", t["drc"]))["id"]
        .as_str()
        .unwrap()
        .to_owned();
    p.fails(
        &["board", "waive", "main", &short, "--reason", "x"],
        "finding_not_waivable",
        1,
    );
}

/// board measure from the CLI (ryueda 7.B): two pads of the round's
/// board, a pad and its own track, a net and a part's courtyard.
#[test]
fn board_measure_from_the_cli() {
    let p = Pair::breakout();
    for args in breakout_board::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let id = breakout_board::BOARD;
    let m = p.ok(&["board", "measure", id, "R1/1", "R1/2"]);
    let d = m["closest"]["distance_nm"].as_i64().unwrap();
    assert!(d > 0 && d < 2_000_000, "{m}");
    assert_eq!(m["closest"]["layer"], "copper.top", "{m}");
    assert_eq!(m["closest"]["clearance"]["source"], "preset:jlc-2l", "{m}");
    assert_eq!(m["closest"]["under"], false, "{m}");
    let own = p.ok(&["board", "measure", id, "U1/3", "track/sda"]);
    assert_eq!(own["closest"]["touching"], true, "{own}");
    let net = p.ok(&[
        "board", "measure", id, "net:sda", "net:scl", "--layer", "top",
    ]);
    assert!(net["closest"]["distance_nm"].as_i64().unwrap() > 0, "{net}");
    // Both nets read through one index (#1757).
    let args = [
        "board", "measure", id, "net:sda", "net:scl", "--layer", "top",
    ];
    assert_eq!(p.stage_count("board", &args, "board.nets"), 1);
    let part = p.ok(&["board", "measure", id, "U1", "J1"]);
    assert_eq!(part["closest"]["layer"], Value::Null, "{part}");
    p.fails(&["board", "measure", id, "R9/1", "R1/1"], "not_found", 1);
}

/// A part's placement as `board show` prints it.
fn placement_of(p: &Pair, board: &str, refdes: &str) -> Value {
    let s = p.ok(&["board", "show", board]);
    s["occurrences"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["refdes"] == refdes)
        .unwrap_or_else(|| panic!("{refdes} in {s}"))["placement"]
        .clone()
}

/// #1175's comment: `--ops` with `fields.reference.size` alone keeps the
/// designator's place and turn (ryueda 16.B), and an unknown key is
/// refused, naming the four.
#[test]
fn ops_merge_a_field_key_by_key() {
    let p = Pair::breakout();
    p.ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
    ]);
    p.ok(&[
        "board",
        "place",
        "main",
        "R2",
        "--at",
        "20,10",
        "--allow-errors",
    ]);
    p.ok(&[
        "board",
        "place",
        "main",
        "R2",
        "--ref-at",
        "1,2",
        "--ref-rotation",
        "90",
        "--allow-errors",
    ]);
    p.ok(&[
        "board",
        "place",
        "main",
        "--ops",
        r#"[{"ref":"R2","fields":{"reference":{"size":["1.2 mm","1.2 mm"]}}}]"#,
        "--allow-errors",
    ]);
    let pl = placement_of(&p, "main", "R2");
    let r = &pl["fields"]["reference"];
    assert_eq!(r["at"], serde_json::json!([1_000_000, 2_000_000]), "{pl}");
    assert_eq!(r["rotation_mdeg"], 90_000);
    assert_eq!(r["size_nm"], serde_json::json!([1_200_000, 1_200_000]));
    let e = p.fails(
        &[
            "board",
            "place",
            "main",
            "--ops",
            r#"[{"ref":"R2","fields":{"reference":{"height":1}}}]"#,
        ],
        "invalid_param",
        1,
    );
    let msg = e["message"].as_str().unwrap();
    assert!(msg.contains("at, rotation, size, hidden"), "{e}");
}

/// #1175 and #1488: a designator placed on a pad is refused by the guard
/// with its fixes; the first fix's command, run, is clean.
/// ryueda 16.B's departure (the coxswain's ruling): KiCad's stock 0402
/// (Ryu_Test's R_0402 copies its silk) draws its art 0.1 mm off its own
/// pads, under jlc-2l's 0.15 mm silk_to_mask. Placed, it is a warning
/// with `own_art`, not a refusal; its designator moved onto a pad is
/// still refused.
#[test]
fn kicads_stock_0402_places_with_a_warning_for_its_own_art() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("project");
    std::fs::create_dir_all(root.join(".git")).unwrap();
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/kicad");
    copy_tree(&data, &root.join("kicad"));
    let run = |args: &[&str]| -> Value {
        let out = Command::cargo_bin("ryueda")
            .unwrap()
            .current_dir(&root)
            .args(args)
            .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
            .env("RYUEDA_RUNTIME_DIR", dir.path().join("run"))
            .env("RYUEDA_CONFIG_DIR", dir.path().join("config"))
            .env("RYUEDA_NO_DAEMON", "1")
            .output()
            .unwrap();
        serde_json::from_slice(&out.stdout).unwrap()
    };
    let ok = |args: &[&str]| {
        let v = run(args);
        assert_eq!(v["ok"], true, "{args:?}: {v}");
        v["result"].clone()
    };
    ok(&["init"]);
    ok(&[
        "import",
        "kicad",
        "kicad/symbols/Ryu_Test.kicad_sym",
        "kicad/footprints/Ryu_Test.pretty",
        "--models",
        "kicad/3dmodels",
    ]);
    ok(&["rail", "add", "GND", "--id", "gnd"]);
    ok(&["block", "create", "Top", "--id", "top"]);
    ok(&[
        "component",
        "add",
        "top",
        "--of",
        "ryu_test_r",
        "--id",
        "r1",
        "--value",
        "10k",
    ]);
    ok(&["connect", "top/r1/1", "rail:GND"]);
    ok(&["design", "create", "Top", "--root", "top", "--id", "d"]);
    ok(&[
        "board", "create", "Main", "--design", "d", "--rect", "9,9", "--id", "main",
    ]);
    ok(&["board", "place", "main", "R1", "--at", "3,3"]);
    let v = run(&["board", "drc", "main"]);
    let d = if v["ok"] == true {
        v["result"].clone()
    } else {
        v["error"]["details"]["report"].clone()
    };
    let own: Vec<&Value> = d["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["code"] == "silk_over_pad")
        .collect();
    assert!(!own.is_empty(), "{d}");
    for f in &own {
        assert_eq!(f["severity"], "warning", "{f}");
        assert_eq!(f["details"]["own_art"], true, "{f}");
    }
    // Its designator on its own pad 1 is still an error, refused.
    let v = run(&["board", "place", "main", "R1", "--ref-at", "-0.51,0"]);
    assert_eq!(v["error"]["code"], "route_blocked", "{v}");
}

/// The smoke's board (`scripts/smoke-ryueda.sh`, the divider of three
/// stock 0402s routed on the top), built as the smoke builds it: its DRC
/// counts are the ones the smoke expects, so a rule that finds more there
/// fails here in PR CI, not in a release's installers job (#1806).
#[test]
fn the_smokes_board_finds_what_the_smoke_expects() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("project");
    std::fs::create_dir_all(root.join(".git")).unwrap();
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/kicad");
    copy_tree(&data, &root.join("kicad"));
    let run = |args: &[&str]| -> Value {
        let out = Command::cargo_bin("ryueda")
            .unwrap()
            .current_dir(&root)
            .args(args)
            .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
            .env("RYUEDA_RUNTIME_DIR", dir.path().join("run"))
            .env("RYUEDA_CONFIG_DIR", dir.path().join("config"))
            .env("RYUEDA_NO_DAEMON", "1")
            .output()
            .unwrap();
        serde_json::from_slice(&out.stdout).unwrap()
    };
    let ok = |args: &[&str]| {
        let v = run(args);
        assert_eq!(v["ok"], true, "{args:?}: {v}");
        v["result"].clone()
    };
    // The smoke's writes, in its order (smoke-ryueda.sh, "A board").
    let script: &[&[&str]] = &[
        &["init"],
        &[
            "import",
            "kicad",
            "kicad/symbols/Ryu_Test.kicad_sym",
            "kicad/footprints/Ryu_Test.pretty",
            "--models",
            "kicad/3dmodels",
        ],
        &["rail", "add", "VIN", "--id", "vin", "--voltage", "5 V"],
        &["rail", "add", "GND", "--id", "gnd"],
        &["block", "create", "Divider", "--id", "top"],
        &[
            "component",
            "add",
            "top",
            "--of",
            "ryu_test_r",
            "--id",
            "r1",
        ],
        &[
            "component",
            "add",
            "top",
            "--of",
            "ryu_test_r",
            "--id",
            "r2",
            "--value",
            "10k",
        ],
        &[
            "component",
            "add",
            "top",
            "--of",
            "ryu_test_r",
            "--id",
            "r3",
        ],
        &["connect", "top/r1/1", "rail:VIN"],
        &["net", "add", "top", "OUT", "--id", "out"],
        &["connect", "top/r1/2", "OUT"],
        &["connect", "top/r2/1", "OUT"],
        &["connect", "top/r2/2", "rail:GND"],
        &["connect", "top/r3/1", "rail:VIN"],
        &["connect", "top/r3/2", "rail:GND"],
        &["design", "create", "Divider", "--root", "top", "--id", "d"],
        &[
            "board", "create", "Main", "--design", "d", "--rect", "9,9", "--id", "main",
        ],
        &["board", "place", "main", "R1", "--at", "3,3"],
        &["board", "place", "main", "R2", "--at", "6,3"],
        &["board", "place", "main", "R3", "--at", "4.5,6"],
        &[
            "board", "track", "add", "main", "--net", "out", "--layer", "top", "--path", "R1/2",
            "R2/1", "--id", "t1",
        ],
        &[
            "board", "track", "add", "main", "--net", "rail:vin", "--layer", "top", "--path",
            "R1/1", "2.49,6", "R3/1", "--id", "t2",
        ],
        &[
            "board", "track", "add", "main", "--net", "rail:gnd", "--layer", "top", "--path",
            "R2/2", "6.51,6", "R3/2", "--id", "t3",
        ],
    ];
    for args in script {
        ok(args);
    }
    let d = ok(&["board", "drc", "main"]);
    assert_eq!(d["errors"], 0, "{d}");
    assert_eq!(
        d["counts"],
        json!({"board_layer_empty": 1, "silk_over_pad": 6}),
        "the smoke's counts (scripts/smoke-ryueda.sh): {d}"
    );
    let own = d["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["code"] == "silk_over_pad")
        .all(|f| f["details"]["own_art"] == true);
    assert!(own, "every silk warning is the footprint's own art: {d}");
    // The smoke's four layers (ryueda 7.A): OUT down two vias to in1 and
    // back; t1 then runs over both vias off their centres (#1664).
    for args in [
        &["board", "edit", "main", "--layers", "4"][..],
        &[
            "board", "via", "add", "main", "--net", "out", "--at", "4.2,3", "--id", "v1",
        ],
        &[
            "board", "via", "add", "main", "--net", "out", "--at", "4.8,3", "--id", "v2",
        ],
        &[
            "board", "track", "add", "main", "--net", "out", "--layer", "in1", "--path", "4.2,3",
            "4.8,3", "--id", "t4",
        ],
    ] {
        ok(args);
    }
    let d = ok(&["board", "drc", "main"]);
    assert_eq!(d["errors"], 0, "{d}");
    assert_eq!(
        d["counts"],
        json!({"drc_connect_off_centre": 1, "silk_over_pad": 6}),
        "the smoke's four-layer counts (scripts/smoke-ryueda.sh): {d}"
    );
}

/// ryueda 16.B's departure: a pour's tiles are one copper. A ground pad
/// across the top pour's 8 mm tile edge (`ryu_copper::fill::TILE`) has
/// tile pieces of its own pour beside its opening; they are the pour's
/// own island, its thermal gap the pour rules', never drc_mask_clearance.
#[test]
fn a_pours_own_tiles_beside_its_pads_opening_are_no_mask_clearance() {
    let p = Pair::breakout();
    p.ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
    ]);
    p.ok(&["board", "place", "main", "C1", "--at", "10,10"]);
    let pads = p.ok(&["board", "show", "main", "--pads"])["pads"].clone();
    let gnd = pads
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["reference"] == "main:C1/2")
        .unwrap()
        .clone();
    assert_eq!(gnd["net"], "rail:gnd", "{gnd}");
    // C1 moved so its ground pad's centre sits on the tile edge.
    let dx = gnd["at"][0].as_i64().unwrap() - 10_000_000;
    let at = format!("{},10", (8_000_000 - dx) as f64 / 1e6);
    p.ok(&["board", "place", "main", "C1", "--at", &at]);
    p.ok(&[
        "board", "pour", "add", "main", "--net", "rail:gnd", "--layer", "top", "--whole", "--id",
        "g",
    ]);
    let (_, v) = p.both_in("board", &["board", "drc", "main"]);
    let d = if v["error"].is_null() {
        &v["result"]
    } else {
        &v["error"]["details"]["report"]
    };
    let mask: Vec<&serde_json::Value> = d["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|x| x["code"] == "drc_mask_clearance")
        .collect();
    assert!(mask.is_empty(), "{mask:#?}");
}

#[test]
fn a_designator_on_a_pad_is_refused_with_fixes_that_land_clean() {
    let p = Pair::breakout();
    p.ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
    ]);
    p.ok(&["board", "place", "main", "R2", "--at", "20,10"]);
    let e = p.fails(
        &["board", "place", "main", "R2", "--ref-at", "-0.5,0"],
        "route_blocked",
        1,
    );
    let f = e["details"]["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["code"] == "silk_over_pad")
        .unwrap_or_else(|| panic!("{e}"))
        .clone();
    let cmd = f["details"]["fixes"][0]["command"]
        .as_str()
        .unwrap()
        .to_owned();
    let args: Vec<&str> = cmd.split_whitespace().skip(1).collect();
    assert_eq!(args[0..4], ["board", "place", "main", "R2"], "{cmd}");
    p.ok(&args);
    // The rest of the breakout is unplaced: DRC fails, its report says.
    let (_, v) = p.both_in("board", &["board", "drc", "main"]);
    let d = &v["error"]["details"]["report"];
    assert!(
        !d["findings"].as_array().unwrap().iter().any(|x| {
            x["refs"].as_array().unwrap().iter().any(|r| r == "main:R2")
                && [
                    "silk_over_pad",
                    "silk_overlap",
                    "designator_unreadable",
                    "designator_under_part",
                ]
                .contains(&x["code"].as_str().unwrap())
        }),
        "{d}"
    );
}

/// Placement by constraint from the CLI (ryueda 7.C): a part put near a
/// pin by the legaliser, the constraint kept and judged; a part moved off
/// it is a finding; re-placing keeps the constraint and the group; the
/// designator moved alone; no room is a typed refusal.
#[test]
fn parts_placed_by_constraint_from_the_cli() {
    let p = Pair::breakout();
    p.ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "26,20", "--id", "main",
    ]);
    p.ok(&["board", "place", "main", "R1", "--at", "10,10"]);
    let v = p.ok(&[
        "board",
        "place",
        "main",
        "R2",
        "--near",
        "R1/2",
        "--within",
        "1mm",
        "--group",
        "pullups",
        // 16.B: its designator clear of R1's pads, DRC's first fix there.
        "--ref-at",
        "0,-1.235001",
        "--ref-rotation",
        "0",
    ]);
    let at = v["placed"][0]["at"].clone();
    assert!(
        v["placed"][0]["legalised"]["tried"].as_u64().unwrap() >= 1,
        "{v}"
    );
    assert!(
        v["placed"][0].get("side").is_none(),
        "a top part says no side"
    );
    let added: Vec<&str> = v["drc"]["added"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["code"].as_str().unwrap())
        .collect();
    assert!(!added.contains(&"placement_constraint_unmet"), "{v}");
    assert!(!added.contains(&"drc_courtyard_overlap"), "{v}");
    let r2 = placement_of(&p, "main", "R2");
    assert_eq!(r2["constraints"][0]["near"], "R1/2", "{r2}");
    assert_eq!(r2["group"], "pullups", "{r2}");
    // Moved 5 mm away by hand: the promise is broken, and said so.
    let x = at[0].as_i64().unwrap() + 5_000_000;
    let ops = json!([{"ref": "R2", "at": [x, at[1]]}]).to_string();
    // 15.A: moved away from its constraint, on purpose (placement_constraint_unmet)
    let m = p.ok(&["board", "place", "main", "--ops", &ops, "--allow-errors"]);
    let unmet = m["drc"]["added"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["code"] == "placement_constraint_unmet")
        .unwrap_or_else(|| panic!("{m}"))
        .clone();
    assert!(unmet["details"]["distance_nm"].as_i64().unwrap() > 1_000_000);
    let r2 = placement_of(&p, "main", "R2");
    assert_eq!(r2["group"], "pullups", "re-placing keeps the group: {r2}");
    assert_eq!(
        r2["constraints"][0]["near"], "R1/2",
        "and the constraint: {r2}"
    );
    // The designator alone: the part stays.
    p.ok(&["board", "place", "main", "R2", "--ref-at", "0,1.5"]);
    let r2b = placement_of(&p, "main", "R2");
    assert_eq!(r2b["at"], r2["at"]);
    assert_eq!(r2b["fields"]["reference"]["at"], json!([0, 1_500_000]));
    let clear = p.ok(&["board", "place", "main", "R2", "--unconstrain", "--ungroup"]);
    assert!(
        clear["drc"]["removed"]
            .as_array()
            .unwrap()
            .contains(&unmet["id"]),
        "{clear}"
    );
    // No room: within 0.01 mm of a pin whose own courtyard is in the way.
    p.fails(
        &[
            "board", "place", "main", "C1", "--near", "R1/1", "--within", "0.01mm",
        ],
        "placement_no_room",
        1,
    );
    p.fails(&["board", "place", "main", "C1"], "invalid_param", 1);
    // A bottom part keeps its side when only its designator moves, and
    // when it is moved without --side (ryueda 17.D's round, finding 7;
    // stage 5 put it on top); --side top turns it over.
    p.ok(&[
        "board", "place", "main", "R1", "--at", "10,10", "--side", "bottom",
    ]);
    // 16.B: 1.235 mm off R1 is the nearest the designator clears its pads.
    p.ok(&[
        "board",
        "place",
        "main",
        "R1",
        "--ref-at",
        "0,1.235001",
        "--ref-rotation",
        "0",
    ]);
    assert_eq!(placement_of(&p, "main", "R1")["side"], "bottom");
    p.ok(&["board", "place", "main", "R1", "--at", "10,10"]);
    assert_eq!(placement_of(&p, "main", "R1")["side"], "bottom");
    p.ok(&[
        "board", "place", "main", "R1", "--at", "10,10", "--side", "top",
    ]);
    assert!(placement_of(&p, "main", "R1").get("side").is_none());
}

/// A placed part given a constraint it already meets stays where it is;
/// one that must move says from where, in the brief answer too (#1263:
/// round rp2040-2's R2 moved 3 mm onto a lane without a word).
#[test]
fn a_placed_part_keeps_its_place_where_its_constraint_holds() {
    let p = Pair::breakout();
    p.ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "26,20", "--id", "main",
    ]);
    p.ok(&["board", "place", "main", "R1", "--at", "10,10"]);
    let first = p.ok(&[
        "board",
        "place",
        "main",
        "R2",
        "--near",
        "R1/2",
        "--within",
        "1mm",
        // 16.B: its designator clear of R1's pads, DRC's first fix there.
        "--ref-at",
        "0,-1.235001",
        "--ref-rotation",
        "0",
    ]);
    let at = first["placed"][0]["at"].clone();
    assert!(first["placed"][0].get("legalised").is_some(), "{first}");
    assert!(
        first["placed"][0].get("moved_from").is_none(),
        "a first place moves nothing: {first}"
    );
    // The same constraint again, no --at: it holds where R2 is, so R2 stays.
    let ops =
        json!([{"ref": "R2", "constraints": [{"near": "R1/2", "within": "1mm"}]}]).to_string();
    let again = p.ok(&["board", "place", "main", "--ops", &ops]);
    assert!(
        again["placed"][0].get("legalised").is_none(),
        "a placed part whose constraint holds stays: {again}"
    );
    assert!(again["placed"][0].get("moved_from").is_none(), "{again}");
    assert!(again.get("moved").is_none(), "{again}");
    assert_eq!(again["placed"][0]["at"], at, "{again}");
    assert_eq!(placement_of(&p, "main", "R2")["at"], at);
    // Moved 5 mm off by hand, then asked again: it must move, and the
    // answer, brief too, says from where.
    let off = json!([at[0].as_i64().unwrap() + 5_000_000, at[1].clone()]);
    let hand = json!([{"ref": "R2", "at": off.clone()}]).to_string();
    // 15.A: moved by hand away from its constraint, on purpose (placement_constraint_unmet)
    p.ok(&["board", "place", "main", "--ops", &hand, "--allow-errors"]);
    let m = p.ok(&["board", "place", "main", "--ops", &ops, "--brief"]);
    assert!(m["drc"]["by_code"].is_object(), "a brief answer: {m}");
    let e = &m["placed"][0];
    assert!(e.get("legalised").is_some(), "{m}");
    assert_eq!(e["moved_from"], off, "{m}");
    assert_eq!(e["at"], at, "back where the legaliser puts it: {m}");
    let mv = &m["moved"][0];
    assert_eq!(mv["refdes"], "R2", "{m}");
    assert_eq!(mv["from"], off, "{m}");
    assert_eq!(mv["to"], at, "{m}");
    let msg = mv["message"].as_str().unwrap();
    assert!(msg.starts_with("moved R2 from ("), "{msg}");
    assert!(msg.ends_with("to meet near R1/2"), "{msg}");
}

/// `board place --help` says a part a constraint moves says so (#1263).
#[test]
fn board_place_help_says_a_moved_part_says_so() {
    let place = board_help(&["place"]);
    assert!(place.contains("moved_from"), "{place}");
}

/// #1095: two parts' designators on one another are a warning naming both,
/// with `--ref-at` as its fix; moving one clears it.
#[test]
fn designators_overlapping_are_a_warning() {
    let p = Pair::breakout();
    p.ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
    ]);
    p.ok(&["board", "place", "main", "R1", "--at", "10,10"]);
    let ops = json!([{"ref": "R2", "at": ["14", "10"], "ref_at": ["-4", "1.26"]}]).to_string();
    let v = p.ok(&["board", "place", "main", "--ops", &ops]);
    let f = v["drc"]["added"]
        .as_array()
        .unwrap()
        .iter()
        // ryueda 16.B: `silk_overlap`, `silk_ref_overlap` its old name.
        .find(|f| f["code"] == "silk_overlap")
        .unwrap_or_else(|| panic!("{v}"))
        .clone();
    assert_eq!(f["severity"], "warning", "{f}");
    assert_eq!(f["refs"].as_array().unwrap().len(), 2, "{f}");
    assert!(f["message"].as_str().unwrap().contains("--ref-at"), "{f}");
    // The other parts aren't placed, so `board drc` exits 1 with its report.
    let d = p.fails(&["board", "drc", "main"], "check_failed", 1);
    assert!(
        d["details"]["report"]["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["id"] == f["id"]),
        "{d}"
    );
    let m = p.ok(&["board", "place", "main", "R2", "--ref-at", "0,1.26"]);
    assert!(
        m["drc"]["removed"].as_array().unwrap().contains(&f["id"]),
        "{m}"
    );
}

/// Groups from the CLI (ryueda 7.C): listed, moved, turned and flipped
/// rigidly, all or nothing; an unknown group refused.
#[test]
fn groups_move_rigidly_from_the_cli() {
    let p = Pair::breakout();
    p.ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
    ]);
    p.ok(&[
        "board", "place", "main", "R1", "--at", "10,10", "--group", "g",
    ]);
    p.ok(&[
        "board", "place", "main", "R2", "--at", "14,10", "--group", "g",
    ]);
    p.ok(&["board", "place", "main", "C1", "--at", "20,10"]);
    let l = p.ok(&["board", "group", "list", "main"]);
    assert_eq!(
        l["groups"],
        json!([{"group": "g", "members": ["r1", "r2"]}]),
        "{l}"
    );
    let m = p.ok(&["board", "group", "move", "main", "g", "--by", "1,2"]);
    assert_eq!(m["moved"].as_array().unwrap().len(), 2, "{m}");
    let at = |r: &str| placement_of(&p, "main", r);
    assert_eq!(at("R1")["at"], json!([11_000_000, 12_000_000]));
    assert_eq!(
        at("C1")["at"],
        json!([20_000_000, 10_000_000]),
        "not a member"
    );
    p.ok(&[
        "board", "group", "move", "main", "g", "--rotate", "90", "--about", "13,12",
    ]);
    assert_eq!(at("R1")["at"], json!([13_000_000, 10_000_000]));
    assert_eq!(at("R1")["rotation_mdeg"], 90_000);
    p.ok(&["board", "group", "flip", "main", "g"]);
    assert_eq!(at("R1")["side"], "bottom");
    p.fails(
        &["board", "group", "move", "main", "nope", "--by", "1,0"],
        "not_found",
        1,
    );
    p.fails(&["board", "group", "move", "main", "g"], "invalid_param", 1);
}

/// #1231, end to end: a keepout of vias alone is no obstacle to a track,
/// and one of tracks alone is walked round (8.B made `Blocks`; ryueda
/// 16.A proves it through the CLI). The box sits on the middle of the
/// longest leg of the route made with nothing in the way.
#[test]
fn keepouts_block_only_what_they_keep() {
    let p = Pair::breakout();
    for args in breakout_board::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let id = breakout_board::BOARD;
    // The round's U1/2 to R1/2 track, taken up so a route has it to make.
    p.ok(&["board", "track", "delete", id, "v33_u1_2"]);
    let route = || {
        let v = p.ok(&[
            "board",
            "route",
            id,
            "--net",
            "rail:v3v3",
            "--from",
            "U1/2",
            "--to",
            "R1/2",
            "--layer",
            "top",
            "--mode",
            "walkaround",
        ]);
        let pts: Vec<(i64, i64)> = v["tracks"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|t| t["track"]["points"].as_array().unwrap().clone())
            .map(|q| (q[0].as_i64().unwrap(), q[1].as_i64().unwrap()))
            .collect();
        for t in v["tracks"].as_array().unwrap() {
            p.ok(&["board", "track", "delete", id, t["id"].as_str().unwrap()]);
        }
        (pts, v)
    };
    let len = |pts: &[(i64, i64)]| -> f64 {
        pts.windows(2)
            .map(|w| {
                let (dx, dy) = ((w[1].0 - w[0].0) as f64, (w[1].1 - w[0].1) as f64);
                (dx * dx + dy * dy).sqrt()
            })
            .sum()
    };
    let (free, _) = route();
    assert!(free.len() >= 2, "{free:?}");
    let leg = free
        .windows(2)
        .max_by_key(|w| (w[1].0 - w[0].0).abs() + (w[1].1 - w[0].1).abs())
        .unwrap();
    let (mx, my) = ((leg[0].0 + leg[1].0) / 2, (leg[0].1 + leg[1].1) / 2);
    let mm = |v: i64| format!("{}", v as f64 / 1e6);
    let rect = format!(
        "{},{},{},{}",
        mm(mx - 100_000),
        mm(my - 100_000),
        mm(mx + 100_000),
        mm(my + 100_000)
    );
    p.ok(&[
        "board", "keepout", "add", id, "--rect", &rect, "--keep", "vias", "--id", "kv",
    ]);
    let (past, v) = route();
    assert_eq!(past, free, "a vias-only keepout makes no detour: {v}");
    p.ok(&["board", "keepout", "delete", id, "kv"]);
    // The square also covers the ground bus's track: kept anyway, since
    // what is judged here is the route round it, not the keepout's write.
    p.ok(&[
        "board",
        "keepout",
        "add",
        id,
        "--rect",
        &rect,
        "--keep",
        "tracks",
        "--id",
        "kt",
        "--allow-errors",
    ]);
    let (round, v) = route();
    assert!(
        len(&round) > len(&free),
        "a tracks keepout is walked round: {v}"
    );
}

/// Keepouts from the CLI (ryueda 7.C): added by rectangle, a via inside
/// it a finding, the keepout edited off it, refused when it doesn't
/// close, deleted.
#[test]
fn keepouts_from_the_cli() {
    let p = Pair::breakout();
    for args in breakout_board::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let id = breakout_board::BOARD;
    // The round's ground via g_u2 sits at (4.85, 2.0).
    // 15.A: the keepout covers via g_u2 on purpose (drc_keepout)
    let k = p.ok(&[
        "board",
        "keepout",
        "add",
        id,
        "--rect",
        "4,1,6,3",
        "--keep",
        "vias",
        "--id",
        "k1",
        "--allow-errors",
    ]);
    assert_eq!(
        k["keepouts"][0]["reference"],
        format!("{id}:keepout/k1"),
        "{k}"
    );
    let added = k["drc"]["added"].as_array().unwrap();
    assert!(
        added.iter().any(|f| f["code"] == "drc_keepout"
            && f["refs"]
                .as_array()
                .unwrap()
                .contains(&json!(format!("{id}:via/g_u2")))),
        "{k}"
    );
    let e = p.ok(&[
        "board",
        "keepout",
        "edit",
        id,
        "k1",
        "--rect",
        "0.5,9,1.5,10",
    ]);
    assert!(!e["drc"]["removed"].as_array().unwrap().is_empty(), "{e}");
    let bad = json!({"start": [0, 0], "edges": [{"type": "line", "to": [1, 1]}, {"type": "line", "to": [1, 0]}]}).to_string();
    p.fails(
        &["board", "keepout", "edit", id, "k1", "--contour", &bad],
        "board_contour_invalid",
        1,
    );
    p.fails(
        &[
            "board", "keepout", "add", id, "--rect", "0,0,1,1", "--keep", "vias", "--layer", "in1",
        ],
        "board_layer_not_found",
        1,
    );
    p.ok(&["board", "keepout", "delete", id, "k1"]);
    p.fails(&["board", "keepout", "delete", id, "k1"], "not_found", 1);
}

/// Rooms from the CLI (ryueda 16.E): added by rectangle with the parts
/// they hold, edited to one side and back to lenient, deleted; an unknown
/// room is `board_room_not_found`.
/// ryueda 16.E: a scoped `sides` rule refuses a placement on the other
/// side, as the legaliser's own constraint does (plan 1584 Task 8's CLI
/// test, written with Task 16's `rules set` keys).
#[test]
fn rules_sides_refuse_a_bottom_placement() {
    let p = Pair::breakout();
    for args in breakout_board::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let id = breakout_board::BOARD;
    p.ok(&[
        "board",
        "rules",
        "add",
        id,
        "u1-top",
        "--scope",
        r#"{"part":"U1"}"#,
        "--priority",
        "10",
        "sides=top",
    ]);
    let e = p.fails(
        &[
            "board", "place", id, "U1", "--side", "bottom", "--near", "R1", "--within", "5mm",
        ],
        "invalid_param",
        1,
    );
    assert_eq!(e["details"]["param"], "side", "{e}");
    assert!(
        e["message"].as_str().unwrap().contains("permit only"),
        "{e}"
    );
}

#[test]
fn rules_show_lists_the_built_in_rule_only_with_builtin() {
    let p = Pair::breakout();
    for args in breakout_board::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let id = breakout_board::BOARD;
    let r = p.ok(&["board", "rules", "show", id]);
    assert!(r.get("builtin").is_none(), "{r}");
    let r = p.ok(&["board", "rules", "show", id, "--builtin"]);
    let b = &r["builtin"][0];
    assert_eq!(b["id"], "ryueda-fine-pitch", "{r}");
    assert_eq!(b["builtin"], true);
    assert_eq!(b["priority"], -1);
    assert_eq!(b["scope"], json!({"part_class": "ryueda-fine-pitch"}));
    assert_eq!(b["set"], json!({"under_parts": "forbid"}));
}

#[test]
fn board_rooms_are_added_edited_and_deleted() {
    let p = Pair::breakout();
    for args in breakout_board::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let id = breakout_board::BOARD;
    let out = p.ok(&[
        "board",
        "room",
        "add",
        id,
        "--id",
        "power",
        "--rect",
        "0,0,20mm,10mm",
        "--parts",
        r#"{"part": "U*"}"#,
        "--strict",
    ]);
    assert_eq!(out["room"], "power", "{out}");
    assert_eq!(out["rooms"][0]["reference"], format!("{id}:room/power"));
    assert!(
        out["drc"].is_object(),
        "a write answers its DRC delta: {out}"
    );
    // A room is a rule: it skips the guard, its findings in the delta.
    let added = out["drc"]["added"].as_array().unwrap();
    assert!(
        added.iter().any(|f| f["code"] == "room_intruder"),
        "the strict room finds the parts in it it doesn't hold: {out}"
    );
    let path = format!("board/boards/{id}/rooms/power.json");
    // The daemon writes the same file as the in-process run.
    let read = || -> Value {
        let d = fs::read_to_string(p.direct.join(&path)).unwrap();
        assert_eq!(fs::read_to_string(p.daemon.join(&path)).unwrap(), d);
        serde_json::from_str(&d).unwrap()
    };
    let f = read();
    assert_eq!(f["kind"], "ryueda.room");
    assert_eq!(f["strict"], true);
    assert_eq!(f["parts"], json!({"part": "U*"}));
    assert!(
        f.get("sides").is_none(),
        "both sides is said by saying nothing"
    );
    p.ok(&[
        "board",
        "room",
        "edit",
        id,
        "power",
        "--sides",
        "top",
        "--no-strict",
    ]);
    let f = read();
    assert_eq!(f["sides"], json!(["top"]));
    assert!(f.get("strict").is_none(), "{f}");
    p.ok(&["board", "room", "edit", id, "power", "--sides", "both"]);
    let f = read();
    assert!(f.get("sides").is_none(), "{f}");
    p.fails(
        &[
            "board",
            "room",
            "add",
            id,
            "--rect",
            "0,0,1,1",
            "--parts",
            r#"{"net": "*"}"#,
        ],
        "invalid_document",
        1,
    );
    p.fails(
        &["board", "room", "add", id, "--rect", "0,0,1,1"],
        "invalid_param",
        1,
    );
    p.ok(&["board", "room", "delete", id, "power"]);
    assert!(!p.direct.join(&path).exists() && !p.daemon.join(&path).exists());
    p.fails(
        &["board", "room", "edit", id, "power", "--strict"],
        "board_room_not_found",
        1,
    );
    p.fails(
        &["board", "room", "delete", id, "power"],
        "board_room_not_found",
        1,
    );
}

/// A room's add with --dry-run answers its checks and writes nothing
/// (ryueda 16.E).
#[test]
fn board_room_add_dry_run_writes_nothing() {
    let p = Pair::breakout();
    for args in breakout_board::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let id = breakout_board::BOARD;
    let out = p.ok(&[
        "board",
        "room",
        "add",
        id,
        "--id",
        "power",
        "--rect",
        "0,0,20mm,10mm",
        "--parts",
        r#"{"part": "U*"}"#,
        "--dry-run",
    ]);
    assert_eq!(out["dry_run"], true, "{out}");
    assert!(out["checks"]["boards"].is_array(), "{out}");
    let path = format!("board/boards/{id}/rooms/power.json");
    assert!(!p.direct.join(&path).exists() && !p.daemon.join(&path).exists());
}

/// `board delete` removes the whole board: its keepouts, pours, drawings
/// and rules too (#1411: an envelope board's keepouts were left behind,
/// and the delete was refused for the fault they made, "has placements
/// but no board.json").
#[test]
fn a_board_with_keepouts_pours_drawings_and_rules_deletes_whole() {
    let p = Pair::breakout();
    for args in breakout_board::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let id = breakout_board::BOARD;
    // 15.A: the keepout covers via g_u2 on purpose (drc_keepout)
    p.ok(&[
        "board",
        "keepout",
        "add",
        id,
        "--rect",
        "4,1,6,3",
        "--keep",
        "vias",
        "--id",
        "k1",
        "--allow-errors",
    ]);
    p.ok(&[
        "board", "pour", "add", id, "--net", "rail:gnd", "--layer", "bottom", "--whole", "--id",
        "gnd",
    ]);
    let line = json!([{"layer": "fab.top", "type": "line", "start": ["1mm", "1mm"], "end": ["3mm", "1mm"], "width_nm": 100_000}]);
    p.ok(&["board", "drawing", "add", id, "--ops", &line.to_string()]);
    p.ok(&["board", "rules", "set", id, "clearance=0.2mm"]);
    p.ok(&["board", "delete", id]);
    assert_eq!(p.ok(&["board", "list"])["boards"], json!([]));
    for top in [&p.direct, &p.daemon] {
        let dir = top.join("board").join("boards").join(id);
        let left: Vec<String> = if dir.exists() {
            tree(&dir).into_keys().collect()
        } else {
            Vec::new()
        };
        assert!(left.is_empty(), "{} keeps {left:?}", dir.display());
    }
}

/// Text and drawings from the CLI (ryueda 7.C): text on the top and the
/// bottom silk, in the silk Gerbers; a line on fab; copper refused;
/// edited and deleted.
#[test]
fn text_and_drawings_from_the_cli() {
    let p = Pair::breakout();
    for args in breakout_board::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let id = breakout_board::BOARD;
    let gto = |dir: &str| -> Vec<u8> {
        let e = std::fs::read_dir(p.direct.join("board").join(dir))
            .unwrap()
            .flatten()
            .find(|e| e.file_name().to_string_lossy().ends_with(".gto"))
            .unwrap();
        std::fs::read(e.path()).unwrap()
    };
    p.ok(&["board", "export", id, "--out", "fab0"]);
    let t = p.ok(&[
        "board", "text", "add", id, "--layer", "silk.top", "--at", "8,10", "--text", "REV A",
        "--id", "rev",
    ]);
    assert_eq!(
        t["drawings"][0]["reference"],
        format!("{id}:drawing/rev"),
        "{t}"
    );
    p.ok(&[
        "board",
        "text",
        "add",
        id,
        "--layer",
        "silk.bottom",
        "--at",
        "8,1",
        "--text",
        "BACK",
        "--size",
        "0.8mm",
    ]);
    let line = json!([{"layer": "fab.top", "type": "line", "start": ["1mm", "1mm"], "end": ["3mm", "1mm"], "width_nm": 100_000}]);
    p.ok(&["board", "drawing", "add", id, "--ops", &line.to_string()]);
    p.fails(
        &[
            "board",
            "text",
            "add",
            id,
            "--layer",
            "copper.top",
            "--at",
            "1,1",
            "--text",
            "X",
        ],
        "invalid_document",
        1,
    );
    p.ok(&[
        "board",
        "drawing",
        "edit",
        id,
        "rev",
        "--ops",
        &json!({"text": "REV B"}).to_string(),
    ]);
    // ryueda 15.C (design 1366): one ask; a list of one is read as it, a
    // second is refused at its index.
    p.ok(&[
        "board",
        "drawing",
        "edit",
        id,
        "rev",
        "--ops",
        &json!([{"text": "REV C"}]).to_string(),
    ]);
    let e = p.fails(
        &[
            "board",
            "drawing",
            "edit",
            id,
            "rev",
            "--ops",
            &json!([{"text": "A"}, {"text": "B"}]).to_string(),
        ],
        "invalid_param",
        1,
    );
    assert_eq!(e["details"]["pointer"], "/ops/1", "{e}");
    assert!(
        e["message"].as_str().unwrap().contains("ryueda batch"),
        "{e}"
    );
    p.ok(&["board", "export", id, "--out", "fabd"]);
    assert_ne!(gto("fab0"), gto("fabd"), "the text is in the top silk");
    for top in [&p.direct, &p.daemon] {
        let gto = std::fs::read_dir(top.join("board/fabd"))
            .unwrap()
            .flatten()
            .find(|e| e.file_name().to_string_lossy().ends_with(".gto"))
            .unwrap();
        let bytes = std::fs::read(gto.path()).unwrap();
        assert!(!bytes.is_empty());
    }
    p.ok(&["board", "drawing", "delete", id, "rev"]);
    p.fails(&["board", "drawing", "delete", id, "rev"], "not_found", 1);
}

/// Board commands take nets by name (ryueda 18.B): a rail by its bare
/// name or `rail:<name>`, in `pour add`, `ratsnest` and `describe`.
#[test]
fn board_commands_take_nets_by_name() {
    let p = Pair::breakout();
    for args in breakout_board::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let id = breakout_board::BOARD;
    let a = p.ok(&[
        "board", "pour", "add", id, "--net", "GND", "--layer", "bottom", "--whole", "--id", "g1",
    ]);
    assert_eq!(a["pours"][0]["pour"]["net"], "rail:gnd", "{a}");
    let r = p.ok(&["board", "ratsnest", id, "--net", "gnd"]);
    let r2 = p.ok(&["board", "ratsnest", id, "--net", "rail:gnd"]);
    assert_eq!(r, r2);
    let d = p.ok(&["board", "describe", id, "--net", "GND"]);
    assert!(d.to_string().contains("rail:gnd"), "{d}");
    p.fails(
        &["board", "describe", id, "--net", "nope"],
        "board_net_not_found",
        1,
    );
    // board near by a net's name is near by its ID (#1757).
    let near = |net: &str| p.ok(&["board", "near", id, "J1/4", "--within", "5mm", "--net", net]);
    assert_eq!(near("SDA"), near("sda"));
    // Refusals of tune, pair and route name the net by its name (#1757).
    let e = p.fails(
        &[
            "board", "tune", id, "SDA", "--track", "t", "--pair", "--skew",
        ],
        "pair_not_found",
        1,
    );
    let m = e["message"].as_str().unwrap();
    assert!(m.contains("net SDA ") && !m.contains("net sda "), "{e}");
    assert_eq!(e["details"]["net_name"], "SDA", "{e}");
    // A name only case tells apart, given in neither case, names both:
    // net_ambiguous, each listed (#1757).
    let (code, v) = p.both_in("board", &["net", "add", "breakout", "Sda", "--id", "sda_b"]);
    assert_eq!(code, 0, "{v}");
    let e = p.fails(
        &[
            "board", "near", id, "J1/4", "--within", "5mm", "--net", "sDa",
        ],
        "net_ambiguous",
        1,
    );
    assert_eq!(e["details"]["nets"].as_array().unwrap().len(), 2, "{e}");
}

/// #1706: --net takes a comma list as well as repeats.
#[test]
fn net_flags_take_comma_lists() {
    let p = Pair::breakout();
    for args in breakout_board::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let id = breakout_board::BOARD;
    let both = p.ok(&["board", "ratsnest", id, "--net", "gnd", "--net", "SDA"]);
    let listed = p.ok(&["board", "ratsnest", id, "--net", "gnd,SDA"]);
    assert_eq!(both, listed);
    let e = p.fails(
        &["board", "ratsnest", id, "--net", "gnd,nope"],
        "board_net_not_found",
        1,
    );
    assert_eq!(e["details"]["net"], "nope", "{e}");
}

/// #1746: a severity is for a code DRC raises. An SI or PI code is refused
/// with the codes that can be set, and nothing is written.
#[test]
fn severities_are_for_codes_drc_raises() {
    let p = Pair::breakout();
    p.ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
    ]);
    let e = p.fails(
        &["board", "rules", "severity", "main", "pi_ir_drop=off"],
        "invalid_param",
        1,
    );
    let codes = e["details"]["codes"].as_array().unwrap();
    assert!(codes.iter().any(|c| c == "drc_keepout"), "{e}");
    assert!(
        !codes.iter().any(|c| c == "pi_ir_drop" || c == "net_short"),
        "{e}"
    );
    assert!(!p.direct.join("board/boards/main/rules.json").exists());
    p.ok(&["board", "rules", "severity", "main", "drc_keepout=warning"]);
}

/// ryueda 20.D: the buck's fabrication document, made, edited, laid out
/// and written, alike in process and through the daemon.
#[test]
fn the_bucks_assembly_document_from_the_cli() {
    let p = Pair::buck();
    for args in buck_board::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let id = buck_board::BOARD;
    let made = p.ok(&["board", "document", "create", id, "--type", "assembly"]);
    assert_eq!(made["document"], "asm", "{made}");
    let shown = p.ok(&["board", "document", "show", id, "asm"]);
    let file = &shown["file"];
    assert_eq!(file["type"], "assembly", "{file}");
    assert!(
        shown["sheets"][0]["views"][0]["at_mm"].is_array(),
        "laid out: {shown}"
    );
    // The BOM table's rows are the lines of the board's own BOM file, as
    // its package writes it.
    let pkg = p.ok(&["board", "export", id, "--out", "pkg", "--no-documents"]);
    let csv = pkg["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["function"] == "bom")
        .unwrap()["name"]
        .as_str()
        .unwrap()
        .to_owned();
    let lines = fs::read_to_string(p.direct.join("board/pkg").join(&csv))
        .unwrap()
        .lines()
        .count()
        - 1;
    let kinds: Vec<&str> = shown["tables"]
        .as_object()
        .unwrap()
        .values()
        .map(|t| t["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["bom", "dnp"], "{shown}");
    assert_eq!(
        shown["tables"]["t1"]["rows"].as_array().unwrap().len(),
        lines,
        "{shown}"
    );
    let text = p.ok(&["board", "document", "describe", id, "asm"])["text"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(text.contains("assembly ("), "{text}");
    // Designators hidden on v1 and values shown.
    let ops = json!([{"op": "set", "id": "v1", "fields": {"designators": false, "values": true}}]);
    p.ok(&[
        "board",
        "document",
        "edit",
        id,
        "asm",
        "--ops",
        &ops.to_string(),
    ]);
    let v1 = &p.ok(&["board", "document", "show", id, "asm"])["file"]["views"]["v1"];
    assert_eq!(v1["designators"], false, "{v1}");
    assert_eq!(v1["values"], true, "{v1}");
    // Its lint: no shared rule fires on a default document, nor a missing
    // BOM (it has one).
    let l = p.ok(&["board", "document", "lint", id, "asm"]);
    for f in l["documents"][0]["findings"].as_array().unwrap() {
        let c = f["code"].as_str().unwrap();
        assert!(
            ![
                "dwg_view_overlap",
                "dwg_outside",
                "dwg_text_overlap",
                "dwg_dimension_crossing",
                "dwg_bom_missing"
            ]
            .contains(&c),
            "{f}"
        );
    }
    p.ok(&["board", "document", "export", id, "asm", "--out", "asm.pdf"]);
    for top in [&p.direct, &p.daemon] {
        let bytes = fs::read(top.join("board/asm.pdf")).unwrap();
        assert!(bytes.starts_with(b"%PDF"));
    }
}

#[test]
fn a_boards_export_writes_its_documents_pdfs() {
    let p = Pair::buck();
    for args in buck_board::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let id = buck_board::BOARD;
    p.ok(&["board", "document", "create", id, "--type", "fabrication"]);
    let a = p.ok(&["board", "export", id, "--out", "fab"]);
    let pdf = a["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["function"] == "drawing")
        .unwrap_or_else(|| panic!("{a}"))["name"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(pdf.ends_with("-fab.pdf"), "{pdf}");
    // The printed answer has neither its offset nor the answer's bytes.
    assert!(!a.to_string().contains("\"offset\""), "{a}");
    assert!(a.get("binary").is_none(), "{a}");
    for top in [&p.direct, &p.daemon] {
        let fab = top.join("board").join("fab");
        let bytes = fs::read(fab.join(&pdf)).unwrap();
        assert!(bytes.starts_with(b"%PDF"), "{pdf}");
        let manifest: Value =
            serde_json::from_str(&fs::read_to_string(fab.join("manifest.json")).unwrap()).unwrap();
        let listed = manifest["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["name"] == pdf.as_str())
            .unwrap();
        assert_eq!(listed["bytes"], bytes.len(), "{listed}");
        assert_eq!(listed["type"], "fabrication", "{listed}");
    }
    // Both ways the same PDF.
    assert_eq!(
        fs::read(p.direct.join("board/fab").join(&pdf)).unwrap(),
        fs::read(p.daemon.join("board/fab").join(&pdf)).unwrap()
    );
    // Without documents, the PDF an earlier export wrote is removed.
    p.ok(&["board", "export", id, "--out", "fab", "--no-documents"]);
    for top in [&p.direct, &p.daemon] {
        assert!(!top.join("board/fab").join(&pdf).exists());
    }
}

/// `show --items` (ryueda 20.F): each sheet's items, each view's and
/// annotation's ranges into them and its place, the same both ways;
/// without it, none.
#[test]
fn document_show_items_gives_each_sheets_items_and_owners() {
    let p = Pair::buck();
    for args in buck_board::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let id = buck_board::BOARD;
    p.ok(&["board", "document", "create", id, "--type", "fabrication"]);
    let plain = p.ok(&["board", "document", "show", id, "fab"]);
    assert!(plain["sheets"][0].get("items").is_none(), "{plain}");
    let v = p.ok(&["board", "document", "show", id, "fab", "--items"]);
    let sheet = &v["sheets"][0];
    let n = sheet["items"].as_array().unwrap().len();
    assert!(n > 100, "{n} items");
    let annotations = sheet["annotations"].as_array().unwrap();
    assert!(annotations.iter().any(|a| a["type"] == "table"));
    for a in annotations {
        for r in a["items"].as_array().unwrap() {
            let (s, e) = (r[0].as_u64().unwrap(), r[1].as_u64().unwrap());
            assert!(s < e && e as usize <= n, "{a}");
        }
    }
    assert!(sheet["views"][0]["placed"]["at_mm"].is_array(), "{sheet}");
}

#[test]
fn the_bucks_fabrication_document_from_the_cli() {
    let p = Pair::buck();
    for args in buck_board::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let id = buck_board::BOARD;
    // A dry run answers the document and writes nothing (15.A).
    let dry = p.ok(&[
        "board",
        "document",
        "create",
        id,
        "--type",
        "fabrication",
        "--dry-run",
    ]);
    assert_eq!(dry["dry_run"], true, "{dry}");
    assert_eq!(
        p.ok(&["board", "document", "list", id])["documents"],
        json!([])
    );
    let made = p.ok(&["board", "document", "create", id, "--type", "fabrication"]);
    assert_eq!(made["document"], "fab", "{made}");
    assert_eq!(made["reference"], format!("{id}:document/fab"));
    // The buck's nets have no impedance targets: the drill, stackup and
    // files (`layers`) tables, and no impedance table (it joins them on a
    // board with targets, as Task 21's unit test holds).
    let kinds: Vec<&str> = made["tables"]
        .as_object()
        .unwrap()
        .values()
        .map(|t| t["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["drill", "stackup", "layers"], "{made}");
    assert!(!kinds.contains(&"impedance"), "{made}");
    let drill = &made["tables"]["t1"]["rows"];
    let total = drill.as_array().unwrap().last().unwrap();
    assert_eq!(total[4], "TOTAL");
    // Every drilled hole once: the total is the count the drill files hold.
    let show = p.ok(&["board", "show", id]);
    assert!(
        total[5].as_str().unwrap().parse::<usize>().unwrap() > 0,
        "{show}"
    );
    // Fields filled, a dimension between two mounting holes added.
    let ops = json!([{"op": "set", "fields": {"fields": {"finish": "ENIG", "class": "2", "material": "FR-4 TG150", "mask_colour": "GREEN", "silk_colour": "WHITE"}}}]);
    let shown = p.ok(&["board", "document", "show", id, "fab"]);
    let dry = p.ok(&[
        "board",
        "document",
        "edit",
        id,
        "fab",
        "--ops",
        &ops.to_string(),
        "--dry-run",
    ]);
    assert_eq!(dry["dry_run"], true, "{dry}");
    assert_eq!(p.ok(&["board", "document", "show", id, "fab"]), shown);
    let edited = p.ok(&[
        "board",
        "document",
        "edit",
        id,
        "fab",
        "--ops",
        &ops.to_string(),
    ]);
    assert_eq!(edited["missing_fields"], json!([]), "{edited}");
    p.ok(&[
        "board",
        "document",
        "dim",
        "add",
        id,
        "fab",
        "--type",
        "linear",
        "--view",
        "v1",
        "--a",
        "outline/e1",
        "--b",
        "outline/e3",
    ]);
    p.fails(
        &[
            "board",
            "document",
            "dim",
            "add",
            id,
            "fab",
            "--type",
            "diameter",
            "--view",
            "v1",
            "--of",
            "hole/nope",
        ],
        "drawing_reference_unresolved",
        1,
    );
    p.fails(
        &["board", "document", "show", id, "nope"],
        "board_document_not_found",
        1,
    );
    let laid = p.ok(&["board", "document", "layout", id, "fab", "--dry-run"]);
    assert_eq!(laid["dry_run"], true);
    // A clean per-member merge can leave a dimension on a view the other
    // side removed (ours removes v2, theirs adds d3 on it): layout refuses
    // that document, in process and through the daemon, and never panics.
    let rel = format!("board/boards/{id}/documents/fab.json");
    let good = fs::read_to_string(p.direct.join(&rel)).unwrap();
    let file: Value = serde_json::from_str(&good).unwrap();
    let mut base = file.clone();
    base["views"]["v2"] = base["views"]["v1"].clone();
    let mut ours = base.clone();
    ours["views"].as_object_mut().unwrap().remove("v2");
    let mut theirs = base.clone();
    let mut d3 = base["annotations"]["d1"].clone();
    d3["view"] = json!("v2");
    theirs["annotations"]["d3"] = d3;
    let m = ryueda::merge::merge(Some(&base), &ours, &theirs);
    assert!(m.is_clean(), "{:?}", m.conflicts);
    p.write(&rel, &serde_json::to_string(&m.value).unwrap());
    for dry in [true, false] {
        let mut args = vec!["board", "document", "layout", id, "fab"];
        if dry {
            args.push("--dry-run");
        }
        let e = p.fails(&args, "invalid_document", 1);
        assert_eq!(e["details"]["pointer"], "/annotations/d3/view", "{e}");
    }
    p.write(&rel, &good);
    let text = p.ok(&["board", "document", "describe", id, "fab"]);
    assert!(
        text["text"].as_str().unwrap().contains("drill table"),
        "{text}"
    );
    for (out, magic) in [
        ("fab.pdf", &b"%PDF-"[..]),
        ("fab.svg", &b"<"[..]),
        ("fab.dxf", &b"  0"[..]),
    ] {
        p.ok(&["board", "document", "export", id, "fab", "--out", out]);
        for dir in [&p.direct, &p.daemon] {
            let bytes = std::fs::read(dir.join("board").join(out)).unwrap();
            assert!(bytes.starts_with(magic), "{out}");
        }
    }
    p.ok(&["board", "document", "render", id, "fab", "--out", "fab.png"]);
    // The two runs wrote the same bytes.
    for out in ["fab.pdf", "fab.svg", "fab.dxf", "fab.png"] {
        assert_eq!(
            std::fs::read(p.direct.join("board").join(out)).unwrap(),
            std::fs::read(p.daemon.join("board").join(out)).unwrap(),
            "{out}"
        );
    }
    // The document is a project file that check reads clean.
    let report = p.ok(&["check"]);
    assert_eq!(report["errors"], 0, "{report}");
    // Its drawing lint is in check: clean here, a warning for a note
    // asking for a field nobody fills, an error once a severity says so.
    assert_eq!(report["documents"]["errors"], 0, "{report}");
    assert_eq!(report["documents"]["warnings"], 0, "{report}");
    let note = json!([{"op": "add", "kind": "annotation", "id": "n9", "value": {"type": "note", "sheet": "s1", "text": "LOT {lot}"}}]);
    p.ok(&[
        "board",
        "document",
        "edit",
        id,
        "fab",
        "--ops",
        &note.to_string(),
    ]);
    let report = p.ok(&["check"]);
    let docs = &report["documents"];
    assert_eq!(docs["errors"], 0, "{report}");
    // The new note lands on n1 too: a text overlap beside the field.
    let codes: Vec<&str> = docs["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["code"].as_str().unwrap())
        .collect();
    assert_eq!(codes, ["dwg_field_missing", "dwg_text_overlap"], "{report}");
    assert_eq!(docs["warnings"], 2, "{report}");
    assert_eq!(docs["findings"][0]["details"]["field"], "lot", "{report}");
    p.ok(&["lint", "configure", "--severity", "dwg_field_missing=error"]);
    p.fails(&["check"], "check_failed", 1);
    p.ok(&[
        "lint",
        "configure",
        "--severity",
        "dwg_field_missing=warning",
    ]);
    let gone = json!([{"op": "remove", "id": "n9"}]);
    p.ok(&[
        "board",
        "document",
        "edit",
        id,
        "fab",
        "--ops",
        &gone.to_string(),
    ]);
    assert_eq!(p.ok(&["check"])["documents"]["warnings"], 0);
    let dry = p.ok(&[
        "board",
        "document",
        "rename",
        id,
        "fab",
        "fab-main",
        "--dry-run",
    ]);
    assert_eq!(dry["dry_run"], true, "{dry}");
    p.ok(&["board", "document", "rename", id, "fab", "fab-main"]);
    let dry = p.ok(&["board", "document", "delete", id, "fab-main", "--dry-run"]);
    assert_eq!(dry["dry_run"], true, "{dry}");
    assert_eq!(
        p.ok(&["board", "document", "list", id])["documents"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    p.ok(&["board", "document", "delete", id, "fab-main"]);
    assert_eq!(
        p.ok(&["board", "document", "list", id])["documents"],
        json!([])
    );
    // Through the daemon a document's write is logged and undone.
    let run = |args: &[&str]| p.run_in(&p.daemon, "board", args);
    assert_eq!(
        run(&["board", "document", "create", id, "--type", "custom"]).0,
        0
    );
    let (_, h) = run(&["history"]);
    assert!(
        h["result"]["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["method"] == "board.document.create"),
        "{h}"
    );
    let (code, u) = run(&["undo"]);
    assert_eq!(code, 0, "{u}");
    let (_, l) = run(&["board", "document", "list", id]);
    assert_eq!(l["result"]["documents"], json!([]), "{l}");
    // An edit is undone too, back to the document it edited.
    assert_eq!(
        run(&["board", "document", "create", id, "--type", "fabrication"]).0,
        0
    );
    let (_, before) = run(&["board", "document", "show", id, "fab"]);
    let ops = json!([{"op": "set", "fields": {"fields": {"finish": "ENIG"}}}]).to_string();
    let (code, e) = run(&["board", "document", "edit", id, "fab", "--ops", &ops]);
    assert_eq!(code, 0, "{e}");
    assert_eq!(e["result"]["file"]["fields"]["finish"], "ENIG", "{e}");
    let (_, h) = run(&["history"]);
    assert!(
        h["result"]["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["method"] == "board.document.edit"),
        "{h}"
    );
    let (code, u) = run(&["undo"]);
    assert_eq!(code, 0, "{u}");
    let (_, after) = run(&["board", "document", "show", id, "fab"]);
    assert_eq!(after["result"]["file"], before["result"]["file"], "{after}");
    assert!(after["result"]["file"]["fields"].get("finish").is_none());
}

/// Pours from the CLI (ryueda 7.D): a ground plane on the round's board,
/// its fill reaching the ground pads with spokes and clear of every
/// other net (DRC clean), shown, edited to solid, deleted.
#[test]
fn pours_from_the_cli() {
    let p = Pair::breakout();
    for args in breakout_board::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let id = breakout_board::BOARD;
    let a = p.ok(&[
        "board", "pour", "add", id, "--net", "rail:gnd", "--layer", "bottom", "--whole", "--id",
        "gnd",
    ]);
    assert_eq!(a["pours"][0]["reference"], format!("{id}:pour/gnd"), "{a}");
    let errors = a["drc"]["errors"].as_u64().unwrap();
    assert_eq!(errors, 0, "the plane is DRC clean: {a}");
    let s = p.ok(&["board", "show", id, "--pours"]);
    let gnd = &s["pours"][0];
    assert!(
        gnd["area_nm2"].as_str().unwrap().parse::<i128>().unwrap() > 0,
        "{gnd}"
    );
    assert!(!gnd["regions"].as_array().unwrap().is_empty());
    assert_eq!(gnd["rules"]["clearance_nm"]["source"], "preset:jlc-2l");
    assert_eq!(gnd["priority"], 0, "{gnd}");
    assert!(
        s.get("tracks").is_none() && s.get("vias").is_none(),
        "asked only"
    );
    // Tracks and vias, asked (the Properties of ryueda-app's board owners).
    let s = p.ok(&["board", "show", id, "--tracks", "--vias"]);
    let track = s["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == "gnd_bus")
        .unwrap();
    assert_eq!(track["reference"], format!("{id}:track/gnd_bus"), "{track}");
    assert_eq!(
        (&track["net"], &track["layer"]),
        (&json!("rail:gnd"), &json!("copper.bottom")),
        "{track}"
    );
    assert!(track["width_nm"].as_i64().unwrap() > 0, "{track}");
    let via = s["vias"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["id"] == "g_u2")
        .unwrap();
    assert_eq!(via["reference"], format!("{id}:via/g_u2"), "{via}");
    assert_eq!(
        (&via["net"], &via["from"], &via["to"]),
        (
            &json!("rail:gnd"),
            &json!("copper.top"),
            &json!("copper.bottom")
        ),
        "{via}"
    );
    assert!(
        via["drill_nm"].as_i64().unwrap() > 0
            && via["diameter_nm"].as_i64().unwrap() > via["drill_nm"].as_i64().unwrap(),
        "{via}"
    );
    let e = p.ok(&[
        "board",
        "pour",
        "edit",
        id,
        "gnd",
        "--connect",
        "solid",
        "--clearance",
        "0.3mm",
    ]);
    assert_eq!(e["pours"][0]["pour"]["connect"], "solid", "{e}");
    p.fails(
        &[
            "board", "pour", "add", id, "--net", "nope", "--layer", "top", "--whole",
        ],
        "board_net_not_found",
        1,
    );
    p.fails(
        &[
            "board", "pour", "add", id, "--net", "rail:gnd", "--layer", "in1", "--whole",
        ],
        "board_layer_not_found",
        1,
    );
    p.fails(
        &[
            "board", "pour", "add", id, "--net", "rail:gnd", "--layer", "top",
        ],
        "invalid_param",
        1,
    );
    p.ok(&["board", "pour", "delete", id, "gnd"]);
}

/// A pad's mask and paste openings resolve on its net's class and pair
/// (ryueda 16.B), so the daemon's kept state is rebuilt when a net moves
/// class: after `rail edit --class`, its DRC answers what a process
/// building the board fresh does, and the wide openings are seen. (The
/// daemon's rules key holds every net's class; the pieces' hash holds it
/// too, for the pair case below, which the key doesn't.)
#[test]
fn a_class_change_rebuilds_the_kept_openings() {
    let p = Pair::breakout();
    for args in breakout_board::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let id = breakout_board::BOARD;
    p.ok(&["class", "add", "Wide", "--id", "wide"]);
    p.ok(&[
        "board",
        "rules",
        "add",
        id,
        "wide",
        "--scope",
        r#"{"class":"wide"}"#,
        "--priority",
        "5",
        "mask.expansion=0.4mm",
    ]);
    let drc = ["board", "drc", id];
    let before = p.both_in("board", &drc);
    // Into the class, in both folders: the wide openings find errors
    // (drc_mask_clearance), which the write is let through with.
    let (code, v) = p.both_in(
        "board",
        &["rail", "edit", "gnd", "--class", "wide", "--allow-errors"],
    );
    assert_eq!(code, 0, "{v}");
    let kept = p.run_in(&p.daemon, "board", &drc);
    let mut fresh = p.command_in(&p.daemon, "board", &drc);
    fresh.env("RYUEDA_NO_DAEMON", "1");
    let fresh = parse(fresh.output().unwrap(), &p.daemon);
    assert_eq!(kept, fresh, "the daemon's openings after a class change");
    assert_ne!(kept, before, "gnd's pads' openings grew 0.4 mm");
    assert!(
        kept.1["error"]["details"]["report"]["by_code"]["drc_mask_clearance"].as_u64() > Some(0),
        "{kept:?}"
    );
}

/// The same for a pair (the review of 16.B): pair membership is no part
/// of the daemon's rules key, so only the pieces' own hash sees BOOT
/// paired with PH, where a rule scoped to pairs widens their openings.
#[test]
fn a_pair_change_rebuilds_the_kept_openings() {
    let p = Pair::buck_board();
    let id = buck_board::BOARD;
    p.ok(&[
        "board",
        "rules",
        "add",
        id,
        "paired",
        "--scope",
        r#"{"diff_pair":"*"}"#,
        "--priority",
        "5",
        "mask.expansion=0.4mm",
    ]);
    let drc = ["board", "drc", id];
    let before = p.both_in("board", &drc);
    let (code, v) = p.both_in(
        "board",
        &[
            "net",
            "edit",
            "buck/boot",
            "--pair-with",
            "ph",
            "--polarity",
            "p",
            // The wide openings find errors; before the fix the daemon's
            // guard, judging stale openings, let this through without.
            "--allow-errors",
        ],
    );
    assert_eq!(code, 0, "{v}");
    let kept = p.run_in(&p.daemon, "board", &drc);
    let mut fresh = p.command_in(&p.daemon, "board", &drc);
    fresh.env("RYUEDA_NO_DAEMON", "1");
    let fresh = parse(fresh.output().unwrap(), &p.daemon);
    assert_eq!(kept, fresh, "the daemon's openings after a pair change");
    assert_ne!(kept, before, "BOOT's and PH's openings grew 0.4 mm");
}

/// The daemon's kept board state (ryueda 7.E) answers what a process
/// reading the files does: after writes (`both_in` compares the two),
/// after an undo, and after an edit from outside the session.
#[test]
fn a_kept_board_answers_as_a_fresh_one() {
    let p = Pair::breakout();
    for args in breakout_board::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let id = breakout_board::BOARD;
    let drc = ["board", "drc", id];
    p.both_in("board", &drc);
    p.ok(&[
        "board",
        "track",
        "add",
        id,
        "--net",
        "rail:gnd",
        "--layer",
        "bottom",
        "--path",
        "22,3",
        "24,3",
        "--id",
        "k1",
        "--allow-errors",
    ]);
    p.both_in("board", &drc);
    // Undo, in the daemon's folder only: the daemon's answer, then a
    // process reading that folder's files.
    let (code, v) = p.run_in(&p.daemon, "board", &["undo"]);
    assert_eq!(code, 0, "{v}");
    let kept = p.run_in(&p.daemon, "board", &drc);
    let mut fresh = p.command_in(&p.daemon, "board", &drc);
    fresh.env("RYUEDA_NO_DAEMON", "1");
    let fresh = parse(fresh.output().unwrap(), &p.daemon);
    assert_eq!(kept, fresh, "after an undo");
    // The other folder catches up by a delete, so the two match again.
    let (code, v) = p.run_in(&p.direct, "board", &["board", "track", "delete", id, "k1"]);
    assert_eq!(code, 0, "{v}");
    p.both_in("board", &drc);
    // An edit from outside: a placement file rewritten on disk, in both.
    let dir = p.daemon.join("board/boards").join(id).join("placements");
    let f = fs::read_dir(&dir).unwrap().flatten().next().unwrap().path();
    let rel = f
        .strip_prefix(&p.daemon)
        .unwrap()
        .to_string_lossy()
        .replace('\\', "/");
    let mut v: Value = serde_json::from_str(&fs::read_to_string(&f).unwrap()).unwrap();
    v["rotation_mdeg"] = json!(90_000);
    let text = ryueda::canonical::to_string(&v);
    for top in [&p.direct, &p.daemon] {
        fs::write(top.join(&rel), &text).unwrap();
    }
    p.both_in("board", &drc);
}

/// A board write through the daemon publishes `board.checked` to a
/// watcher of `boards` (ryueda 7.E), with what the write added and the
/// board's counts.
#[test]
fn board_writes_publish_board_checked() {
    let p = Pair::breakout();
    for args in breakout_board::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let id = breakout_board::BOARD;
    let watch = p.command_in(
        &p.daemon,
        "board",
        &[
            "--as",
            "watcher",
            "watch",
            "--topic",
            "boards",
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
    let attached = || {
        let (_, v) = p.run_in(&p.daemon, "board", &["participants"]);
        v["result"]["participants"]
            .as_array()
            .is_some_and(|l| l.iter().any(|x| x["name"] == "watcher"))
    };
    for _ in 0..200 {
        if attached() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    // Nothing says when the watcher has subscribed: write and undo until
    // it has heard two changes.
    let mut added = false;
    while !waiting.is_finished() {
        let args: &[&str] = if added {
            &["undo"]
        } else {
            &[
                "board",
                "track",
                "add",
                id,
                "--net",
                "rail:gnd",
                "--layer",
                "bottom",
                "--path",
                "2,9",
                "3,9",
                "--id",
                "k1",
                "--allow-errors",
            ]
        };
        let (code, v) = p.run_in(&p.daemon, "board", args);
        assert_eq!(code, 0, "{v}");
        added = !added;
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let out = waiting.join().unwrap();
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    let notes = v["result"]["notifications"].as_array().unwrap();
    assert!(!notes.is_empty(), "{v}");
    for n in notes {
        assert_eq!(n["method"], "board.checked", "{v}");
        assert_eq!(n["params"]["board"], format!("board/{id}"), "{v}");
        assert!(n["params"]["errors"].is_u64(), "{v}");
        assert!(n["params"]["delta"]["added"].is_array(), "{v}");
    }
}

/// `board ratsnest` (ryueda 7.E): the breakout routed is an empty
/// ratsnest; a track removed gives the connection it made, with its
/// layers and points; `--net` and `--ref` narrow it.
#[test]
fn ratsnest_from_the_cli() {
    let p = Pair::breakout();
    for args in breakout_board::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let id = breakout_board::BOARD;
    let r = p.ok(&["board", "ratsnest", id]);
    assert_eq!(r["connections"].as_array().unwrap().len(), 0, "{r}");
    p.ok(&["board", "track", "delete", id, "sda"]);
    let r = p.ok(&["board", "ratsnest", id]);
    let c = &r["connections"][0];
    assert_eq!(c["net"], "sda", "{r}");
    assert!(c["distance_nm"].as_i64().unwrap() > 0, "{r}");
    assert!(c["a_at"].is_array() && c["b_layer"].is_string(), "{r}");
    let scl = p.ok(&["board", "ratsnest", id, "--net", "scl"]);
    assert_eq!(scl["connections"].as_array().unwrap().len(), 0, "{scl}");
    let u1 = p.ok(&["board", "ratsnest", id, "--ref", "U1"]);
    assert!(!u1["connections"].as_array().unwrap().is_empty(), "{u1}");
    // By its occurrence path too: the same connections (a review of 7.E
    // found the path validated and then matched nothing).
    let path = p.ok(&["board", "ratsnest", id, "--ref", "s1/u1"]);
    assert_eq!(path["connections"], u1["connections"], "{path}");
    // Drawn over the layers, with the open net's findings marked.
    let r = p.ok(&[
        "board",
        "render",
        id,
        "--out",
        "nest.svg",
        "--ratsnest",
        "--findings",
    ]);
    assert!(r.get("layers").is_some(), "{r}");
    let svg = fs::read_to_string(p.daemon.join("board/nest.svg")).unwrap();
    assert!(svg.contains("<path"), "the ratsnest and marks are drawn");
    p.fails(&["board", "ratsnest", id, "--ref", "Z9"], "not_found", 1);
    p.fails(
        &["board", "ratsnest", id, "--net", "nope"],
        "board_net_not_found",
        1,
    );
}

/// #1077: `ryueda config` reads and writes this machine's preferences.
#[test]
fn config_gets_and_sets_a_preference() {
    let d = tempfile::tempdir().unwrap();
    let run = d.path().join("run");
    let config = |args: &[&str]| {
        parse(
            ryueda(&run)
                .current_dir(d.path())
                .arg("config")
                .args(args)
                .output()
                .unwrap(),
            d.path(),
        )
    };
    let (code, v) = config(&["get", "pdm.dependents"]);
    assert_eq!(
        (code, &v["result"]["value"], &v["result"]["default"]),
        (0, &json!([]), &json!(true)),
        "{v}"
    );
    let (code, v) = config(&["set", "pdm.dependents", r#"["../boards"]"#]);
    assert_eq!(
        (code, &v["result"]["value"]),
        (0, &json!(["../boards"])),
        "{v}"
    );
    let file = fs::read_to_string(d.path().join("config/preferences.json")).unwrap();
    assert!(file.contains("\"pdm.dependents\""), "{file}");
    let (_, v) = config(&["get"]);
    assert!(
        v["result"]["preferences"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["key"] == "pdm.dependents" && p["default"] == false),
        "{v}"
    );
    let (code, v) = config(&["set", "pdm.dependents", "../boards"]);
    assert_ne!(code, 0);
    assert_eq!(v["error"]["code"], "invalid_setting", "{v}");
    let (code, v) = config(&["get", "nope"]);
    assert_ne!(code, 0);
    assert_eq!(v["error"]["code"], "unknown_setting", "{v}");
    assert_eq!(config(&["set", "pdm.dependents", "[]"]).0, 0);
    assert_eq!(
        config(&["get", "pdm.dependents"]).1["result"]["default"],
        true,
        "its default: gone"
    );
    // ryueda 15.C: a value from a file (its line ending dropped) or stdin.
    fs::write(d.path().join("deps.json"), "[\"../boards\"]\n").unwrap();
    let (code, v) = config(&["set", "pdm.dependents", "@deps.json"]);
    assert_eq!(
        (code, &v["result"]["value"]),
        (0, &json!(["../boards"])),
        "{v}"
    );
    let out = ryueda(&run)
        .current_dir(d.path())
        .args(["config", "set", "pdm.dependents", "-"])
        .write_stdin("[\"../other\"]")
        .output()
        .unwrap();
    let (code, v) = parse(out, d.path());
    assert_eq!(
        (code, &v["result"]["value"]),
        (0, &json!(["../other"])),
        "{v}"
    );
    let (code, v) = config(&["set", "pdm.dependents", "@nope.json"]);
    assert_eq!(
        (code, v["error"]["code"].as_str()),
        (1, Some("invalid_param")),
        "{v}"
    );
}

/// A footprint by ops (ryueda 7.F): one pad, a courtyard, a reference.
const PAD_FP: &str = r#"[
    {"op": "add", "pad": null, "number": "1", "kind": "smd", "shape": "rect", "at": [0, 0], "size": ["1", "1"], "layers": ["copper.top", "mask.top"]},
    {"op": "add", "graphic": null, "type": "rect", "layer": "courtyard.top", "start": ["-1", "1"], "end": ["1", "-1"], "width": "0.05"},
    {"op": "add", "field": "reference", "layer": "silk.top", "at": [0, "1.5"], "size": ["1", "1"], "thickness": "0.15"}
]"#;

/// `footprint show` gives each side's courtyard and the boxes (ryueda
/// 8.A), in the footprint's frame, in nanometres.
#[test]
fn footprint_show_gives_courtyard_and_boxes() {
    let p = Pair::projects();
    p.ok(&[
        "footprint",
        "create",
        "F",
        "--mount",
        "smd",
        "--ops",
        PAD_FP,
    ]);
    let v = p.ok(&["footprint", "show", "f"]);
    assert_eq!(
        v["courtyard"]["top"]["box"],
        json!([[-1_000_000, -1_000_000], [1_000_000, 1_000_000]]),
        "{v}"
    );
    assert_eq!(v["courtyard"]["top"]["open"], json!(false));
    assert!(v["courtyard"].get("bottom").is_none(), "{v}");
    assert_eq!(
        v["bbox"]["pads"],
        json!([[-500_000, -500_000], [500_000, 500_000]])
    );
    // Everything drawn: the courtyard's stroke reaches past its line.
    assert_eq!(
        v["bbox"]["all"],
        json!([[-1_025_000, -1_025_000], [1_025_000, 1_025_000]])
    );
    p.ok(&["footprint", "create", "Bare"]);
    let v = p.ok(&["footprint", "show", "bare"]);
    assert!(v.get("courtyard").is_none(), "{v}");
}

#[test]
fn a_footprint_is_created_from_the_cli() {
    let p = Pair::projects();
    let made = p.ok(&[
        "footprint",
        "create",
        "Test_Pad",
        "--mount",
        "smd",
        "--ops",
        PAD_FP,
    ]);
    assert_eq!(made["reference"], "lib/self/footprint/test_pad", "{made}");
    assert_eq!(made["path"], "library/footprints/test_pad.json");
    assert_eq!(made["added"], json!(["p1", "g1"]));
    assert_eq!(
        made["footprint"]["pads"]["p1"]["size"],
        json!([1_000_000, 1_000_000])
    );
    assert_eq!(made["footprint"]["mount"], "smd");
    assert_eq!(made["faults"], json!([]));
    let again = p.ok(&["footprint", "create", "Test_Pad"]);
    assert_eq!(again["reference"], "lib/self/footprint/test_pad-2");
    p.fails(
        &["footprint", "create", "X", "--id", "test_pad"],
        "duplicate_id",
        1,
    );
    p.fails(
        &["footprint", "create", "X", "--mount", "glued"],
        "invalid_param",
        1,
    );
    // A write that would leave a fault is refused, with every fault.
    let e = p.fails(
        &["footprint", "create", "Bad", "--ops", r#"[{"op": "add", "pad": null, "kind": "smd", "shape": "rect", "at": [0, 0], "size": [0, 1], "layers": ["copper.top"]}]"#],
        "library_pad_invalid",
        1,
    );
    assert_eq!(e["details"]["faults"][0]["details"]["pointer"], "/pads/p1");
    let gone = p.ok(&["footprint", "delete", "test_pad-2"]);
    assert_eq!(gone["deleted"], "lib/self/footprint/test_pad-2");
    p.fails(&["footprint", "delete", "test_pad-2"], "not_found", 1);
    let r = p.ok(&["footprint", "render", "test_pad", "--out", "fp.svg"]);
    assert_eq!(r["footprint"], "lib/self/footprint/test_pad", "{r}");
    assert!(r.get("board").is_none(), "{r}");
    let svg = fs::read_to_string(p.daemon.join("board/fp.svg")).unwrap();
    assert!(svg.contains("<path"), "the footprint is drawn");
    let r = p.ok(&[
        "footprint",
        "render",
        "test_pad",
        "--out",
        "fp.png",
        "--layer",
        "copper.top",
        "--size",
        "200",
    ]);
    assert_eq!(
        (r["width"].as_u64(), r["layers"].clone()),
        (Some(200), json!(["copper.top"]))
    );
    p.fails(
        &[
            "footprint",
            "render",
            "test_pad",
            "--out",
            "x.svg",
            "--layer",
            "copper.in9",
        ],
        "invalid_param",
        1,
    );
    // A footprint failing its own checks (written by hand: no command
    // makes one) isn't drawn; its faults say why.
    p.write(
        "board/library/footprints/far.json",
        r#"{"format":1,"kind":"ryueda.footprint","name":"Far","graphics":{"g1":{"layer":"courtyard.top","type":"arc","start":[0,0],"mid":[80000,1099511627776],"end":[0,360000],"width_nm":640000}}}"#,
    );
    p.fails(
        &["footprint", "render", "far", "--out", "far.svg"],
        "library_out_of_range",
        1,
    );
    let bad = p.ok(&["footprint", "create", "Short", "--ops", r#"[
        {"op": "add", "pad": null, "number": "1", "kind": "smd", "shape": "rect", "at": ["-0.4", 0], "size": ["1", "1"], "layers": ["copper.top"]},
        {"op": "add", "pad": null, "number": "2", "kind": "smd", "shape": "rect", "at": ["0.4", 0], "size": ["1", "1"], "layers": ["copper.top"]}
    ]"#]);
    let codes = |v: &Value| -> Vec<String> {
        v.as_array()
            .unwrap()
            .iter()
            .map(|f| f["code"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(
        codes(&bad["findings"]),
        ["footprint_pads_overlap", "footprint_no_reference"],
        "{bad}"
    );
    // Overlapping pads are a warning (KiCad stacks lands on purpose).
    let e = p.ok(&["lib", "check", "--footprint", "short"]);
    let fps = e["footprints"].as_array().unwrap();
    assert_eq!(fps.len(), 1, "{e}");
    assert_eq!(fps[0]["reference"], "lib/self/footprint/short");
    assert_eq!(
        (e["errors"].as_u64(), e["warnings"].as_u64()),
        (Some(0), Some(2)),
        "{e}"
    );
    let clean = p.ok(&["lib", "check", "--footprint", "test_pad"]);
    assert_eq!(clean["footprints"][0]["findings"], json!([]), "{clean}");
    assert!(
        clean.get("symbols").is_none() || clean["symbols"] == json!([]),
        "{clean}"
    );
    let only = p.ok(&["lib", "check", "--code", "footprint_pads_overlap"]);
    assert_eq!(only["footprints"].as_array().unwrap().len(), 1, "{only}");
    p.fails(
        &["lib", "check", "--footprint", "short", "--symbol", "x"],
        "invalid_param",
        1,
    );
}

/// `--ops` read typed (ryueda 15.C): a fault names the field at fault
/// and what it wanted (#1574's drill), and one op alone is a list of one.
#[test]
fn footprint_ops_faults_point_at_the_field() {
    let p = Pair::projects();
    let e = p.fails(
        &["footprint", "create", "Hole", "--ops", r#"[{"op": "add", "pad": null, "kind": "npth", "shape": "circle", "at": [0, 0], "size": ["3", "3"], "drill": {"diameter": "3"}, "layers": ["copper.all"]}]"#],
        "invalid_param",
        1,
    );
    assert_eq!(e["details"]["pointer"], "/ops/0/drill/shape", "{e}");
    let e = p.fails(
        &["footprint", "create", "X", "--ops", r#"[{"op": "add", "graphic": null, "type": "rect", "layer": "courtyard.top", "keeps": ["tracks"]}]"#],
        "invalid_param",
        1,
    );
    assert_eq!(e["details"]["pointer"], "/ops/0/keeps", "{e}");
    assert!(
        e["details"]["known"]
            .as_array()
            .unwrap()
            .contains(&json!("width")),
        "{e}"
    );
    let made = p.ok(&[
        "footprint", "create", "One", "--ops",
        r#"{"op": "add", "pad": null, "number": "1", "kind": "smd", "shape": "rect", "at": [0, 0], "size": ["1", "1"], "layers": ["copper.top"]}"#,
    ]);
    assert_eq!(made["added"], json!(["p1"]), "{made}");
}

#[test]
fn a_footprint_is_edited_and_its_boards_are_checked_again() {
    let p = Pair::breakout();
    for args in breakout_board::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let shown = p.ok(&["footprint", "show", "r_0402"]);
    let rev = shown["revision"].as_str().unwrap().to_owned();
    // Pads grown into each other: the boards placing R_0402 hear of it.
    // 15.A: pads grown into each other on purpose (net_short)
    let e = p.ok(&[
        "footprint", "edit", "r_0402", "--expect", &rev, "--description", "grown",
        "--tag", "resistor", "--tag", "0402", "--flag", "exclude_from_bom",
        "--ops", r#"[{"op": "set", "pad": "p1", "size": ["1.2", "0.62"]}, {"op": "set", "pad": "p2", "size": ["1.2", "0.62"]}]"#,
"--allow-errors",
]);
    assert_eq!(e["footprint"]["description"], "grown", "{e}");
    assert_eq!(e["footprint"]["tags"], json!(["resistor", "0402"]));
    assert_eq!(e["footprint"]["flags"], json!(["exclude_from_bom"]));
    let boards = e["boards"].as_array().unwrap();
    assert_eq!(boards.len(), 1, "{e}");
    assert_eq!(
        boards[0]["board"],
        format!("board/{}", breakout_board::BOARD)
    );
    assert!(boards[0]["drc"]["errors"].as_u64().unwrap() > 0, "{e}");
    // Taking pad 2 away while R_0402's component maps it is refused.
    let e = p.fails(
        &[
            "footprint",
            "edit",
            "r_0402",
            "--ops",
            r#"[{"op": "remove", "pad": "p2"}]"#,
        ],
        "has_dependents",
        1,
    );
    assert_eq!(e["details"]["pads"], json!(["2"]), "{e}");
    p.fails(
        &["footprint", "edit", "r_0402", "--expect", &rev],
        "conflict",
        1,
    );
    p.fails(&["footprint", "edit", "nope"], "not_found", 1);
    let e = p.ok(&["footprint", "edit", "r_0402", "--no-flags", "--no-tags"]);
    assert_eq!(
        (e["footprint"].get("flags"), e["footprint"].get("tags")),
        (None, None),
        "{e}"
    );
    let e = p.fails(&["footprint", "delete", "r_0402"], "has_dependents", 1);
    assert!(
        !e["details"]["dependents"].as_array().unwrap().is_empty(),
        "{e}"
    );
}

/// Footprints by command through the daemon: each write is in the
/// activity log, undone and redone, and a watcher of `project` hears of
/// it (ryueda 7.F).
#[test]
fn footprint_writes_undo_and_redo_through_the_daemon() {
    let p = Pair::projects();
    p.ok(&["footprint", "create", "Test_Pad", "--ops", PAD_FP]);
    let path = p.daemon.join("board/library/footprints/test_pad.json");
    assert!(path.exists());
    let (code, v) = p.run_in(
        &p.daemon,
        "board",
        &["footprint", "edit", "test_pad", "--description", "d"],
    );
    assert_eq!(code, 0, "{v}");
    let log = p.run_in(&p.daemon, "board", &["history"]).1;
    let methods: Vec<&str> = log["result"]["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["method"].as_str().unwrap())
        .collect();
    assert!(
        methods.contains(&"footprint.create") && methods.contains(&"footprint.edit"),
        "{log}"
    );
    assert_eq!(p.run_in(&p.daemon, "board", &["undo"]).0, 0);
    let shown = p
        .run_in(&p.daemon, "board", &["footprint", "show", "test_pad"])
        .1;
    assert_eq!(
        shown["result"]["footprint"].get("description"),
        None,
        "{shown}"
    );
    assert_eq!(p.run_in(&p.daemon, "board", &["undo"]).0, 0);
    assert!(!path.exists(), "undo takes the create back");
    assert_eq!(p.run_in(&p.daemon, "board", &["redo"]).0, 0);
    assert!(path.exists());
}

/// A USB-C receptacle's stacked lands, as KiCad's own footprints draw them
/// (A1 on B12 for GND, A4 on B9 for VBUS), in a KiCad 9 file we wrote.
const USB_C_STACKED: &str = r#"(footprint "USB_C_Stacked"
	(version 20241229)
	(generator "ryueda_tests")
	(layer "F.Cu")
	(property "Reference" "REF**" (at 0 -3 0) (layer "F.SilkS") (effects (font (size 1 1) (thickness 0.15))))
	(attr smd)
	(fp_rect (start -4.5 -2) (end 4.5 2) (stroke (width 0.05) (type solid)) (fill no) (layer "F.CrtYd"))
	(pad "A1" smd rect (at -3.2 0) (size 0.6 1.2) (layers "F.Cu" "F.Mask" "F.Paste"))
	(pad "B12" smd rect (at -3.2 0) (size 0.6 1.2) (layers "F.Cu" "F.Mask" "F.Paste"))
	(pad "A4" smd rect (at -2.4 0) (size 0.6 1.2) (layers "F.Cu" "F.Mask" "F.Paste"))
	(pad "B9" smd rect (at -2.4 0) (size 0.6 1.2) (layers "F.Cu" "F.Mask" "F.Paste"))
)
"#;

/// Importing a USB-C receptacle doesn't fail lib check (ryueda 7.F): its
/// stacked lands of different numbers are warnings, not errors, since KiCad
/// draws them on purpose and a board's DRC judges real shorts.
#[test]
fn a_usb_c_receptacles_stacked_lands_dont_fail_lib_check() {
    let p = Pair::projects();
    for top in [&p.direct, &p.daemon] {
        let dir = top.join("usb/Ryu_USB.pretty");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("USB_C_Stacked.kicad_mod"), USB_C_STACKED).unwrap();
    }
    p.ok(&["import", "kicad", "../usb/Ryu_USB.pretty"]);
    let c = p.ok(&["lib", "check", "--footprint", "ryu_usb_usb_c_stacked"]);
    assert_eq!(c["errors"], 0, "{c}");
    let found: Vec<&str> = c["footprints"][0]["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["code"].as_str().unwrap())
        .collect();
    assert_eq!(
        found,
        ["footprint_pads_overlap", "footprint_pads_overlap"],
        "{c}"
    );
    assert!(
        c["footprints"][0]["findings"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["severity"] == "warning"),
        "{c}"
    );
}

/// A footprint whose pad rotation is past a turn (written by hand: the
/// commands refuse one) leaves a project usable when a board places it
/// on either side (7.F's review, round 3: it overflowed in board shapes,
/// and every later request on the project panicked).
#[test]
fn a_pad_rotation_past_a_turn_leaves_the_project_usable() {
    let p = Pair::breakout();
    for args in breakout_board::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let id = breakout_board::BOARD;
    // The commands refuse it.
    p.fails(
        &[
            "footprint",
            "edit",
            "r_0402",
            "--ops",
            r#"[{"op": "set", "pad": "p1", "rotation": -9223372036854775808}]"#,
        ],
        "library_out_of_range",
        1,
    );
    // A file may still hold it.
    for top in [&p.direct, &p.daemon] {
        let path = top.join("board/library/footprints/r_0402.json");
        let mut v: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        v["pads"]["p1"]["rotation_mdeg"] = json!(i64::MIN);
        v["pads"]["p2"]["rotation_mdeg"] = json!(i64::MAX);
        fs::write(&path, serde_json::to_string(&v).unwrap()).unwrap();
    }
    let shown = p.ok(&["footprint", "show", "r_0402"]);
    assert!(
        shown["faults"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["code"] == "library_out_of_range"),
        "{shown}"
    );
    // The board still shows, checks and places it, on the bottom and on
    // top turned.
    p.ok(&["board", "show", id]);
    // 16.B: R1's designator, by J1's through pads there, takes DRC's
    // first fix in the same write (silk_over_pad).
    p.ok(&[
        "board",
        "place",
        id,
        "R1",
        "--at",
        "3,3",
        "--side",
        "bottom",
        "--ref-at",
        "-2.2475,0",
        "--ref-rotation",
        "0",
    ]);
    // 15.A: R2 touches C2's courtyard here, on purpose (drc_courtyard_overlap)
    p.ok(&[
        "board",
        "place",
        id,
        "R2",
        "--at",
        "6,3",
        "--rotation",
        "90",
        "--allow-errors",
    ]);
    p.ok(&["board", "show", id, "--pads"]);
    let _ = p.run_in(&p.direct, "board", &["board", "drc", id]);
    // And the footprint is repaired by command. 16.B: R2, placed against
    // C2 on purpose above, then has a track by its opening
    // (drc_mask_clearance), so the repair lets that error stand.
    let fixed = p.ok(&[
        "footprint",
        "edit",
        "r_0402",
        "--ops",
        r#"[{"op": "set", "pad": "p1", "rotation": 0}, {"op": "set", "pad": "p2", "rotation": 0}]"#,
        "--allow-errors",
    ]);
    assert_eq!(fixed["faults"], json!([]), "{fixed}");
}

/// Design imports' records (design 1145): listed, shown, checked against
/// their sources and forgotten, both ways.
#[test]
fn imports_are_listed_shown_and_forgotten() {
    let p = Pair::new();
    assert_eq!(p.run_in(&p.direct, "board", &["init"]).0, 0);
    for f in ["ryueda.json", ".gitattributes"] {
        let m = fs::read(p.direct.join("board").join(f)).unwrap();
        fs::write(p.daemon.join("board").join(f), m).unwrap();
    }
    p.write("src/demo.kicad_pro", "{}");
    let hash = blake3::hash(b"{}").to_hex().to_string();
    p.write(
        "board/imports/demo.json",
        &format!(
            "{{\"files\": {{\"../src/demo.kicad_pro\": \"{hash}\"}}, \"format\": 1, \
             \"kind\": \"ryueda.import\", \"options\": {{\"layout\": \"keep\"}}, \
             \"ryueda\": \"0.0.0\", \"source\": \"kicad\", \"written\": {{}}}}\n"
        ),
    );
    let l = p.ok(&["import", "list"]);
    assert_eq!(
        l["imports"],
        json!([{"name": "demo", "source": "kicad", "files": 1, "written": 0, "moved": false}])
    );
    assert_eq!(p.ok(&["import", "show", "demo", "--check"])["moved"], false);
    p.write("src/demo.kicad_pro", "{\"moved\": true}");
    let e = p.fails(&["import", "show", "demo", "--check"], "check_failed", 1);
    assert_eq!(e["details"]["report"]["moved"], true);
    p.fails(&["import", "show", "nope"], "import_not_found", 1);
    p.ok(&["import", "forget", "demo"]);
    assert_eq!(p.ok(&["import", "list"])["imports"], json!([]));
    assert!(!p.direct.join("board/imports/demo.json").exists());
}

/// A board project `board` in both folders, and the KiCad demo project
/// (`tests/data/kicad/project`, ours) beside it in `src/`.
fn with_kicad_demo() -> Pair {
    let p = Pair::new();
    assert_eq!(p.run_in(&p.direct, "board", &["init"]).0, 0);
    for f in ["ryueda.json", ".gitattributes"] {
        let m = fs::read(p.direct.join("board").join(f)).unwrap();
        fs::write(p.daemon.join("board").join(f), m).unwrap();
    }
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/kicad/project");
    for e in fs::read_dir(&src).unwrap() {
        let e = e.unwrap();
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with("ryu_demo") || name.ends_with(".kicad_sch") {
            p.write(
                &format!("src/{name}"),
                &fs::read_to_string(e.path()).unwrap(),
            );
        }
    }
    p
}

/// #1495: a KiCad design's `Sim.*` fields bind as the library import
/// binds them (ryueda 22.C): the demo's R made a diode from a model file
/// in the project's folder (`${KIPRJMOD}`), stored in `library/spice/`
/// with its `.gitattributes` line, and an update and a check judge it
/// unchanged.
#[test]
fn a_kicad_design_import_stores_its_spice_files_and_binds_them() {
    let p = with_kicad_demo();
    let sch = fs::read_to_string(p.direct.join("src/ryu_demo.kicad_sch")).unwrap();
    let sch = sch.replacen(
        r#"(property "Description" "Resistor" (at 0 0 0) (effects (font (size 1.27 1.27)) (hide yes)))"#,
        r#"(property "Description" "Resistor" (at 0 0 0) (effects (font (size 1.27 1.27)) (hide yes)))
		(property "Sim.Device" "D" (at 0 0 0) (effects (font (size 1.27 1.27)) (hide yes)))
		(property "Sim.Library" "${KIPRJMOD}/models/diodes.lib" (at 0 0 0) (effects (font (size 1.27 1.27)) (hide yes)))
		(property "Sim.Name" "D1N4148" (at 0 0 0) (effects (font (size 1.27 1.27)) (hide yes)))"#,
        1,
    );
    p.write("src/ryu_demo.kicad_sch", &sch);
    p.write(
        "src/models/diodes.lib",
        ".model D1N4148 D(Is=2.52n N=1.752)\n",
    );
    let a = p.ok(&["import", "design", "../src/ryu_demo.kicad_pro"]);
    let written: Vec<&str> = a["written"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|w| w.as_str())
        .collect();
    assert!(written.contains(&"library/spice/diodes.lib"), "{written:?}");
    let attrs = fs::read_to_string(p.direct.join("board/.gitattributes")).unwrap();
    assert!(
        attrs.lines().any(|l| l == "library/spice/** -text"),
        "{attrs}"
    );
    // The R's library component names the stored file.
    let comps: Vec<Value> = written
        .iter()
        .filter(|w| w.starts_with("library/components/"))
        .map(|w| {
            serde_json::from_str(&fs::read_to_string(p.direct.join("board").join(w)).unwrap())
                .unwrap()
        })
        .collect();
    let bound: Vec<&Value> = comps.iter().filter(|c| !c["sim"].is_null()).collect();
    assert!(
        bound
            .iter()
            .any(|c| c["sim"]["model"]["file"] == "diodes.lib"),
        "{comps:?}"
    );
    let dropped: Vec<&Value> = a["notes"]["list"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| {
            n["code"] == "import_sim_model_dropped" && n["details"]["field"] != "Sim.Device"
        })
        .collect();
    assert!(dropped.is_empty(), "{dropped:?}");
    let name = a["name"].as_str().unwrap();
    assert_eq!(p.ok(&["import", "check", name])["ok"], true);
    assert_eq!(p.ok(&["import", "update", name])["changed"], json!([]));
}

/// The KiCad demo with its R made a diode bound to
/// `${KIPRJMOD}/models/diodes.lib` (ryueda 22.C), that file holding
/// `diodes`.
fn with_kicad_sim_demo(diodes: &str) -> Pair {
    let p = with_kicad_demo();
    let sch = fs::read_to_string(p.direct.join("src/ryu_demo.kicad_sch")).unwrap();
    let sch = sch.replacen(
        r#"(property "Description" "Resistor" (at 0 0 0) (effects (font (size 1.27 1.27)) (hide yes)))"#,
        r#"(property "Description" "Resistor" (at 0 0 0) (effects (font (size 1.27 1.27)) (hide yes)))
		(property "Sim.Device" "D" (at 0 0 0) (effects (font (size 1.27 1.27)) (hide yes)))
		(property "Sim.Library" "${KIPRJMOD}/models/diodes.lib" (at 0 0 0) (effects (font (size 1.27 1.27)) (hide yes)))
		(property "Sim.Name" "D1N4148" (at 0 0 0) (effects (font (size 1.27 1.27)) (hide yes)))"#,
        1,
    );
    p.write("src/ryu_demo.kicad_sch", &sch);
    p.write("src/models/diodes.lib", diodes);
    p
}

/// The library components an import answer wrote, read.
fn written_components(p: &Pair, a: &Value) -> Vec<Value> {
    a["written"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|w| w.as_str())
        .filter(|w| w.starts_with("library/components/"))
        .map(|w| {
            serde_json::from_str(&fs::read_to_string(p.direct.join("board").join(w)).unwrap())
                .unwrap()
        })
        .collect()
}

/// #1690's review: a file the bound model includes keeps its name, as the
/// library import keeps it. Where the project's library holds that name
/// with other bytes, the binding is dropped with `name_taken` and nothing
/// of it is written: renamed, the `.include` would name the project's
/// other file.
#[test]
fn a_kicad_design_imports_colliding_include_drops_the_binding() {
    let p = with_kicad_sim_demo(".include common.lib\n.model D1N4148 D(Is=2.52n N=1.752)\n");
    p.write(
        "src/models/common.lib",
        "* the import's\n.model DY D(Is=2n)\n",
    );
    let held = "* the project's own\n.model DX D(Is=1n)\n";
    p.write("board/library/spice/common.lib", held);
    let a = p.ok(&["import", "design", "../src/ryu_demo.kicad_pro"]);
    let spice: Vec<&str> = a["written"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|w| w.as_str())
        .filter(|w| w.starts_with("library/spice/"))
        .collect();
    assert_eq!(spice, Vec::<&str>::new(), "{a}");
    assert_eq!(
        fs::read_to_string(p.direct.join("board/library/spice/common.lib")).unwrap(),
        held
    );
    let bound: Vec<Value> = written_components(&p, &a)
        .into_iter()
        .filter(|c| !c["sim"].is_null())
        .collect();
    assert_eq!(bound, Vec::<Value>::new());
    let taken: Vec<&Value> = a["notes"]["list"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| {
            n["code"] == "import_sim_model_dropped" && n["details"]["reason"] == "name_taken"
        })
        .collect();
    // Each of the demo's R values bound the model; each is dropped.
    assert!(!taken.is_empty(), "{a}");
    for n in &taken {
        assert!(n["message"].as_str().unwrap().contains("common.lib"), "{n}");
    }
    let name = a["name"].as_str().unwrap();
    assert_eq!(p.ok(&["import", "check", name])["ok"], true);
    assert_eq!(p.ok(&["import", "update", name])["changed"], json!([]));
}

/// The model's own file, where the project's library holds its name with
/// other bytes, is stored as the next `-n` and bound by that name; an
/// update finds it there and changes nothing.
#[test]
fn a_kicad_design_imports_colliding_model_file_is_renamed_once() {
    let p = with_kicad_sim_demo(".model D1N4148 D(Is=2.52n N=1.752)\n");
    p.write("board/library/spice/diodes.lib", "* the project's own\n");
    let a = p.ok(&["import", "design", "../src/ryu_demo.kicad_pro"]);
    let written: Vec<&str> = a["written"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|w| w.as_str())
        .collect();
    assert!(
        written.contains(&"library/spice/diodes-2.lib"),
        "{written:?}"
    );
    assert!(
        written_components(&p, &a)
            .iter()
            .any(|c| c["sim"]["model"]["file"] == "diodes-2.lib"),
        "{a}"
    );
    let name = a["name"].as_str().unwrap();
    assert_eq!(p.ok(&["import", "check", name])["ok"], true);
    assert_eq!(p.ok(&["import", "update", name])["changed"], json!([]));
}

/// A pair of projects at `board`, the Altium fixture project copied into
/// each's `src/` (ryueda 11.D).
fn with_altium_fixture() -> Pair {
    let p = Pair::new();
    assert_eq!(p.run_in(&p.direct, "board", &["init"]).0, 0);
    for f in ["ryueda.json", ".gitattributes"] {
        let m = fs::read(p.direct.join("board").join(f)).unwrap();
        fs::write(p.daemon.join("board").join(f), m).unwrap();
    }
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/altium/project");
    for top in [&p.direct, &p.daemon] {
        fs::create_dir_all(top.join("src")).unwrap();
        for e in fs::read_dir(&src).unwrap() {
            let e = e.unwrap();
            fs::copy(e.path(), top.join("src").join(e.file_name())).unwrap();
        }
    }
    p
}

/// A pair of projects at `board`, the hand-written Allegro-style
/// IPC-2581 board copied into each's `src/` (ryueda 11.E).
fn with_ipc2581_fixture() -> Pair {
    let p = Pair::new();
    assert_eq!(p.run_in(&p.direct, "board", &["init"]).0, 0);
    for f in ["ryueda.json", ".gitattributes"] {
        let m = fs::read(p.direct.join("board").join(f)).unwrap();
        fs::write(p.daemon.join("board").join(f), m).unwrap();
    }
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/ipc2581/allegro-small.xml");
    for top in [&p.direct, &p.daemon] {
        fs::create_dir_all(top.join("src")).unwrap();
        fs::copy(&src, top.join("src/allegro-small.xml")).unwrap();
    }
    p
}

/// `allegro-small.xml` with a fourth GND via at the centre of R1's GND
/// pad (0.530, 1.000): its 0.024 in disc wholly in the 0.030 in pad.
/// `plating` is its drill's `platingStatus` (ryueda 23.C, #1709).
fn allegro_with_via_in_pad(plating: &str) -> String {
    let src = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/ipc2581/allegro-small.xml"),
    )
    .unwrap();
    let pad = r#"<Set net="GND" testPoint="false" plate="true" padUsage="VIA" geometry="VIA"><Pad padstackDefRef="VIA"><Location x="0.600" y="0.750"/><StandardPrimitiveRef id="CIRCLE_V"/></Pad></Set>"#;
    let new_pad = pad.replace(r#"x="0.600" y="0.750""#, r#"x="0.530" y="1.000""#);
    let hole = r#"<Set net="GND" geometry="VIA"><Hole name="H3" diameter="0.012" platingStatus="VIA" plusTol="0.0" minusTol="0.0" x="0.600" y="0.750"/></Set>"#;
    let new_hole = format!(
        r#"<Set net="GND" geometry="VIA"><Hole name="H7" diameter="0.012" platingStatus="{plating}" plusTol="0.0" minusTol="0.0" x="0.530" y="1.000"/></Set>"#
    );
    assert_eq!(
        src.matches(pad).count(),
        2,
        "the GND via's pads, top and bottom"
    );
    assert_eq!(src.matches(hole).count(), 1);
    src.replace(pad, &format!("{pad}{new_pad}"))
        .replace(hole, &format!("{hole}{new_hole}"))
}

/// A pair at `board` holding `src/via-in-pad.xml` (ryueda 23.C).
fn with_via_in_pad_fixture(plating: &str) -> Pair {
    let p = with_ipc2581_fixture();
    for top in [&p.direct, &p.daemon] {
        fs::write(
            top.join("src/via-in-pad.xml"),
            allegro_with_via_in_pad(plating),
        )
        .unwrap();
    }
    p
}

/// A board's rules file as written, in the direct project.
fn rules_file(p: &Pair, board: &str) -> Value {
    serde_json::from_str(
        &fs::read_to_string(p.direct.join("board/boards").join(board).join("rules.json"))
            .unwrap_or_else(|_| "{}".into()),
    )
    .unwrap()
}

#[test]
fn an_ipc2581_boards_capped_vias_let_filled_vias_into_pads() {
    let p = with_via_in_pad_fixture("VIA_CAPPED");
    let a = p.ok(&["import", "design", "../src/via-in-pad.xml"]);
    let board = a["boards"][0].as_str().unwrap();
    let r = rules_file(&p, board);
    assert_eq!(r["defaults"]["via_in_pad"], "filled", "{r}");
    let d = p.ok(&["board", "drc", board]);
    assert!(
        d["findings"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["code"] != "drc_via_in_pad"),
        "{d}"
    );
}

/// An IPC-2581 board carries no via-in-pad rule (ryueda 23.C, #1709 part
/// 2, Q2109 and Q2218): its via already in R1's pad is waived at import,
/// with the reason, marked as the source's; the note says so.
#[test]
fn an_import_waives_the_vias_in_pads_its_source_never_judged() {
    let p = with_via_in_pad_fixture("VIA");
    let a = p.ok(&["import", "design", "../src/via-in-pad.xml"]);
    let board = a["boards"][0].as_str().unwrap().to_owned();
    let note = a["notes"]["list"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["code"] == "import_via_in_pad")
        .unwrap_or_else(|| panic!("no import_via_in_pad note: {a}"))
        .clone();
    assert_eq!(note["details"]["waived"], 1, "{note}");
    assert_eq!(
        note["details"]["why"],
        "an IPC-2581 file carries no via-in-pad rule"
    );
    let d = p.ok(&["board", "drc", &board]);
    let f: Vec<&Value> = d["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["code"] == "drc_via_in_pad")
        .collect();
    assert_eq!(f.len(), 1, "{d}");
    assert_eq!(
        f[0]["waived"]["reason"],
        "imported from via-in-pad.xml: an IPC-2581 file carries no via-in-pad rule",
        "{d}"
    );
    assert_eq!(f[0]["waived"]["by"], "ryueda import");
    assert_eq!(f[0]["from_source"], true, "{d}");
    let name = a["name"].as_str().unwrap();
    assert_eq!(p.ok(&["import", "check", name])["ok"], true);
}

/// The import's waivers are its own files' content (ryueda 23.C): an
/// update from the unchanged source changes nothing, and a via the user
/// adds in another pad afterwards is judged.
#[test]
fn an_update_keeps_the_import_waivers_and_judges_new_vias() {
    let p = with_via_in_pad_fixture("VIA");
    let a = p.ok(&["import", "design", "../src/via-in-pad.xml"]);
    let name = a["name"].as_str().unwrap().to_owned();
    let board = a["boards"][0].as_str().unwrap().to_owned();
    let u = p.ok(&["import", "update", &name]);
    assert!(u["changed"].as_array().unwrap().is_empty(), "{u}");
    // R1's pad as the waived finding names it, then R2's (its GND pad).
    let d = p.ok(&["board", "drc", &board]);
    let waived = d["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["code"] == "drc_via_in_pad")
        .unwrap_or_else(|| panic!("{d}"))
        .clone();
    let r1 = waived["refs"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .find(|r| r.contains("R1"))
        .unwrap_or_else(|| panic!("{waived}"))
        .to_owned();
    let r2 = r1.replace("R1", "R2");
    let v = p.ok(&[
        "board",
        "via",
        "add",
        &board,
        "--net",
        "GND",
        "--at",
        &r2,
        "--allow-errors",
    ]);
    // An error now, so `board drc` fails with its report.
    let (code, out) = p.run_in(&p.direct, "board", &["board", "drc", &board]);
    assert_eq!(code, 1, "{out}");
    let d = &out["error"]["details"]["report"];
    let open: Vec<&Value> = d["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["code"] == "drc_via_in_pad" && f["waived"].is_null())
        .collect();
    assert_eq!(open.len(), 1, "{v} {d}");
    assert!(
        open[0]["refs"].as_array().unwrap().iter().any(|r| r == &r2),
        "{d}"
    );
}

#[test]
fn an_ipc2581_board_imports_as_a_board_only_design() {
    let p = with_ipc2581_fixture();
    let a = p.ok(&["import", "design", "../src/allegro-small.xml"]);
    assert_eq!(a["source"], "ipc2581");
    assert_eq!(a["boards"].as_array().unwrap().len(), 1, "{a}");
    assert!(
        a["faults"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["severity"] != "error"),
        "{a}"
    );
    let codes: Vec<&str> = a["notes"]["list"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["code"].as_str().unwrap())
        .collect();
    for want in [
        "import_shape_as_pour",
        "import_rule_dropped",
        "import_feature_dropped",
    ] {
        assert!(codes.contains(&want), "{want}: {codes:?}");
    }
    // Its three nets, each with its pins, as the file's LogicalNets say.
    let n = p.ok(&["netlist", a["design"].as_str().unwrap()]);
    let mut nets: Vec<Vec<String>> = n["nets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|net| {
            let mut m: Vec<String> = net["members"]
                .as_array()
                .unwrap()
                .iter()
                .map(|m| {
                    format!(
                        "{}.{}",
                        m["refdes"].as_str().unwrap(),
                        m["number"].as_str().unwrap()
                    )
                })
                .collect();
            m.sort();
            m
        })
        .collect();
    nets.sort();
    assert_eq!(
        nets,
        [
            vec!["J1.1", "R1.1", "R3.1"],
            vec!["J1.2", "R1.2", "R2.2"],
            vec!["R2.1", "R3.2"],
        ]
    );
    // Its copper joins what its nets say: the check finds nothing, DRC
    // nothing, and an update nothing to change.
    let name = a["name"].as_str().unwrap();
    let c = p.ok(&["import", "check", name]);
    assert_eq!(c["ok"], true, "{c}");
    let board = a["boards"][0].as_str().unwrap();
    let d = p.ok(&["board", "drc", board]);
    // Clean but for a track the fixture runs through a via off its centre
    // (ryueda 22.B's interchange warning).
    assert!(
        d["findings"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["code"] == "drc_connect_off_centre"),
        "{d}"
    );
    let u = p.ok(&["import", "update", name]);
    assert!(u["changed"].as_array().unwrap().is_empty(), "{u}");
}

/// A pair of projects at `board`, an EDIF fixture copied into each's
/// `src/` (ryueda 11.E).
fn with_edif_fixture(name: &str) -> Pair {
    let p = Pair::new();
    assert_eq!(p.run_in(&p.direct, "board", &["init"]).0, 0);
    for f in ["ryueda.json", ".gitattributes"] {
        let m = fs::read(p.direct.join("board").join(f)).unwrap();
        fs::write(p.daemon.join("board").join(f), m).unwrap();
    }
    let src = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/edif")
        .join(name);
    for top in [&p.direct, &p.daemon] {
        fs::create_dir_all(top.join("src")).unwrap();
        fs::copy(&src, top.join("src").join(name)).unwrap();
    }
    p
}

#[test]
fn a_capture_edif_design_imports() {
    let p = with_edif_fixture("capture-small.edf");
    let a = p.ok(&["import", "design", "../src/capture-small.edf"]);
    assert_eq!(a["source"], "edif");
    let d = a["design"].as_str().unwrap();
    let n = p.ok(&["netlist", d]);
    let nets = n["nets"].as_array().unwrap();
    let members = |name: &str| -> Vec<String> {
        let net = nets
            .iter()
            .find(|x| {
                x["members"].as_array().unwrap().iter().any(|m| {
                    format!(
                        "{}.{}",
                        m["refdes"].as_str().unwrap(),
                        m["number"].as_str().unwrap()
                    ) == name
                })
            })
            .unwrap();
        let mut m: Vec<String> = net["members"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| {
                format!(
                    "{}.{}",
                    m["refdes"].as_str().unwrap(),
                    m["number"].as_str().unwrap()
                )
            })
            .collect();
        m.sort();
        m
    };
    // N25749, SIG across both pages, and U1's sections' nets.
    assert_eq!(members("R1.2"), ["C1.1", "R1.2"]);
    assert_eq!(members("R1.1"), ["J1.1", "R1.1", "R2.1", "U1.5"]);
    assert_eq!(members("R2.2"), ["R2.2", "U1.6", "U1.7"]);
    assert!(
        a["notes"]["counts"]["import_footprint_missing"]
            .as_u64()
            .unwrap()
            >= 1,
        "{a}"
    );
    let c = p.ok(&["import", "check", a["name"].as_str().unwrap()]);
    assert_eq!(c["ok"], true, "{c}");
    let u = p.ok(&["import", "update", a["name"].as_str().unwrap()]);
    assert!(u["changed"].as_array().unwrap().is_empty(), "{u}");
}

/// The component file an import wrote for `refdes`.
fn component_written(p: &Pair, a: &Value, refdes: &str) -> Value {
    a["written"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|w| w.as_str())
        .filter(|w| w.contains("/components/"))
        .map(|w| {
            serde_json::from_str::<Value>(
                &fs::read_to_string(p.direct.join("board").join(w)).unwrap(),
            )
            .unwrap()
        })
        .find(|c| c["refdes"] == refdes)
        .unwrap()
}

/// A library project `name` beside the project holding one footprint
/// `footprint`, the same bytes in both of the pair's folders.
fn library_beside(p: &Pair, name: &str, footprint: &str) {
    fs::create_dir_all(p.direct.join(name)).unwrap();
    let (code, v) = p.run_in(&p.direct, name, &["init", "--library"]);
    assert_eq!(code, 0, "{v}");
    let (code, v) = p.run_in(&p.direct, name, &["footprint", "create", footprint]);
    assert_eq!(code, 0, "{v}");
    let _ = fs::remove_dir_all(p.daemon.join(name));
    copy_tree(&p.direct.join(name), &p.daemon.join(name));
    // Added in each folder apart: the daemon's `lib add` answers another
    // revision for the library than the library itself says.
    for top in [&p.direct, &p.daemon] {
        let (code, v) = p.run_in(top, "board", &["lib", "add", name, &format!("../{name}")]);
        assert_eq!(code, 0, "{v}");
    }
}

/// The import's parts whose footprints are missing, by designator.
fn footprints_missing(a: &Value) -> Vec<String> {
    a["notes"]["list"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| n["code"] == "import_footprint_missing")
        .map(|n| n["details"]["item"].as_str().unwrap().to_owned())
        .collect()
}

/// #1426: a part's PCB Footprint found in a library the project aliases,
/// kept by `import update` when a second footprint of that name appears
/// in another library (ryueda 22.C).
#[test]
fn an_edif_parts_footprint_resolves_in_an_aliased_library_and_stays_on_update() {
    let p = with_edif_fixture("capture-small.edf");
    library_beside(&p, "parts", "SOIC8");
    let a = p.ok(&["import", "design", "../src/capture-small.edf"]);
    let name = a["name"].as_str().unwrap().to_owned();
    assert!(!footprints_missing(&a).contains(&"U1".to_owned()), "{a}");
    let u1 = component_written(&p, &a, "U1");
    assert_eq!(
        u1["footprint"],
        json!({"library": "parts", "id": "soic8"}),
        "{u1}"
    );
    assert_eq!(p.ok(&["import", "check", &name])["ok"], true);
    let u = p.ok(&["import", "update", &name]);
    assert_eq!(u["changed"], json!([]), "{u}");

    // A second SOIC8 in the project's own library: U1 keeps the one it
    // resolved to, and an update changes nothing.
    p.ok(&["footprint", "create", "SOIC8"]);
    let u = p.ok(&["import", "update", &name]);
    assert_eq!(u["changed"], json!([]), "{u}");
    assert_eq!(
        component_written(&p, &a, "U1")["footprint"],
        json!({"library": "parts", "id": "soic8"})
    );
    assert_eq!(p.ok(&["import", "check", &name])["ok"], true);
}

/// #1426: two footprints of one name, in two libraries, leave the part
/// missing at a first import.
#[test]
fn two_footprints_of_one_name_leave_an_edif_part_missing() {
    let p = with_edif_fixture("capture-small.edf");
    library_beside(&p, "parts", "SOIC8");
    p.ok(&["footprint", "create", "SOIC8"]);
    let a = p.ok(&["import", "design", "../src/capture-small.edf"]);
    assert!(footprints_missing(&a).contains(&"U1".to_owned()), "{a}");
}

#[test]
fn an_edif_parts_footprint_is_found_by_name_in_the_projects_library() {
    // U1's PCB Footprint is SOIC8: one footprint of that name in the
    // project's library is its footprint; the others are still missing.
    let p = with_edif_fixture("capture-small.edf");
    p.ok(&["footprint", "create", "SOIC8"]);
    let a = p.ok(&["import", "design", "../src/capture-small.edf"]);
    let missing: Vec<&str> = a["notes"]["list"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| n["code"] == "import_footprint_missing")
        .map(|n| n["details"]["item"].as_str().unwrap())
        .collect();
    assert!(!missing.contains(&"U1"), "{missing:?}");
    assert!(missing.contains(&"J1"), "{missing:?}");
    // U1's component file names the project's SOIC8.
    let u1: Value = a["written"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|w| w.as_str())
        .filter(|w| w.contains("/components/"))
        .map(|w| {
            serde_json::from_str::<Value>(
                &fs::read_to_string(p.direct.join("board").join(w)).unwrap(),
            )
            .unwrap()
        })
        .find(|c| c["refdes"] == "U1")
        .unwrap();
    // `footprint create SOIC8` made footprint soic8.
    assert_eq!(u1["footprint"], json!({"id": "soic8"}), "{u1}");
    let c = p.ok(&["import", "check", a["name"].as_str().unwrap()]);
    assert_eq!(c["ok"], true, "{c}");
}

/// #1535: an EDIF part's array ports, their members on nets and in a
/// bus, and a block's array port, import, check and update clean; a
/// member past the array is said, never the old `bus` drop (ryueda 22.C).
#[test]
fn an_edif_array_ports_members_import_and_check_clean() {
    let p = with_edif_fixture("capture-array.edf");
    let a = p.ok(&["import", "design", "../src/capture-array.edf"]);
    let reasons: Vec<&str> = a["notes"]["list"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|n| n["details"]["reason"].as_str())
        .collect();
    assert!(reasons.contains(&"bus_member_out_of_range"), "{reasons:?}");
    assert!(!reasons.contains(&"bus"), "{reasons:?}");
    let name = a["name"].as_str().unwrap();
    let c = p.ok(&["import", "check", name]);
    assert_eq!(c["ok"], true, "{c}");
    assert_eq!(p.ok(&["import", "update", name])["changed"], json!([]));
}

#[test]
fn an_edif_net_bundle_imports_as_a_bus() {
    let p = with_edif_fixture("capture-small.edf");
    for top in [&p.direct, &p.daemon] {
        let t = fs::read_to_string(top.join("src/capture-small.edf")).unwrap();
        let at = t.find("(net N25749").unwrap();
        let mut depth = 0;
        let mut end = at;
        for (i, ch) in t[at..].char_indices() {
            match ch {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        end = at + i + 1;
                        break;
                    }
                }
                _ => {}
            }
        }
        let t = format!(
            "{}(netBundle DATA (listOfNets {})){}",
            &t[..at],
            &t[at..end],
            &t[end..]
        );
        fs::write(top.join("src/capture-small.edf"), t).unwrap();
    }
    let a = p.ok(&["import", "design", "../src/capture-small.edf"]);
    // The block holds the bus, over one net.
    let block = a["written"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|w| w.as_str())
        .find(|w| w.ends_with("/block.json"))
        .unwrap();
    let b: Value =
        serde_json::from_str(&fs::read_to_string(p.direct.join("board").join(block)).unwrap())
            .unwrap();
    let buses = b["buses"].as_object().unwrap_or_else(|| panic!("{b}"));
    assert!(
        buses
            .values()
            .any(|x| x["name"] == "DATA" && x["nets"].as_array().unwrap().len() == 1),
        "{b}"
    );
    let c = p.ok(&["import", "check", a["name"].as_str().unwrap()]);
    assert_eq!(c["ok"], true, "{c}");
}

#[test]
fn a_board_net_joining_two_design_nets_is_said_and_checked() {
    // The board puts R1.2 on SIG as well as N25749: one board net with
    // pins of two of the design's nets.
    let p = with_edif_fixture("capture-small.edf");
    let board = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/ipc2581/capture-small.xml");
    let text = fs::read_to_string(&board).unwrap().replace(
        r#"<LogicalNet name="SIG"><PinRef pin="1" componentRef="R1"/>"#,
        r#"<LogicalNet name="SIG"><PinRef pin="1" componentRef="R1"/><PinRef pin="2" componentRef="R1"/>"#,
    );
    for top in [&p.direct, &p.daemon] {
        fs::write(top.join("src/capture-small.xml"), &text).unwrap();
    }
    let a = p.ok(&[
        "import",
        "design",
        "../src/capture-small.edf",
        "--pcb",
        "../src/capture-small.xml",
    ]);
    let n = a["notes"]["list"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["code"] == "import_netlist_differs")
        .unwrap_or_else(|| panic!("{a}"));
    assert!(
        n["details"]["source"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p == "R1.2"),
        "{n}"
    );
    let c = p.fails(
        &["import", "check", a["name"].as_str().unwrap()],
        "check_failed",
        1,
    );
    assert!(c.to_string().contains("import_netlist_differs"), "{c}");
}

#[test]
fn a_designator_two_parts_share_joins_one_and_says_the_other() {
    // R2 renamed R1 in the design: two parts of one designator, one
    // board component R1. One joins; the other is a join missing.
    let p = with_edif_fixture("capture-small.edf");
    let board = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/ipc2581/capture-small.xml");
    let text = fs::read_to_string(&board).unwrap();
    for top in [&p.direct, &p.daemon] {
        fs::write(top.join("src/capture-small.xml"), &text).unwrap();
        let e = fs::read_to_string(top.join("src/capture-small.edf"))
            .unwrap()
            .replace(r#"(stringDisplay "R2""#, r#"(stringDisplay "R1""#);
        fs::write(top.join("src/capture-small.edf"), e).unwrap();
    }
    let a = p.ok(&[
        "import",
        "design",
        "../src/capture-small.edf",
        "--pcb",
        "../src/capture-small.xml",
    ]);
    let joins: Vec<(String, String)> = a["notes"]["list"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| n["code"] == "import_join_missing")
        .map(|n| {
            (
                n["details"]["side"].as_str().unwrap().to_owned(),
                n["details"]["item"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    assert!(joins.contains(&("board".into(), "R1".into())), "{joins:?}");
    assert!(joins.contains(&("design".into(), "R2".into())), "{joins:?}");
}

#[test]
fn a_block_placed_twice_joins_each_occurrence() {
    // capture-hier's PWR block placed twice: two occurrences of its U1.
    // A board placing U1 once joins the first and says the second; a
    // board placing it twice places both.
    let p = with_edif_fixture("capture-hier.edf");
    let board = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/ipc2581/capture-small.xml");
    let text = fs::read_to_string(&board).unwrap();
    let keep = |l: &&str| {
        !["R1", "R2", "C1", "U1"]
            .iter()
            .any(|r| l.contains(&format!("<Component refDes=\"{r}\"")))
            && !l.contains("<LogicalNet")
    };
    let base: String = text
        .lines()
        .filter(keep)
        .map(|l| format!("{l}\n"))
        .collect();
    let u1 = |x: u32| {
        format!(
            "<Component refDes=\"U1\" packageRef=\"SOIC8\" layerRef=\"TOP\" part=\"LM1117\" mountType=\"SMT\"><Location x=\"{x}\" y=\"30\"/></Component>"
        )
    };
    let drill = "<LayerFeature layerRef=\"DRILL\">";
    let once = base.replacen(drill, &format!("{}{drill}", u1(30)), 1);
    let twice = base.replacen(drill, &format!("{}{}{drill}", u1(20), u1(30)), 1);
    for top in [&p.direct, &p.daemon] {
        fs::write(top.join("src/once.xml"), &once).unwrap();
        fs::write(top.join("src/twice.xml"), &twice).unwrap();
        let e = fs::read_to_string(top.join("src/capture-hier.edf")).unwrap();
        let at = e.find("            (instance LOST1").unwrap();
        let second = "            (instance PWR2\n              (viewRef PWR_SCH\n                (cellRef PWR))\n              (designator\n                (stringDisplay \"PWR2\"))\n              (property HIERARCHICALBLOCK\n                (string \"YES\")))\n";
        fs::write(
            top.join("src/capture-hier.edf"),
            format!("{}{second}{}", &e[..at], &e[at..]),
        )
        .unwrap();
    }
    let joins = |a: &serde_json::Value| -> Vec<(String, String)> {
        a["notes"]["list"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|n| n["code"] == "import_join_missing")
            .map(|n| {
                (
                    n["details"]["side"].as_str().unwrap().to_owned(),
                    n["details"]["item"].as_str().unwrap().to_owned(),
                )
            })
            .collect()
    };
    let a = p.ok(&[
        "import",
        "design",
        "../src/capture-hier.edf",
        "--pcb",
        "../src/once.xml",
        "--name",
        "once",
    ]);
    assert_eq!(
        joins(&a),
        vec![("board".to_owned(), "U1".to_owned())],
        "{a}"
    );
    let b = p.ok(&["board", "show", a["boards"][0].as_str().unwrap()]);
    assert_eq!(b["occurrences"].as_array().map_or(0, Vec::len), 3, "{b}");
    assert_eq!(b["unplaced"], 1, "{b}");
    let a = p.ok(&[
        "import",
        "design",
        "../src/capture-hier.edf",
        "--pcb",
        "../src/twice.xml",
        "--name",
        "twice",
    ]);
    assert!(joins(&a).is_empty(), "{a}");
    let b = p.ok(&["board", "show", a["boards"][0].as_str().unwrap()]);
    assert_eq!(b["unplaced"], 0, "{b}");
    let at: std::collections::BTreeSet<String> = b["occurrences"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|o| o["refdes"] == "U1")
        .map(|o| o["placement"]["at"].to_string())
        .collect();
    assert_eq!(at.len(), 2, "{b}");
}

#[test]
fn an_edif_design_with_its_board() {
    let p = with_edif_fixture("capture-small.edf");
    let board = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/ipc2581/capture-small.xml");
    let text = fs::read_to_string(&board).unwrap();
    for top in [&p.direct, &p.daemon] {
        fs::write(top.join("src/capture-small.xml"), &text).unwrap();
        // A second board with a component the design lacks.
        fs::write(
            top.join("src/extra.xml"),
            text.replace(
                "<LayerFeature layerRef=\"DRILL\">",
                "<Component refDes=\"X1\" packageRef=\"R0603\" layerRef=\"TOP\" part=\"0R\" mountType=\"SMT\"><Location x=\"45\" y=\"35\"/></Component><LayerFeature layerRef=\"DRILL\">",
            ),
        )
        .unwrap();
    }
    let a = p.ok(&[
        "import",
        "design",
        "../src/capture-small.edf",
        "--pcb",
        "../src/capture-small.xml",
    ]);
    assert_eq!(a["boards"].as_array().unwrap().len(), 1, "{a}");
    let counts = &a["notes"]["counts"];
    assert!(counts["import_join_missing"].is_null(), "{a}");
    assert!(counts["import_footprint_missing"].is_null(), "{a}");
    let name = a["name"].as_str().unwrap();
    let rec: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(p.direct.join(format!("board/imports/{name}.json"))).unwrap(),
    )
    .unwrap();
    assert_eq!(rec["options"]["pcb"], "../src/capture-small.xml", "{rec}");
    assert_eq!(rec["files"].as_object().unwrap().len(), 2, "{rec}");
    let c = p.ok(&["import", "check", name]);
    assert_eq!(c["ok"], true, "{c}");
    let u = p.ok(&["import", "update", name]);
    assert!(u["changed"].as_array().unwrap().is_empty(), "{u}");
    // Every part placed: the board shows five occurrences.
    let b = p.ok(&["board", "show", a["boards"][0].as_str().unwrap()]);
    assert_eq!(b["occurrences"].as_array().map_or(0, Vec::len), 5, "{b}");
    // The extra component: one join missing, a part of the board's own.
    let x = p.ok(&[
        "import",
        "design",
        "../src/capture-small.edf",
        "--pcb",
        "../src/extra.xml",
        "--name",
        "extra",
    ]);
    assert_eq!(x["notes"]["counts"]["import_join_missing"], 1, "{x}");
    // --pcb is for EDIF designs only.
    p.fails(
        &[
            "import",
            "design",
            "../src/extra.xml",
            "--pcb",
            "../src/capture-small.xml",
            "--name",
            "y",
        ],
        "invalid_param",
        1,
    );
}

#[test]
fn importing_an_ipc2581_board_from_the_cli() {
    let p = with_ipc2581_fixture();
    let dry = p.ok(&["import", "design", "../src/allegro-small.xml", "--dry-run"]);
    assert_eq!(
        (dry["dry_run"].as_bool(), dry["source"].as_str()),
        (Some(true), Some("ipc2581"))
    );
    assert!(!p.direct.join("board/imports").exists());
    p.fails(
        &[
            "import",
            "design",
            "../src/allegro-small.xml",
            "--format",
            "kicad",
        ],
        "import_unsupported",
        1,
    );
    let a = p.ok(&[
        "import",
        "design",
        "../src/allegro-small.xml",
        "--format",
        "ipc2581",
    ]);
    assert_eq!(a["written"], dry["written"]);
    // Undo takes it all back, redo puts it again; a second import of the
    // name is refused.
    let (code, v) = p.run_in(&p.daemon, "board", &["undo"]);
    assert_eq!(code, 0, "{v}");
    assert!(!p.daemon.join("board/imports/allegro-small.json").exists());
    let (code, v) = p.run_in(&p.daemon, "board", &["redo"]);
    assert_eq!(code, 0, "{v}");
    p.fails(
        &["import", "design", "../src/allegro-small.xml"],
        "import_exists",
        1,
    );
}

#[test]
fn an_ipc2581_import_updates_from_its_changed_source() {
    let p = with_ipc2581_fixture();
    let a = p.ok(&["import", "design", "../src/allegro-small.xml"]);
    let name = a["name"].as_str().unwrap();
    // The source gives R2 another value.
    for top in [&p.direct, &p.daemon] {
        let f = top.join("src/allegro-small.xml");
        let t = fs::read_to_string(&f)
            .unwrap()
            .replace(r#"part="4K7""#, r#"part="5K6""#);
        fs::write(&f, t).unwrap();
    }
    // A value isn't connectivity: the check still passes; the update
    // takes it.
    let u = p.ok(&["import", "update", name]);
    assert!(!u["changed"].as_array().unwrap().is_empty(), "{u}");
    let c = p.ok(&["import", "check", name]);
    assert_eq!(c["ok"], true, "{c}");
    let again = p.ok(&["import", "update", name]);
    assert!(again["changed"].as_array().unwrap().is_empty(), "{again}");
}

/// `import update` of an IPC-2581 board (ryueda 11.E): a track we
/// widened stays ours while the source changes a value elsewhere.
#[test]
fn an_ipc2581_import_updates_keeping_our_edits() {
    let p = with_ipc2581_fixture();
    let a = p.ok(&["import", "design", "../src/allegro-small.xml"]);
    let name = a["name"].as_str().unwrap().to_owned();
    let board = a["boards"][0].as_str().unwrap().to_owned();
    let tracks = p.ok(&["board", "show", &board, "--tracks"]);
    let ours = tracks["tracks"][0]["id"].as_str().unwrap().to_owned();
    p.ok(&["board", "track", "edit", &board, &ours, "--width", "0.3"]);
    edit_src(&p, "allegro-small.xml", r#"part="4K7""#, r#"part="5K6""#);
    let u = p.ok(&["import", "update", &name]);
    assert!(!listed(&u["changed"]).is_empty(), "{u}");
    assert!(listed(&u["kept"]).iter().any(|x| x.contains(&ours)), "{u}");
    assert_eq!(u["conflicts"], json!([]), "{u}");
    assert_eq!(track_width(&p, &board, &ours), 300_000);
}

/// `import check` of an IPC-2581 board: clean as imported; a track
/// deleted opens its net, and the check fails saying so.
#[test]
fn import_check_compares_an_ipc2581_import_with_its_source() {
    let p = with_ipc2581_fixture();
    let a = p.ok(&["import", "design", "../src/allegro-small.xml"]);
    let name = a["name"].as_str().unwrap().to_owned();
    let board = a["boards"][0].as_str().unwrap().to_owned();
    assert_eq!(p.ok(&["import", "check", &name])["ok"], true);
    let tracks = p.ok(&["board", "show", &board, "--tracks"]);
    let t = tracks["tracks"][0]["id"].as_str().unwrap().to_owned();
    p.ok(&["board", "track", "delete", &board, &t]);
    let e = p.fails(&["import", "check", &name], "check_failed", 1);
    assert!(
        !e["details"]["report"]["copper"]["opens"]
            .as_array()
            .unwrap()
            .is_empty(),
        "{e}"
    );
}

/// Undo takes an EDIF import back whole; redo puts it again.
#[test]
fn an_edif_import_is_undone_and_redone() {
    let p = with_edif_fixture("capture-small.edf");
    p.ok(&["import", "design", "../src/capture-small.edf"]);
    let (code, v) = p.run_in(&p.daemon, "board", &["undo"]);
    assert_eq!(code, 0, "{v}");
    assert!(!p.daemon.join("board/imports/capture-small.json").exists());
    let (code, v) = p.run_in(&p.daemon, "board", &["redo"]);
    assert_eq!(code, 0, "{v}");
    assert!(p.daemon.join("board/imports/capture-small.json").exists());
}

#[test]
fn an_edif_import_with_its_board_updates_both() {
    let p = with_edif_fixture("capture-small.edf");
    let board = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/ipc2581/capture-small.xml");
    for top in [&p.direct, &p.daemon] {
        fs::copy(&board, top.join("src/capture-small.xml")).unwrap();
    }
    let a = p.ok(&[
        "import",
        "design",
        "../src/capture-small.edf",
        "--pcb",
        "../src/capture-small.xml",
    ]);
    let name = a["name"].as_str().unwrap();
    // The board moves J1; the design gives R1 another value.
    for top in [&p.direct, &p.daemon] {
        let f = top.join("src/capture-small.xml");
        let t = fs::read_to_string(&f).unwrap().replace(
            r#"part="CON2" mountType="THMT"><Location x="40" y="10"/>"#,
            r#"part="CON2" mountType="THMT"><Location x="42" y="12"/>"#,
        );
        fs::write(&f, t).unwrap();
        let f = top.join("src/capture-small.edf");
        let t = fs::read_to_string(&f).unwrap().replacen(
            "(stringDisplay \"10K\"\n                    (display PARTVALUE))",
            "(stringDisplay \"12K\"\n                    (display PARTVALUE))",
            1,
        );
        fs::write(&f, t).unwrap();
    }
    let u = p.ok(&["import", "update", name]);
    let changed = u["changed"].to_string();
    assert!(changed.contains("placements"), "the board's move: {u}");
    assert!(changed.contains("components"), "the design's value: {u}");
    let c = p.ok(&["import", "check", name]);
    assert_eq!(c["ok"], true, "{c}");
}

#[test]
fn importing_an_altium_project_from_the_cli() {
    let p = with_altium_fixture();
    let dry = p.ok(&["import", "design", "../src/gen.PrjPcb", "--dry-run"]);
    assert_eq!(dry["dry_run"], true);
    assert_eq!(dry["source"], "altium");
    assert!(!p.direct.join("board/imports").exists());
    let a = p.ok(&["import", "design", "../src/gen.PrjPcb"]);
    assert_eq!(a["written"], dry["written"]);
    assert_eq!(a["boards"].as_array().unwrap().len(), 1, "{a}");
    assert!(
        a["faults"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["severity"] != "error"),
        "{a}"
    );
    // The project's own netlist: the chain's six resistors, channel
    // designators.
    let design = a["design"].as_str().unwrap().to_owned();
    let n = p.ok(&["netlist", &design]);
    let text = n.to_string();
    for d in ["R1_S1", "R3_S1", "R1_S2", "R3_S2"] {
        assert!(text.contains(d), "{d}: {n}");
    }
    // Undo takes it all back; a second import of the name is refused.
    let (code, v) = p.run_in(&p.daemon, "board", &["undo"]);
    assert_eq!(code, 0, "{v}");
    assert!(!p.daemon.join("board/imports/gen.json").exists());
    let (code, v) = p.run_in(&p.daemon, "board", &["redo"]);
    assert_eq!(code, 0, "{v}");
    p.fails(
        &["import", "design", "../src/gen.PrjPcb"],
        "import_exists",
        1,
    );
    // A wrong --format is refused.
    p.fails(
        &[
            "import",
            "design",
            "../src/gen.PrjPcb",
            "--name",
            "x",
            "--format",
            "kicad",
        ],
        "import_unsupported",
        1,
    );
}

#[test]
fn an_altium_schdoc_alone_and_a_pcbdoc_alone_import() {
    let p = with_altium_fixture();
    let a = p.ok(&["import", "design", "../src/top.SchDoc", "--name", "sheet"]);
    assert_eq!(a["boards"], json!([]), "{a}");
    assert!(a["design"].is_string(), "{a}");
    let p = with_altium_fixture();
    let b = p.ok(&["import", "design", "../src/gen.PcbDoc", "--name", "pcb"]);
    assert_eq!(b["boards"].as_array().unwrap().len(), 1, "{b}");
    assert!(
        b["notes"]["list"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["details"]["reason"] == "generated_symbol"),
        "{b}"
    );
}

/// The Altium fixture's source written again with `value` and the
/// board's tracks `track_mil` wide, both ways.
fn altium_src_again(p: &Pair, value: &'static str, track_mil: i64) {
    for top in [&p.direct, &p.daemon] {
        altium_project::write(
            &top.join("src"),
            &altium_project::Spec {
                channels: 2,
                parts: 3,
                scope: 2,
                board: true,
                value,
                track_mil,
            },
        );
    }
}

#[test]
fn an_altium_import_updates_keeping_our_edits() {
    let p = with_altium_fixture();
    let a = p.ok(&["import", "design", "../src/gen.PrjPcb"]);
    let board = a["boards"][0].as_str().unwrap().to_owned();
    let u = p.ok(&["import", "update", "gen"]);
    assert_eq!(
        u["revision"], a["revision"],
        "nothing moved: nothing written"
    );
    for k in ["added", "changed", "deleted", "kept", "conflicts"] {
        assert_eq!(u[k], json!([]), "{k}: {u}");
    }
    let tracks = p.ok(&["board", "show", &board, "--tracks"]);
    let ids: Vec<String> = tracks["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(ids.len(), 4, "{tracks}");
    let ours = ids[0].clone();
    // We widen a track; the source changes every resistor's value.
    p.ok(&["board", "track", "edit", &board, &ours, "--width", "0.3"]);
    altium_src_again(&p, "2k2", 10);
    let u = p.ok(&["import", "update", "gen"]);
    assert!(
        !listed(&u["changed"]).is_empty() || !listed(&u["added"]).is_empty(),
        "{u}"
    );
    assert!(listed(&u["kept"]).iter().any(|x| x.contains(&ours)), "{u}");
    assert_eq!(u["conflicts"], json!([]), "{u}");
    assert_eq!(track_width(&p, &board, &ours), 300_000);
    // The source widens every track: their keys are their contents, so
    // the untouched ones are deleted and added anew; ours, edited, stays.
    altium_src_again(&p, "2k2", 12);
    let u = p.ok(&["import", "update", "gen"]);
    let deleted = listed(&u["deleted"]);
    assert_eq!(
        deleted.iter().filter(|x| x.contains("/tracks/")).count(),
        3,
        "{u}"
    );
    assert!(!deleted.iter().any(|x| x.contains(&ours)), "{u}");
    assert_eq!(
        listed(&u["added"])
            .iter()
            .filter(|x| x.contains("/tracks/"))
            .count(),
        4,
        "{u}"
    );
    assert_eq!(track_width(&p, &board, &ours), 300_000);
    // Nothing new: nothing written.
    let again = p.ok(&["import", "update", "gen"]);
    assert_eq!(again["added"], json!([]), "{again}");
}

#[test]
fn import_check_compares_an_altium_import_with_its_source() {
    let p = with_altium_fixture();
    let a = p.ok(&["import", "design", "../src/gen.PrjPcb"]);
    let board = a["boards"][0].as_str().unwrap().to_owned();
    let c = p.ok(&["import", "check", "gen"]);
    assert_eq!(c["ok"], true, "{c}");
    // A track deleted: its net opens.
    let tracks = p.ok(&["board", "show", &board, "--tracks"]);
    let t = tracks["tracks"][0]["id"].as_str().unwrap().to_owned();
    p.ok(&["board", "track", "delete", &board, &t]);
    let e = p.fails(&["import", "check", "gen"], "check_failed", 1);
    let opens = e["details"]["report"]["copper"]["opens"]
        .as_array()
        .unwrap();
    assert_eq!(opens.len(), 1, "{e}");
    assert_eq!(e["details"]["report"]["netlist"]["differs"], json!([]));
}

/// Replaces `from` with `to` once in the copied source file `rel` (under
/// `src/`), both ways; `from` must be there.
fn edit_src(p: &Pair, rel: &str, from: &str, to: &str) {
    for top in [&p.direct, &p.daemon] {
        let path = top.join("src").join(rel);
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains(from), "{rel}: no {from:?}");
        fs::write(&path, text.replacen(from, to, 1)).unwrap();
    }
}

/// A board's track's width, by the track's ID.
fn track_width(p: &Pair, board: &str, track: &str) -> i64 {
    let t = p.ok(&["board", "show", board, "--tracks"]);
    t["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == track)
        .unwrap_or_else(|| panic!("no track {track}: {t}"))["width_nm"]
        .as_i64()
        .unwrap()
}

/// The names in an update's list.
fn listed(v: &Value) -> Vec<String> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_str().unwrap().to_owned())
        .collect()
}

/// `import update` (ryueda 11.B), in process and through the daemon: the
/// source unchanged writes nothing; a value and a track changed in the
/// source come in; a track we edited stays ours; both edited is a
/// conflict, said once and kept, then taken with --take source; undo takes
/// the update back; a dry run writes nothing.
/// `import check` and `import show` take the project's one import when
/// none is named; with two they ask which (ryueda 11.F, round
/// gate-altium-1: "the following required arguments were not provided:
/// <NAME>" with one import).
#[test]
fn import_check_and_show_default_to_the_one_import() {
    let p = with_kicad_demo();
    p.fails(&["import", "check"], "not_found", 1);
    p.ok(&["import", "design", "../src/ryu_demo.kicad_pro"]);
    let c = p.ok(&["import", "check"]);
    assert_eq!(
        (c["name"].as_str(), &c["ok"]),
        (Some("ryu_demo"), &json!(true)),
        "{c}"
    );
    let s = p.ok(&["import", "show"]);
    assert_eq!(s["name"], "ryu_demo", "{s}");
    p.ok(&[
        "import",
        "design",
        "../src/ryu_demo.kicad_pro",
        "--name",
        "again",
        "--design",
        "again",
        "--board",
        "again",
    ]);
    let e = p.fails(&["import", "check"], "invalid_param", 1);
    assert!(e["message"].as_str().unwrap().contains("again"), "{e}");
    p.ok(&["import", "check", "again"]);
}

/// `board show --tracks --ref C4`: the tracks with an end on a part's or
/// pad's copper, with their ends, as an agent deletes them to re-route a
/// part (ryueda 11.F, round gate-kicad-1 filtered `board scene` by hand).
#[test]
fn board_show_lists_the_tracks_at_a_part() {
    let p = with_kicad_demo();
    let a = p.ok(&["import", "design", "../src/ryu_demo.kicad_pro"]);
    let board = a["boards"][0].as_str().unwrap().to_owned();
    let all = p.ok(&["board", "show", &board, "--tracks"]);
    let all = all["tracks"].as_array().unwrap().clone();
    assert!(
        all.iter()
            .all(|t| t["ends"].as_array().is_some_and(|e| e.len() == 2))
    );
    let pads = p.ok(&["board", "show", &board, "--pads"]);
    let pad = |r: &str| {
        pads["pads"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["reference"] == format!("{board}:{r}"))
            .cloned()
            .unwrap_or_else(|| panic!("no pad {r}"))
    };
    let r1 = p.ok(&["board", "show", &board, "--tracks", "--ref", "R1"]);
    let r1 = r1["tracks"].as_array().unwrap().clone();
    assert!(
        !r1.is_empty() && r1.len() < all.len(),
        "{} of {}",
        r1.len(),
        all.len()
    );
    // Each listed track is on R1's net at one of its pads, and ends there.
    for t in &r1 {
        let near = ["R1/1", "R1/2"].iter().any(|r| {
            let pd = pad(r);
            pd["net"] == t["net"]
                && t["ends"].as_array().unwrap().iter().any(|e| {
                    let d =
                        |i: usize| (e[i].as_i64().unwrap() - pd["at"][i].as_i64().unwrap()).abs();
                    d(0) <= 2_000_000 && d(1) <= 2_000_000
                })
        });
        assert!(near, "{t}");
    }
    let one = p.ok(&["board", "show", &board, "--tracks", "--ref", "R1/1"]);
    let one = one["tracks"].as_array().unwrap();
    assert!(
        one.len() <= r1.len() && one.iter().all(|t| r1.contains(t)),
        "{one:?}"
    );
    p.fails(
        &["board", "show", &board, "--tracks", "--ref", "R99"],
        "not_found",
        1,
    );
}

/// An imported project's components have derived IDs, so a component is
/// named by its designator too, where its ID isn't given (ryueda 11.F,
/// round gate-kicad-1: `component show <block>/C4` was refused).
#[test]
fn a_component_is_named_by_its_designator() {
    let p = with_kicad_demo();
    let a = p.ok(&["import", "design", "../src/ryu_demo.kicad_pro"]);
    let design = a["design"].as_str().unwrap().to_owned();
    let designs = p.ok(&["design", "list"]);
    let root = designs["designs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["id"] == design.as_str())
        .and_then(|d| d["root"].as_str())
        .unwrap()
        .to_owned();
    let r1 = p.ok(&["component", "show", &format!("{root}/R1")]);
    assert_eq!(r1["component"]["refdes"], "R1", "{r1}");
    let id = r1["reference"].as_str().unwrap().to_owned();
    assert_ne!(id, format!("{root}/R1"), "the import derives the ID");
    let by_id = p.ok(&["component", "show", &id]);
    assert_eq!(by_id["reference"], r1["reference"]);
    p.ok(&["component", "edit", &format!("{root}/R1"), "--value", "2k2"]);
    let after = p.ok(&["component", "show", &id]);
    assert_eq!(after["component"]["value"], "2k2", "{after}");
    // A pin by designator too.
    // 15.A: the pin leaves copper joining it to its old net, on purpose (net_short)
    p.ok(&["disconnect", &format!("{root}/R1/1"), "--allow-errors"]);
    p.fails(
        &["component", "show", &format!("{root}/R99")],
        "not_found",
        1,
    );
}

/// An imported project's rails have derived IDs (`rail:owv5eudw3z`), so a
/// board command takes a rail by its name too, in any case (ryueda 11.F,
/// round gate-kicad-1: `board route --net rail:+5V` was refused).
#[test]
fn a_board_command_takes_a_rail_by_its_name() {
    let p = with_kicad_demo();
    let a = p.ok(&["import", "design", "../src/ryu_demo.kicad_pro"]);
    let board = a["boards"][0].as_str().unwrap().to_owned();
    let rails = p.ok(&["rail", "list"]);
    let gnd = rails["rails"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["name"] == "GND")
        .and_then(|r| r["id"].as_str())
        .expect("a GND rail")
        .to_owned();
    assert_ne!(gnd, "gnd", "the import derives the rail's ID");
    let by_id = p.ok(&["board", "length", &board, "--net", &format!("rail:{gnd}")]);
    for name in ["rail:GND", "rail:gnd", "rail:+3V3"] {
        p.ok(&["board", "length", &board, "--net", name]);
    }
    let by_name = p.ok(&["board", "length", &board, "--net", "rail:GND"]);
    assert_eq!(by_name, by_id);
    p.fails(
        &["board", "length", &board, "--net", "rail:nothing"],
        "board_net_not_found",
        1,
    );
    // And a render's --net (gate-altium-1: `board render --net rail:GBVDD`).
    let r = p.ok(&[
        "board", "render", &board, "--net", "rail:GND", "--out", "gnd.png",
    ]);
    assert!(r["net"].as_str().unwrap().starts_with("rail:"), "{r}");
    assert_ne!(r["net"], "rail:GND", "the rail's ID, as the board names it");
}

#[test]
fn a_kicad_import_updates_keeping_our_edits() {
    let p = with_kicad_demo();
    let a = p.ok(&["import", "design", "../src/ryu_demo.kicad_pro"]);
    let board = a["boards"][0].as_str().unwrap().to_owned();
    let u = p.ok(&["import", "update", "ryu_demo"]);
    assert_eq!(
        u["revision"], a["revision"],
        "nothing moved: nothing written"
    );
    for k in ["added", "changed", "deleted", "kept", "conflicts"] {
        assert_eq!(u[k], json!([]), "{k}: {u}");
    }
    let id = |uuid: &str| ryueda::import::ident::derived("ryu_demo", "track", uuid).to_string();
    let ours = id("31444489-cd5d-5534-bb10-d6076e8cf545");
    let theirs = id("f4c33d43-780f-54ca-acd4-449148c06426");
    // The source changes a value and a track's width; we edit another
    // track first.
    edit_src(
        &p,
        "ryu_demo.kicad_sch",
        "(property \"Value\" \"1k\"",
        "(property \"Value\" \"2k2\"",
    );
    edit_src(
        &p,
        "ryu_demo.kicad_pcb",
        "(width 0.25) (layer \"F.Cu\") (net 4) (uuid \"f4c33d43",
        "(width 0.3) (layer \"F.Cu\") (net 4) (uuid \"f4c33d43",
    );
    p.ok(&["board", "track", "edit", &board, &ours, "--width", "0.3"]);
    let u = p.ok(&["import", "update", "ryu_demo"]);
    let changed = listed(&u["changed"]);
    assert!(
        changed
            .iter()
            .any(|x| x.ends_with(&format!("/tracks/{theirs}.json"))),
        "{u}"
    );
    assert!(listed(&u["kept"]).iter().any(|x| x.contains(&ours)), "{u}");
    assert_eq!(u["conflicts"], json!([]));
    assert_eq!(track_width(&p, &board, &theirs), 300_000);
    assert_eq!(track_width(&p, &board, &ours), 300_000);
    // Both sides edit our track: a conflict, ours kept, said once.
    edit_src(
        &p,
        "ryu_demo.kicad_pcb",
        "(width 0.25) (layer \"F.Cu\") (net 10) (uuid \"31444489",
        "(width 0.35) (layer \"F.Cu\") (net 10) (uuid \"31444489",
    );
    let u = p.ok(&["import", "update", "ryu_demo"]);
    assert_eq!(u["conflicts"].as_array().unwrap().len(), 1, "{u}");
    assert_eq!(u["conflicts"][0]["code"], "import_conflict");
    let path = u["conflicts"][0]["details"]["path"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(path.contains(&ours), "{path}");
    assert_eq!(track_width(&p, &board, &ours), 300_000);
    let again = p.ok(&["import", "update", "ryu_demo"]);
    assert_eq!(
        again["conflicts"],
        json!([]),
        "a conflict is said once per source change"
    );
    // The source moves again, and we take it.
    edit_src(
        &p,
        "ryu_demo.kicad_pcb",
        "(width 0.35) (layer \"F.Cu\") (net 10)",
        "(width 0.4) (layer \"F.Cu\") (net 10)",
    );
    let d = p.ok(&[
        "import",
        "update",
        "ryu_demo",
        "--dry-run",
        "--take",
        "source",
    ]);
    assert_eq!(d["dry_run"], true);
    assert_eq!(
        track_width(&p, &board, &ours),
        300_000,
        "a dry run writes nothing"
    );
    let u = p.ok(&["import", "update", "ryu_demo", "--take", "source", &path]);
    assert_eq!(u["conflicts"][0]["details"]["taken"], true, "{u}");
    assert_eq!(track_width(&p, &board, &ours), 400_000);
    // Undo (the daemon's: it keeps the activity) takes the update back.
    let (code, v) = p.run_in(&p.daemon, "board", &["undo"]);
    assert_eq!(code, 0, "{v}");
    let (_, t) = p.run_in(&p.daemon, "board", &["board", "show", &board, "--tracks"]);
    let w = t["result"]["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == ours.as_str())
        .unwrap()["width_nm"]
        .clone();
    assert_eq!(w, 300_000, "{t}");
}

/// `import check` (ryueda 11.B), both ways: clean straight after the
/// import; a pin moved off its net is `import_netlist_differs`; a track
/// deleted opens its net, named under `copper.opens`.
#[test]
fn import_check_compares_the_project_with_its_source() {
    let p = with_kicad_demo();
    let a = p.ok(&["import", "design", "../src/ryu_demo.kicad_pro"]);
    let board = a["boards"][0].as_str().unwrap().to_owned();
    let c = p.ok(&["import", "check", "ryu_demo"]);
    assert_eq!(c["ok"], true, "{c}");
    // A track deleted: its net opens.
    let t =
        ryueda::import::ident::derived("ryu_demo", "track", "f4c33d43-780f-54ca-acd4-449148c06426");
    p.ok(&["board", "track", "delete", &board, t.as_str()]);
    let e = p.fails(&["import", "check", "ryu_demo"], "check_failed", 1);
    let opens = e["details"]["report"]["copper"]["opens"]
        .as_array()
        .unwrap();
    assert_eq!(opens.len(), 1, "{e}");
    assert_eq!(opens[0]["code"], "net_open");
    assert_eq!(e["details"]["report"]["netlist"]["differs"], json!([]));
    // R3's pin 2 (in the root block) off its net.
    let design = a["design"].as_str().unwrap().to_owned();
    let d = p.ok(&["design", "list"]);
    let root = d["designs"][0]["root"].as_str().unwrap().to_owned();
    let nl = p.ok(&["netlist", &design]);
    let pin = nl["nets"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|n| n["members"].as_array().unwrap().iter())
        .find(|m| m["refdes"] == "R3" && m["number"] == "2")
        .unwrap()["pin"]
        .as_str()
        .unwrap()
        .to_owned();
    let comp_pin = pin.split_once(':').unwrap().1.to_owned();
    // 15.A: the pin leaves copper joining it to its old net, on purpose (net_short)
    p.ok(&[
        "disconnect",
        &format!("{root}/{comp_pin}"),
        "--allow-errors",
    ]);
    let e = p.fails(&["import", "check", "ryu_demo"], "check_failed", 1);
    let differs = e["details"]["report"]["netlist"]["differs"]
        .as_array()
        .unwrap();
    assert!(!differs.is_empty(), "{e}");
    assert_eq!(differs[0]["code"], "import_netlist_differs");
    assert!(
        differs.iter().any(|f| f["details"]["pins"]
            .as_array()
            .unwrap()
            .contains(&json!("R3.2"))),
        "{e}"
    );
}

/// A netlist's nets of two pins or more, each `REF.PIN …` sorted.
fn nets_of(netlist: &Value) -> Vec<String> {
    let mut out: Vec<String> = netlist["nets"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|n| {
            let mut pins: Vec<String> = n["members"]
                .as_array()?
                .iter()
                .map(|m| {
                    format!(
                        "{}.{}",
                        m["refdes"].as_str().unwrap_or("?"),
                        m["number"].as_str().unwrap()
                    )
                })
                .collect();
            pins.sort();
            (pins.len() >= 2).then(|| pins.join(" "))
        })
        .collect();
    out.sort();
    out
}

/// Design import (design 1145): the demo KiCad project imported both
/// ways, its nets KiCad's as drawn, the project checking clean.
#[test]
fn the_kicad_demo_project_imports_with_its_nets_kept() {
    let p = with_kicad_demo();
    let a = p.ok(&["import", "design", "../src/ryu_demo.kicad_pro"]);
    assert_eq!(a["name"], "ryu_demo");
    assert_eq!(a["record"], "imports/ryu_demo.json");
    let files: Vec<&str> = a["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f.as_str().unwrap())
        .collect();
    assert_eq!(
        files,
        [
            "../src/chan.kicad_sch",
            "../src/power.kicad_sch",
            "../src/ryu_demo.kicad_dru",
            "../src/ryu_demo.kicad_pcb",
            "../src/ryu_demo.kicad_pro",
            "../src/ryu_demo.kicad_sch"
        ]
    );
    let board = a["boards"][0].as_str().unwrap().to_owned();
    // What the board holds: every net routed (25 segments and an arc),
    // eleven vias (one blind), the GND plane, the rule area, the
    // mounting hole, the silk text, every footprint but the mounting
    // hole placed, and a preset of the project's own.
    let written: Vec<&str> = a["written"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_str().unwrap())
        .collect();
    let count = |folder: &str| {
        written
            .iter()
            .filter(|x| x.starts_with(&format!("boards/{board}/{folder}/")))
            .count()
    };
    assert_eq!(
        [
            count("tracks"),
            count("vias"),
            count("pours"),
            count("keepouts"),
            count("holes"),
            count("drawings"),
            count("placements")
        ],
        [26, 11, 1, 1, 1, 1, 14],
        "{written:?}"
    );
    assert!(written.contains(&"presets/ryu_demo.json"));
    // Every pad where KiCad's own numbers put it: the footprint's place
    // plus its pad turned by its angle (counterclockwise on KiCad's y-down
    // page), y up; bottom parts' pads already flipped in the file.
    let show = p.ok(&["board", "show", &board, "--pads"]);
    let ours: std::collections::BTreeMap<String, (i64, i64)> = show["pads"]
        .as_array()
        .unwrap()
        .iter()
        .map(|pd| {
            let r = pd["reference"].as_str().unwrap();
            let r = r.split_once(':').map_or(r, |(_, x)| x).replace('/', ".");
            (
                r,
                (pd["at"][0].as_i64().unwrap(), pd["at"][1].as_i64().unwrap()),
            )
        })
        .collect();
    let text = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/kicad/project/ryu_demo.kicad_pcb"),
    )
    .unwrap();
    let (pcb, _) = ryueda::kicad::pcb::read(&text).unwrap();
    let num = |n: &ryueda::kicad::sexpr::Sexpr, i: usize| -> f64 {
        n.items()
            .get(i)
            .and_then(|x| x.text())
            .map_or(0.0, |t| t.parse().unwrap())
    };
    let mut checked = 0;
    for f in &pcb.footprints {
        let at = f.child("at").unwrap();
        let (fx, fy, th) = (num(at, 0), num(at, 1), num(at, 2).to_radians());
        let reference = f
            .children("property")
            .find(|x| x.arg(0, "").ok() == Some("Reference"))
            .unwrap()
            .arg(1, "")
            .unwrap()
            .to_owned();
        for pad in f.children("pad") {
            let number = pad.arg(0, "").unwrap();
            if number.is_empty() {
                continue;
            }
            let pa = pad.child("at").unwrap();
            let (x, y) = (num(pa, 0), num(pa, 1));
            let (sin, cos) = ryu_math::sin_cos(th);
            let sx = fx + x * cos + y * sin;
            let sy = fy - x * sin + y * cos;
            let want = ((sx * 1e6).round() as i64, (-sy * 1e6).round() as i64);
            assert_eq!(
                ours.get(&format!("{reference}.{number}")),
                Some(&want),
                "{reference}.{number}"
            );
            checked += 1;
        }
    }
    assert_eq!(checked, 30);
    // The board is routed, every net: DRC finds no error.
    let (code, drc) = p.run_in(&p.direct, "board", &["board", "drc", &board]);
    assert_eq!(code, 0, "{drc}");
    // The USB pair imports at its class's width, and its class's pair
    // rules are the .kicad_pro's (track 0.3 mm, pair 0.2 mm at a 0.15 mm
    // gap, 0.2 mm clearance): not floors lowered to fit what was drawn.
    // USB_DP and USB_DN: U1's pins 1 and 2.
    let usb_nets: Vec<&str> = show["pads"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|pd| {
            let r = pd["reference"].as_str().unwrap();
            let r = r.split_once(':').map_or(r, |(_, x)| x).replace('/', ".");
            r == "U1.1" || r == "U1.2"
        })
        .map(|pd| pd["net"].as_str().unwrap())
        .collect();
    assert_eq!(usb_nets.len(), 2, "{show}");
    let tracks = p.ok(&["board", "show", &board, "--tracks"]);
    let usb: Vec<&serde_json::Value> = tracks["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|t| t["net"].as_str().is_some_and(|n| usb_nets.contains(&n)))
        .collect();
    assert!(usb.len() >= 2, "{tracks}");
    for t in &usb {
        assert_eq!(t["width_nm"], 300_000, "{t}");
    }
    let rules = p.ok(&["board", "rules", "show", &board]);
    let class = rules["rules"]["classes"]
        .as_object()
        .unwrap()
        .values()
        .find(|c| c["pair"]["gap_nm"].is_i64())
        .unwrap_or_else(|| panic!("no class with a pair rule: {rules}"));
    assert_eq!(class["track_width_nm"]["value"], 300_000, "{rules}");
    assert_eq!(class["clearance_nm"]["value"], 200_000, "{rules}");
    assert_eq!(class["pair"]["gap_nm"], 150_000, "{rules}");
    assert_eq!(class["pair"]["width_nm"], 200_000, "{rules}");
    let design = a["design"].as_str().unwrap().to_owned();
    let nl = p.ok(&["netlist", &design]);
    // The schematic's nets, and the board's test point (no symbol) on GND.
    let want: Vec<String> = include_str!("data/kicad/project/ryu_demo.nets")
        .lines()
        .map(|l| {
            if l.starts_with("R1.2 ") {
                "R1.2 R12.2 R4.2 R5.2 R6.2 R7.2 R9.2 TP1.1".to_owned()
            } else {
                l.to_owned()
            }
        })
        .collect();
    assert_eq!(nets_of(&nl), want);
    // The pair and its class, from the project file.
    let usb: Vec<&Value> = nl["nets"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| n["name"].as_str().is_some_and(|x| x.starts_with("USB_D")))
        .collect();
    assert_eq!(usb.len(), 2, "{nl}");
    assert!(
        usb.iter()
            .all(|n| n["class"].is_string() && n["pair"].is_object()),
        "{usb:?}"
    );
    let counts = &a["notes"]["counts"];
    assert_eq!(counts["import_sim_model_dropped"], 1, "{a}");
    assert_eq!(counts["import_implicit_power"], 2, "{a}");
    // Routed and drawn, the project checks clean.
    p.ok(&["check"]);
}

/// Design import from the CLI (design 1145): a dry run writes nothing;
/// an import is one change undo takes back whole (the daemon's); the
/// same name again is refused until forgotten; imported again, the same
/// files byte for byte; laid out fresh, the same nets; `--init` makes the
/// project first.
#[test]
fn importing_a_kicad_project_from_the_cli() {
    let p = with_kicad_demo();
    let dry = p.ok(&["import", "design", "../src/ryu_demo.kicad_pro", "--dry-run"]);
    assert_eq!(dry["dry_run"], true);
    assert!(!p.direct.join("board/imports").exists());
    assert!(!p.daemon.join("board/imports").exists());
    let a = p.ok(&["import", "design", "../src/ryu_demo.kicad_pro"]);
    assert_eq!(a["written"], dry["written"]);
    let files = |top: &Path| -> std::collections::BTreeMap<String, Vec<u8>> {
        let mut out = std::collections::BTreeMap::new();
        let mut stack = vec![top.join("board")];
        while let Some(d) = stack.pop() {
            for e in fs::read_dir(&d).unwrap() {
                let path = e.unwrap().path();
                let rel = path
                    .strip_prefix(top)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                if path.is_dir() {
                    stack.push(path);
                } else if !rel.ends_with("ryueda.json") {
                    out.insert(rel, fs::read(&path).unwrap());
                }
            }
        }
        out
    };
    let after = files(&p.direct);
    // Undo takes the whole import back, models and record included.
    let (code, v) = p.run_in(&p.daemon, "board", &["undo"]);
    assert_eq!(code, 0, "{v}");
    assert!(!p.daemon.join("board/imports/ryu_demo.json").exists());
    let (code, v) = p.run_in(&p.daemon, "board", &["redo"]);
    assert_eq!(code, 0, "{v}");
    assert!(p.daemon.join("board/imports/ryu_demo.json").exists());
    p.fails(
        &["import", "design", "../src/ryu_demo.kicad_pro"],
        "import_exists",
        1,
    );
    // Forgotten, the files stay; imported again under another name they
    // are refused (taken), and forgotten and deleted they come back the
    // same. A dry run first writes nothing (ryueda 15.A).
    let before = ryueda_files(&p.direct.join("board"));
    let v = p.ok(&["import", "forget", "ryu_demo", "--dry-run"]);
    assert_eq!(v["dry_run"], json!(true), "{v}");
    assert_eq!(ryueda_files(&p.direct.join("board")), before);
    assert_eq!(
        p.ok(&["import", "list"])["imports"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    p.ok(&["import", "forget", "ryu_demo"]);
    assert_eq!(p.ok(&["import", "list"])["imports"], json!([]));
    p.fails(
        &["import", "design", "../src/ryu_demo.kicad_pro"],
        "import_id_taken",
        1,
    );
    // Fresh, into a new project made by --init (its own random project
    // ID, so each folder's answer is its own): the same nets.
    for top in [&p.direct, &p.daemon] {
        let (code, fresh) = p.run_in(
            top,
            "board",
            &[
                "import",
                "design",
                "../src/ryu_demo.kicad_pro",
                "--layout",
                "fresh",
                "--init",
                "../fresh",
                "--design",
                "main",
                "--board",
                "pcb",
            ],
        );
        assert_eq!(code, 0, "{fresh}");
        assert_eq!(fresh["result"]["design"], "main");
        assert_eq!(fresh["result"]["boards"], json!(["pcb"]));
        let (code, nl_fresh) = p.run_in(
            top,
            "fresh",
            &["netlist", fresh["result"]["design"].as_str().unwrap()],
        );
        assert_eq!(code, 0, "{nl_fresh}");
        let nl = p.ok(&["netlist", a["design"].as_str().unwrap()]);
        assert_eq!(nets_of(&nl_fresh["result"]), nets_of(&nl));
    }
    // What the first import wrote is what the files hold.
    for (path, bytes) in &after {
        if path.starts_with("board/imports/") {
            continue;
        }
        assert_eq!(&fs::read(p.direct.join(path)).unwrap(), bytes, "{path}");
    }
}

/// Height keepouts (ryueda 9.C): a part taller than the keepout is
/// drc_keepout_height, one whose footprint has no height
/// keepout_height_unknown, alike direct and through the daemon.
#[test]
fn a_height_keepout_judges_parts_by_their_footprints_height() {
    let p = Pair::breakout();
    for args in breakout_board::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let id = breakout_board::BOARD;
    let codes = |v: &Value, code: &str| -> Vec<String> {
        v["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["code"] == code)
            .map(|f| f["details"]["occurrence"].as_str().unwrap().to_owned())
            .collect()
    };
    let k = p.ok(&[
        "board",
        "keepout",
        "add",
        id,
        "--rect=-100,-100,100,100",
        "--layer",
        "top",
        "--max-height",
        "0.5mm",
        "--side",
        "top",
        "--id",
        "lid",
    ]);
    assert_eq!(k["keepouts"][0]["keepout"]["max_height_nm"], 500_000, "{k}");
    let drc = p.ok(&["board", "drc", id]);
    let unknown = codes(&drc, "keepout_height_unknown");
    assert!(
        !unknown.is_empty(),
        "every top part, none with a height: {drc}"
    );
    assert!(codes(&drc, "drc_keepout_height").is_empty());
    // The 0402s 1 mm tall: over the keepout.
    // 15.A: writes the fault on purpose (drc_keepout_height)
    p.ok(&[
        "footprint",
        "edit",
        "r_0402",
        "--height",
        "1mm",
        "--allow-errors",
    ]);
    // An error fails the check; its report holds the findings.
    let drc = p.fails(&["board", "drc", id], "check_failed", 1)["details"]["report"].clone();
    let over = codes(&drc, "drc_keepout_height");
    assert!(!over.is_empty(), "{drc}");
    for o in &over {
        assert!(!codes(&drc, "keepout_height_unknown").contains(o));
    }
    // A taller keepout clears them.
    p.ok(&["board", "keepout", "edit", id, "lid", "--max-height", "2mm"]);
    let drc = p.ok(&["board", "drc", id]);
    assert!(codes(&drc, "drc_keepout_height").is_empty(), "{drc}");
    p.fails(
        &["board", "keepout", "edit", id, "lid", "--max-height=-1mm"],
        "invalid_param",
        1,
    );
}

/// A footprint's access keepout with a height (ryueda 16.E): J1's
/// header gains a 0 mm keepout on its bottom (a programming clip's legs),
/// written as footprint format 5; C1 placed on the bottom under it is
/// drc_keepout_height, and J1 itself never is.
#[test]
fn a_footprints_height_keepout_is_judged_against_other_parts() {
    let p = Pair::breakout();
    for args in breakout_board::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let id = breakout_board::BOARD;
    let ops = json!([{"op": "add", "keepout": "legs",
        "polygon": [["-3", "-3"], ["3", "-3"], ["3", "3"], ["-3", "3"]],
        "keeps": ["placements"], "layers": ["copper.bottom"], "max_height": "0mm"}])
    .to_string();
    p.ok(&["footprint", "edit", "pinheader_1x04", "--ops", &ops]);
    let path = "board/library/footprints/pinheader_1x04.json";
    let f: Value = serde_json::from_str(&fs::read_to_string(p.direct.join(path)).unwrap()).unwrap();
    assert_eq!(f["format"], 5, "a keepout's height is format 5: {f}");
    assert_eq!(f["keepouts"]["legs"]["max_height_nm"], 0, "{f}");
    let over = |v: &Value| -> Vec<String> {
        v["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["code"] == "drc_keepout_height")
            .map(|f| f["details"]["occurrence"].as_str().unwrap().to_owned())
            .collect()
    };
    assert!(
        over(&p.ok(&["board", "drc", id])).is_empty(),
        "nothing on the bottom yet"
    );
    // 16.E: C1 goes under the clip's legs on purpose (drc_keepout_height).
    p.ok(&[
        "board",
        "place",
        id,
        "C1",
        "--at",
        "4,5.5",
        "--side",
        "bottom",
        "--allow-errors",
    ]);
    let (_, d) = p.both_in("board", &["board", "drc", id]);
    let drc = if d["ok"] == json!(true) {
        d["result"].clone()
    } else {
        d["error"]["details"]["report"].clone()
    };
    assert_eq!(over(&drc), [format!("{id}:C1")], "{drc}");
    let f = drc["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["code"] == "drc_keepout_height")
        .unwrap();
    assert_eq!(f["details"]["max_height_nm"], 0);
    assert_eq!(f["details"]["keepout"], format!("{id}:J1#keepout/legs"));
}

/// The plate's envelope (ryueda 9.C, written by ryucad's golden as
/// `tests/data/envelope/plate.envelope.json`) applied to the buck: four
/// NPTH holes, the notch and the rounded corner in its outline, the lid's
/// keepout, the DRC delta of what that breaks, and the PCBA's frame.
#[test]
fn the_plate_envelope_fits_the_buck() {
    let p = Pair::buck_board();
    let id = buck_board::BOARD;
    let file =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/envelope/plate.envelope.json");
    let file = file.to_string_lossy().into_owned();
    let v = p.ok(&["board", "envelope", "apply", id, &file]);
    let mut added: Vec<&str> = v["written"]["added"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_str().unwrap())
        .collect();
    added.sort();
    assert_eq!(added.len(), 5, "four circles and the lid: {v}");
    assert!(v["drc"]["added"].is_array(), "{v}");
    // #1380: the buck's jlc-4l stackup is 1.5862 mm and the plate 1.6 mm.
    let w = &v["warnings"][0];
    assert_eq!(w["code"], "envelope_thickness_differs", "{v}");
    assert_eq!(w["details"]["envelope_nm"], 1_600_000);
    assert_eq!(w["details"]["board_nm"], 1_586_200);
    assert_eq!(w["details"]["difference_nm"], -13_800);
    let check = p.ok(&["board", "envelope", "apply", id, &file, "--check"]);
    assert_eq!(check["applied"], true);
    assert_eq!(check["warnings"][0]["code"], "envelope_thickness_differs");
    // The fix, taken, fits the stackup; applying again says nothing.
    let fix = w["details"]["fix"].as_str().unwrap().to_owned();
    let (head, json) = fix.split_once(" '").unwrap();
    let json = json.strip_suffix('\'').unwrap();
    let mut args: Vec<&str> = head.split(' ').skip(1).collect();
    args.push(json);
    let edited = p.ok(&args);
    assert!(edited.get("warnings").is_none(), "{edited}");
    let again = p.ok(&["board", "envelope", "apply", id, &file]);
    assert!(again.get("warnings").is_none(), "{again}");
    let m = p.ok(&["board", "mcad", id, "--out", "m"]);
    let doc = fs::read(
        p.direct
            .join("board/m")
            .join(m["file_name"].as_str().unwrap_or("buck.pcba.json")),
    )
    .or_else(|_| {
        let dir = p.direct.join("board/m");
        let f = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .find(|p| p.to_string_lossy().ends_with(".pcba.json"))
            .unwrap();
        fs::read(f)
    })
    .unwrap();
    let d = ryu_mcad::read(&doc).unwrap();
    let e = ryu_mcad::envelope::read(&fs::read(&file).unwrap()).unwrap();
    assert_eq!(d.frame, Some(e.frame));
    assert_eq!(
        d.board
            .holes
            .iter()
            .filter(|h| h.kind == ryu_mcad::HoleKind::Hole)
            .count(),
        4
    );
}

/// The buck with its bodies (ryueda 9.D): still DRC clean (bodies change
/// no copper), every footprint but the test point's modelled, and the
/// PCBA's parts each with a model but TP3.
#[test]
fn the_bucks_bodies_keep_it_clean_and_model_it() {
    let p = Pair::buck_bodies();
    let id = buck_board::BOARD;
    let drc = p.ok(&["board", "drc", id]);
    // Clean: 22.B's off-centre track went in 16.D (the buck's GND
    // track from U1/7, redundant with the top pour).
    assert_eq!(
        codes(&unwaived(&drc["findings"])),
        Vec::<String>::new(),
        "{drc}"
    );
    let m = p.ok(&["board", "mcad", id, "--out", "m"]);
    assert_eq!(m["counts"]["parts"], 20, "{m}");
    let dir = p.direct.join("board/m");
    let doc = fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.to_string_lossy().ends_with(".pcba.json"))
        .unwrap();
    let d = ryu_mcad::read(&fs::read(doc).unwrap()).unwrap();
    for (occ, part) in &d.parts {
        let want = usize::from(part.designator != "TP3");
        assert_eq!(part.models.len(), want, "{occ}: {}", part.designator);
    }
    assert_eq!(fs::read_dir(dir.join("models")).unwrap().count(), 8);
}

/// The enclosure round's board (ryueda 9.D, `support/enclosure_board.rs`)
/// on the round's own envelope: DRC clean with no waiver, the envelope
/// applied and current, and the PCBA framed as the envelope is, with a
/// hole per circle.
#[test]
fn the_buck_fits_its_enclosure() {
    let p = Pair::buck_bodies();
    let envelope = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/envelope/enclosure.envelope.json")
        .to_string_lossy()
        .into_owned();
    for args in enclosure_board::script() {
        let args: Vec<String> = args
            .into_iter()
            .map(|a| a.replace("{envelope}", &envelope))
            .collect();
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let id = enclosure_board::BOARD;
    let drc = p.ok(&["board", "drc", id]);
    // Clean: 22.B's off-centre track went in 16.D (the buck's GND
    // track from U1/7, redundant with the top pour).
    assert_eq!(
        codes(&unwaived(&drc["findings"])),
        Vec::<String>::new(),
        "{drc}"
    );
    let check = p.ok(&["board", "envelope", "apply", id, &envelope, "--check"]);
    assert_eq!(check["applied"], true, "{check}");
    p.ok(&["board", "mcad", id, "--out", "m"]);
    let dir = p.direct.join("board/m");
    let doc = fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.to_string_lossy().ends_with(".pcba.json"))
        .unwrap();
    let d = ryu_mcad::read(&fs::read(doc).unwrap()).unwrap();
    let e = ryu_mcad::envelope::read(&fs::read(&envelope).unwrap()).unwrap();
    assert_eq!(d.frame, Some(e.frame));
    assert_eq!(
        d.board
            .holes
            .iter()
            .filter(|h| h.kind == ryu_mcad::HoleKind::Hole)
            .count(),
        e.circles.len()
    );
}

/// Height keepouts' edges (ryueda 9.C): a height equal to the keepout's
/// gives nothing; a bottom part isn't judged by a top keepout; a height
/// of 0 keeps out every part, height or not; a waiver clears the error.
#[test]
fn a_height_keepout_at_its_edges() {
    let p = Pair::breakout();
    for args in breakout_board::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let id = breakout_board::BOARD;
    let of = |v: &Value, code: &str| -> Vec<(String, String)> {
        v["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["code"] == code && f["waived"].is_null())
            .map(|f| {
                (
                    f["details"]["occurrence"].as_str().unwrap().to_owned(),
                    f["id"].as_str().unwrap().to_owned(),
                )
            })
            .collect()
    };
    let report = |p: &Pair| -> Value {
        let (code, v) = p.both_in("board", &["board", "drc", id]);
        if code == 0 {
            v["result"].clone()
        } else {
            v["error"]["details"]["report"].clone()
        }
    };
    let r = |s: &str| format!("{id}:{s}");
    p.ok(&[
        "board",
        "keepout",
        "add",
        id,
        "--rect=-100,-100,100,100",
        "--layer",
        "top",
        "--max-height",
        "1mm",
        "--side",
        "top",
        "--id",
        "lid",
    ]);
    // Equal to the keepout's height: nothing.
    p.ok(&["footprint", "edit", "r_0402", "--height", "1mm"]);
    let v = report(&p);
    assert!(of(&v, "drc_keepout_height").is_empty(), "{v}");
    // R1 on the bottom isn't judged by a top keepout; R2 on top is.
    p.ok(&[
        "board", "place", id, "R1", "--at", "9,8", "--side", "bottom",
    ]);
    // 15.A: writes the fault on purpose (drc_keepout_height)
    p.ok(&[
        "board",
        "keepout",
        "edit",
        id,
        "lid",
        "--max-height",
        "0.5mm",
        "--allow-errors",
    ]);
    let v = report(&p);
    let over: Vec<String> = of(&v, "drc_keepout_height")
        .into_iter()
        .map(|(o, _)| o)
        .collect();
    assert!(over.contains(&r("R2")), "{v}");
    assert!(!over.contains(&r("R1")), "a bottom part: {v}");
    assert!(
        !of(&v, "keepout_height_unknown")
            .iter()
            .any(|(o, _)| *o == r("R1")),
        "{v}"
    );
    // A height of 0: every top part there, with a height or not.
    // 15.A: writes the fault on purpose (drc_keepout_height)
    p.ok(&[
        "board",
        "keepout",
        "edit",
        id,
        "lid",
        "--max-height",
        "0",
        "--allow-errors",
    ]);
    let v = report(&p);
    let over: Vec<String> = of(&v, "drc_keepout_height")
        .into_iter()
        .map(|(o, _)| o)
        .collect();
    assert!(over.contains(&r("R2")) && over.contains(&r("C1")), "{v}");
    assert!(of(&v, "keepout_height_unknown").is_empty(), "{v}");
    // A waiver clears R2's.
    let fid = of(&v, "drc_keepout_height")
        .into_iter()
        .find(|(o, _)| *o == r("R2"))
        .unwrap()
        .1;
    p.ok(&["board", "waive", id, &fid, "--reason", "the lid clears it"]);
    let v = report(&p);
    assert!(
        !of(&v, "drc_keepout_height")
            .iter()
            .any(|(o, _)| *o == r("R2")),
        "{v}"
    );
}

/// Channels from the CLI (ryueda 12.D), both ways: the breakout's `sda`
/// from U1 to J1, its branch to R1 a stub; refused on jlc-2l's stackup,
/// which gives no εr; run once the stackup does, with a stub finding at a
/// low enough band top, waived; written files; edits, refusals, deletes;
/// and a Touchstone file bound, checked and refused.
/// ryueda 15.A: a board with an SI channel deletes whole; the delete
/// takes every file under its folder, whatever its kind (it was refused
/// before, a channel left behind).
#[test]
fn a_board_with_an_si_channel_deletes_whole() {
    let p = Pair::breakout();
    for args in breakout_board::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let id = breakout_board::BOARD;
    p.ok(&[
        "board", "si", "channel", "add", id, "--net", "sda", "--from", "U1/3", "--to", "J1/4",
        "--id", "sda",
    ]);
    p.ok(&["board", "delete", id]);
    for top in [&p.direct, &p.daemon] {
        let dir = top.join("board/boards").join(id);
        assert!(!dir.exists(), "{} is left", dir.display());
    }
    assert_eq!(p.ok(&["board", "list"])["boards"], json!([]));
}

#[test]
fn channels_are_added_run_and_judged_from_the_cli() {
    let p = Pair::breakout();
    for args in breakout_board::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let id = breakout_board::BOARD;
    let a = p.ok(&[
        "board", "si", "channel", "add", id, "--net", "sda", "--from", "U1/3", "--to", "J1/4",
        "--id", "sda",
    ]);
    assert_eq!(a["channels"][0]["reference"], format!("{id}:channel/sda"));
    assert_eq!(
        a["channels"][0]["channel"],
        json!({"kind": "ryueda.channel", "format": 1, "net": "sda",
               "from": {"pads": ["U1/3"]}, "to": {"pads": ["J1/4"]}})
    );
    p.fails(
        &[
            "board", "si", "channel", "add", id, "--net", "nope", "--from", "U1/3", "--to", "J1/4",
        ],
        "board_net_not_found",
        1,
    );
    let e = p.fails(
        &[
            "board", "si", "channel", "add", id, "--pair", "sda", "--from", "U1/3", "--to", "J1/4",
        ],
        "invalid_document",
        1,
    );
    assert_eq!(e["details"]["pointer"], "/from/pads");
    let l = p.ok(&["board", "si", "channel", "list", id]);
    assert_eq!(l["channels"][0]["kind"], "net");
    assert_eq!(l["channels"][0]["faults"], json!([]));
    // jlc-2l's stackup gives no εr: no line to run.
    let e = p.fails(&["board", "si", "run", id], "si_network_invalid", 1);
    assert_eq!(e["details"]["channel"], format!("{id}:channel/sda"));
    let st = r#"{"layers": [{"kind": "copper", "thickness_nm": 35000},
        {"kind": "dielectric", "thickness_nm": 1530000, "er_ppm": 4300000, "loss_ppm": 20000,
         "er_at_hz": 1000000000},
        {"kind": "copper", "thickness_nm": 35000}], "roughness_nm": 500}"#;
    let b = p.ok(&["board", "edit", id, "--stackup", st]);
    assert_eq!(b["board"]["format"], 4);
    let r = p.ok(&["board", "si", "run", id]);
    let c = &r["channels"][0];
    assert_eq!(
        (&c["kind"], &c["tdr"]["mode"]),
        (&json!("net"), &json!("single"))
    );
    assert_eq!(c["stubs"][0]["segment"], "track/sda_r1");
    assert_eq!(
        r["findings"],
        json!([]),
        "R1's branch resonates above 10 GHz"
    );
    // A band to 100 GHz takes its resonance in.
    p.ok(&[
        "board",
        "si",
        "channel",
        "edit",
        id,
        "sda",
        "--band",
        r#"{"to": "100 GHz", "points": 2001}"#,
    ]);
    let r = p.ok(&["board", "si", "run", id, "--channel", "sda"]);
    let f = &r["findings"][0];
    assert_eq!(
        (&f["code"], &r["passed"]),
        (&json!("si_stub"), &json!(false))
    );
    assert_eq!(
        f["refs"],
        json!([format!("{id}:channel/sda"), format!("{id}:track/sda_r1")])
    );
    let fid = f["id"].as_str().unwrap().to_owned();
    p.ok(&["board", "waive", id, &fid, "--reason", "a pull-up's stub"]);
    let r = p.ok(&["board", "si", "run", id]);
    assert_eq!(
        (&r["passed"], &r["findings"][0]["waived"]["reason"]),
        (&json!(true), &json!("a pull-up's stub"))
    );
    // The waiver isn't DRC's to call unused.
    let d = p.ok(&["board", "drc", id]);
    assert!(!d.to_string().contains("waiver_unused"), "{d}");
    // `--si` adds the channels' findings, waived as the board waives them.
    let d = p.ok(&["board", "drc", id, "--si"]);
    assert!(
        d["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["code"] == "si_stub" && f["waived"]["reason"] == "a pull-up's stub"),
        "{d}"
    );
    // Files: Touchstone, CSV, SVG and PNG.
    let out = p.ok(&["board", "si", "run", id, "--out", "si"]);
    assert_eq!(
        out["files"],
        json!([
            "sda.s2p",
            "sda.tdr.csv",
            "sda.s.csv",
            "sda.tdr.svg",
            "sda.tdr.png",
            "sda.s.svg",
            "sda.s.png"
        ])
    );
    let s2p = fs::read_to_string(p.direct.join("board/si/sda.s2p")).unwrap();
    assert!(s2p.starts_with("! ryueda channel sda\n[Version] 2.0\n"));
    assert_eq!(
        s2p,
        fs::read_to_string(p.daemon.join("board/si/sda.s2p")).unwrap()
    );
    // Termination and limits edited and taken off.
    let e = p.ok(&[
        "board",
        "si",
        "channel",
        "edit",
        id,
        "sda",
        "--to-termination",
        "1 kohm",
        "--limits",
        r#"{"insertion_loss": [{"to": "1 GHz", "db": "0.01"}]}"#,
    ]);
    assert_eq!(e["channels"][0]["channel"]["to"]["termination"], "1 kohm");
    let r = p.ok(&["board", "si", "run", id]);
    assert!(
        r["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["code"] == "si_insertion_loss"),
        "{r}"
    );
    p.ok(&[
        "board",
        "si",
        "channel",
        "edit",
        id,
        "sda",
        "--to-termination",
        "none",
        "--limits",
        "none",
        "--band",
        "none",
    ]);
    let s = p.ok(&["board", "si", "channel", "show", id, "sda"]);
    assert_eq!(s["channel"]["to"], json!({"pads": ["J1/4"]}));
    // A route cut: open, a finding.
    p.ok(&["board", "track", "delete", id, "sda"]);
    let r = p.ok(&["board", "si", "run", id]);
    assert_eq!(r["findings"][0]["code"], "si_open");
    p.ok(&["board", "si", "channel", "delete", id, "sda"]);
    assert_eq!(
        p.ok(&["board", "si", "channel", "list", id])["channels"],
        json!([])
    );
    // A Touchstone file: checked, bound, refused when it doesn't fit.
    p.write(
        "board/library/touchstone/thru.s2p",
        "! a matched through\n# GHz S MA R 50\n1 0 0 1 -36 1 -36 0 0\n2 0 0 1 -72 1 -72 0 0\n",
    );
    let t = p.ok(&["board", "si", "touchstone", "check", "thru.s2p"]);
    assert_eq!(
        (&t["ports"], &t["version"], &t["passivity"]["passive"]),
        (&json!(2), &json!("1.1"), &json!(true))
    );
    assert_eq!(t["comments"], json!([" a matched through"]));
    p.fails(
        &["board", "si", "touchstone", "check", "nope.s2p"],
        "not_found",
        1,
    );
    let lc = "r_4k7";
    let set = p.ok(&[
        "libcomp", "si", "set", lc, "thru.s2p", "--port", "1:a", "--port", "2:b",
    ]);
    assert_eq!(set["si"]["ports"][1], json!({"pin": "2", "side": "b"}));
    let e = p.fails(
        &["libcomp", "si", "set", lc, "thru.s2p", "--port", "1:a"],
        "si_port_map",
        1,
    );
    assert!(
        e["message"]
            .as_str()
            .unwrap()
            .contains("1 ports listed for a 2-port file"),
        "{e}"
    );
    p.fails(
        &[
            "libcomp", "si", "set", lc, "thru.s2p", "--port", "1:c", "--port", "2:b",
        ],
        "invalid_param",
        1,
    );
    assert_eq!(p.ok(&["libcomp", "si", "clear", lc])["si"], Value::Null);
}

/// The RP2040's USB channels (ryueda 12.D, design 1144's acceptance):
/// `usb` from the USB-C through its Touchstone file to R5 and R6, and
/// `n_r5_2` from R5 and R6 to the RP2040; both TDRs clean within their
/// tolerances, J6's waived stubs the only findings; then the seeded
/// faults: a ground void under the run (`si_impedance`, beside 8.C's
/// `drc_reference_void`) and a stub through a via (`si_stub`). Release
/// only, as the board's replay is.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test cli the_rp2040s_usb"
)]
fn the_rp2040s_usb_channels_run_clean_and_find_seeded_faults() {
    let p = Pair::rp2040();
    for (path, text) in usb_si::files() {
        p.write(&format!("board/{path}"), &text);
    }
    let id = rp2040_board::BOARD;
    for args in rp2040_board::script().into_iter().chain(usb_si::script(id)) {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let r = p.ok(&["board", "si", "run", id]);
    assert_eq!(r["passed"], true, "{r}");
    let ids: Vec<&str> = r["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, usb_si::J6_STUBS);
    for c in r["channels"].as_array().unwrap() {
        assert_eq!(c["tdr"]["stretches"], json!([]), "{}", c["channel"]);
        assert_eq!(c["tdr"]["mode"], "differential");
    }
    // Channels in their IDs' order: n_r5_2, then usb.
    let c = &r["channels"][0];
    assert_eq!(
        (&c["channel"], &c["tdt"]["skew_ps"]),
        (&json!("n_r5_2"), &json!(0.0))
    );
    // A void in GND under the run.
    p.ok(&[
        "board",
        "keepout",
        "add",
        id,
        "--rect",
        "12,10.5,16,12.5",
        "--layer",
        "in1",
        "--keep",
        "pours",
        "--id",
        "void",
    ]);
    let r = p.ok(&["board", "si", "run", id, "--channel", "n_r5_2"]);
    let f = &r["findings"][0];
    assert_eq!(
        (&f["code"], &f["details"]["segment"]),
        (&json!("si_impedance"), &json!("track/usb2-p0"))
    );
    assert!(f["details"]["ohms"].as_f64().unwrap() > 99.0, "{f}");
    p.ok(&["board", "keepout", "delete", id, "void"]);
    // A stub: a via on the run and 4 mm on the bottom.
    p.ok(&[
        "board",
        "via",
        "add",
        id,
        "--net",
        "n_r5_2",
        "--at",
        "13,11.470996",
        "--id",
        "stubv",
        // A seeded fault: the via sits by the pair's other half and JP6,
        // errors #1565's guard refuses without this.
        "--allow-errors",
    ]);
    p.ok(&[
        "board",
        "track",
        "add",
        id,
        "--net",
        "n_r5_2",
        "--layer",
        "bottom",
        "--path",
        "13,11.470996",
        "13,15.5",
        "--id",
        "stub",
        "--allow-errors",
    ]);
    let r = p.ok(&["board", "si", "run", id, "--channel", "n_r5_2"]);
    let f = &r["findings"][0];
    assert_eq!(
        (&f["code"], &f["details"]["segment"]),
        (&json!("si_stub"), &json!("via/stubv"))
    );
    assert_eq!(r["findings"].as_array().unwrap().len(), 1, "{r}");
}

/// Power integrity on the buck (ryueda 12.E): its rails want a source and
/// a current before they're solved; given them (`buck_board::pi`), the
/// 3V3 rail's 3 A drops 7 mV over its pour and the 5V rail's 1 A 2 mV,
/// every decoupling loop is under 10 mm, and the run passes. Its faults
/// (`buck_board::pi_faults`) give each finding, a waiver takes one, and
/// `--out` writes the drop maps.
#[test]
fn the_bucks_rails_are_solved_and_their_faults_found() {
    let p = Pair::buck_board();
    let id = buck_board::BOARD;
    // No source yet: neither rail is solved, and GND never is.
    let r = p.ok(&["board", "pi", "run", id]);
    assert_eq!(
        r["rails"],
        json!([{"rail": "+3V3", "solved": false, "reason": "no_source"},
               {"rail": "+5V", "solved": false, "reason": "no_source"}])
    );
    assert_eq!(r["findings"][0]["code"], "pi_no_data");
    assert_eq!(r["passed"], true);
    // A load's current must be a current.
    let e = p.fails(
        &["board", "rules", "set", id, "pi.loads=J4/2=3 V"],
        "invalid_param",
        1,
    );
    assert!(
        e["message"].as_str().unwrap().contains("isn't a current"),
        "{e}"
    );
    p.fails(
        &["board", "rules", "set", id, "pi.sources=L1/2=3 A"],
        "invalid_param",
        1,
    );
    // Sources and loads, and the 5V rail's current not yet given.
    p.ok(&[
        "board",
        "rules",
        "set",
        id,
        "pi.sources=L1/2,C1/1",
        "pi.loads=J4/2",
    ]);
    let r = p.ok(&["board", "pi", "run", id]);
    assert_eq!(
        r["rails"][1],
        json!({"rail": "+5V", "solved": false, "reason": "no_current"})
    );
    assert_eq!(r["rails"][0]["reason"], "no_current");
    for args in buck_board::pi() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let r = p.ok(&["board", "pi", "run", id]);
    assert_eq!(
        (&r["passed"], &r["findings"]),
        (&json!(true), &json!([])),
        "{r}"
    );
    let v3 = &r["rails"][0];
    assert_eq!(
        (
            &v3["rail"],
            &v3["sources"],
            &v3["loads"][0]["pad"],
            &v3["loads"][0]["amps"]
        ),
        (
            &json!("+3V3"),
            &json!(["L1/2"]),
            &json!("J4/2"),
            &json!(3.0)
        )
    );
    let drop = v3["loads"][0]["drop_mv"].as_f64().unwrap();
    assert!((6.5..7.5).contains(&drop), "{v3}");
    assert!(v3["mesh"]["refinement_mv"].as_f64().unwrap() < 1.0, "{v3}");
    // U1's VIN is the 5V rail's load: its power-input pin, sharing the
    // rail's 1 A.
    let v5 = &r["rails"][1];
    assert_eq!(
        (&v5["loads"][0]["pad"], &v5["loads"][0]["shared"]),
        (&json!("U1/2"), &json!(true))
    );
    let caps: Vec<(&str, i64)> = r["decoupling"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            (
                c["capacitor"].as_str().unwrap(),
                c["loop_nm"].as_i64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        caps.iter().map(|c| c.0).collect::<Vec<_>>(),
        ["C1", "C2", "C3"]
    );
    assert!(caps.iter().all(|c| c.1 < 10_000_000), "{caps:?}");
    // A component's own current (`pi.current`) over the rail's share.
    p.ok(&[
        "component",
        "edit",
        "buck/u1",
        "--param",
        "pi.current=750 mA",
    ]);
    let one = p.ok(&["board", "pi", "run", id, "--rail", "+5V"]);
    assert_eq!(
        (
            &one["rails"][0]["loads"][0]["amps"],
            &one["rails"][0]["loads"][0]["shared"]
        ),
        (&json!(0.75), &json!(false))
    );
    p.ok(&[
        "component",
        "edit",
        "buck/u1",
        "--unset-param",
        "pi.current",
    ]);
    // One rail by name; decoupling is the whole board's.
    let one = p.ok(&["board", "pi", "run", id, "--rail", "+5V"]);
    assert_eq!(
        (one["rails"].as_array().unwrap().len(), &one["decoupling"]),
        (1, &json!([]))
    );
    p.fails(
        &["board", "pi", "run", id, "--rail", "+12V"],
        "invalid_param",
        1,
    );
    // The faults.
    for args in buck_board::pi_faults() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let r = p.ok(&["board", "pi", "run", id]);
    let codes: Vec<&str> = r["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["code"].as_str().unwrap())
        .collect();
    assert_eq!(
        codes,
        ["pi_ir_drop", "pi_current_density", "pi_decoupling_far"],
        "{r}"
    );
    assert_eq!(r["passed"], false);
    let f = &r["findings"][1];
    assert_eq!(
        (&f["details"]["item"], &f["details"]["amps"]),
        (&json!("track/neck"), &json!(3.0))
    );
    let cap = f["details"]["capacity_amps"].as_f64().unwrap();
    assert!((2.3..2.5).contains(&cap), "{f}");
    let far = &r["findings"][2]["details"];
    assert_eq!(
        (&far["capacitor"], &far["pin"]),
        (&json!("C1"), &json!("U1/2"))
    );
    // The drop waived, the run passes.
    let fid = r["findings"][0]["id"].as_str().unwrap().to_owned();
    p.ok(&[
        "board",
        "waive",
        id,
        &fid,
        "--reason",
        "the neck is the test's",
    ]);
    let r = p.ok(&["board", "pi", "run", id]);
    assert_eq!(r["passed"], true, "{r}");
    // The waiver isn't DRC's to call unused.
    let d = p.ok(&["board", "drc", id]);
    assert!(!d.to_string().contains("waiver_unused"), "{d}");
    // Files: the loads' CSV and a drop map per layer the rail's copper is on.
    let out = p.ok(&["board", "pi", "run", id, "--rail", "+3V3", "--out", "pi"]);
    assert_eq!(
        out["files"],
        json!([
            "pi-3V3.csv",
            "pi-3V3.L0.svg",
            "pi-3V3.L0.png",
            "pi-3V3.L1.svg",
            "pi-3V3.L1.png",
            "pi-3V3.L2.svg",
            "pi-3V3.L2.png",
            "pi-3V3.L3.svg",
            "pi-3V3.L3.png"
        ])
    );
    let csv = fs::read_to_string(p.direct.join("board/pi/pi-3V3.csv")).unwrap();
    assert!(
        csv.starts_with("pad,amps,volts,drop_mv\nJ4/2,3.0,"),
        "{csv}"
    );
    assert_eq!(
        csv,
        fs::read_to_string(p.daemon.join("board/pi/pi-3V3.csv")).unwrap()
    );
}

/// A check's finding adopted into a review (ryueda 22.F, #1554): its
/// code, severity, refs and message with it and where it came from, the
/// file then format 2; the same finding twice is refused, a severity and
/// a message override, an unknown ID says where IDs are, and the adoption
/// undoes.
#[test]
fn a_check_finding_is_adopted_with_its_code_and_refs() {
    let p = Pair::breakout();
    p.ok(&["disconnect", "breakout/r1/1"]);
    let erc = p.ok(&["erc"]);
    let f = erc["designs"][0]["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["code"] == "pin_unconnected")
        .unwrap_or_else(|| panic!("an unconnected pin: {erc}"))
        .clone();
    let from = f["id"].as_str().unwrap();
    p.ok(&["review", "record", "add", "--id", "r1"]);
    let before = fs::read(p.direct.join("board/review/r1.json")).unwrap();
    let a = p.ok(&["review", "record", "finding", "r1", "--from", from]);
    let fid = a["finding"].as_str().unwrap().to_owned();
    let shown = p.ok(&["review", "record", "show", "r1"]);
    let rec = shown["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == fid.as_str())
        .unwrap_or_else(|| panic!("{shown}"))
        .clone();
    assert_eq!(rec["code"], "pin_unconnected", "{rec}");
    assert_eq!(rec["severity"], f["severity"], "{rec}");
    assert_eq!(rec["refs"], f["refs"], "{rec}");
    assert_eq!(rec["message"], f["message"], "{rec}");
    assert_eq!(rec["from"], json!({"check": "erc", "id": from}), "{rec}");
    let text = fs::read_to_string(p.direct.join("board/review/r1.json")).unwrap();
    assert!(text.contains("\"format\": 2"), "{text}");
    // The same finding twice: refused, naming the recorded one.
    let e = p.fails(
        &["review", "record", "finding", "r1", "--from", from],
        "duplicate_id",
        1,
    );
    assert_eq!(e["details"]["id"], json!(fid), "{e}");
    assert_eq!(e["details"]["from"], json!(from), "{e}");
    // --from with --code or --ref: refused by the CLI.
    let (code, _) = p.both_in(
        "board",
        &[
            "review",
            "record",
            "finding",
            "r1",
            "--from",
            from,
            "--code",
            "review_note",
        ],
    );
    assert_eq!(code, 2);
    // Undone (through the daemon: undo is its), the review is as it was.
    let (code, u) = p.run_in(&p.daemon, "board", &["undo"]);
    assert_eq!(code, 0, "{u}");
    assert_eq!(
        fs::read(p.daemon.join("board/review/r1.json")).unwrap(),
        before
    );
}

/// An adopted finding clears on read once its check stops reporting it
/// (ryueda 22.F, #1558): `review record list` and `show` say so, `check`
/// stops counting it, it resolves without a reason (`cleared`), and
/// nothing under `review/` changes until it is resolved.
#[test]
fn an_adopted_finding_clears_when_its_check_stops_reporting_it() {
    let p = Pair::breakout();
    p.ok(&["disconnect", "breakout/r1/1"]);
    let erc = p.ok(&["erc"]);
    let from = erc["designs"][0]["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["code"] == "pin_unconnected")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    p.ok(&["review", "record", "add", "--id", "r1"]);
    let a = p.ok(&[
        "review",
        "record",
        "finding",
        "r1",
        "--from",
        &from,
        "--severity",
        "error",
    ]);
    let fid = a["finding"].as_str().unwrap().to_owned();
    let review = |c: &Value| -> Vec<Value> {
        c["review"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|f| f["details"]["finding"] == fid.as_str())
            .cloned()
            .collect()
    };
    // Reported still: not cleared, and check counts it.
    let shown = p.ok(&["review", "record", "show", "r1"]);
    assert_eq!(shown["findings"][0]["cleared"], false, "{shown}");
    let (_, c) = p.both_in("board", &["check"]);
    let report = c["error"]["details"]["report"].clone();
    assert_eq!(review(&report).len(), 1, "{c}");
    // The pin connected again: its check no longer reports it.
    p.ok(&["connect", "breakout/r1/1", "SDA"]);
    let bytes = |top: &Path| fs::read(top.join("board/review/r1.json")).unwrap();
    let before = (bytes(&p.direct), bytes(&p.daemon));
    let l = p.ok(&["review", "record", "list"]);
    assert_eq!(l["reviews"][0]["findings"]["cleared"], 1, "{l}");
    let shown = p.ok(&["review", "record", "show", "r1"]);
    assert_eq!(shown["findings"][0]["cleared"], true, "{shown}");
    let (_, c) = p.both_in("board", &["check"]);
    let report = if c["ok"] == true {
        c["result"].clone()
    } else {
        c["error"]["details"]["report"].clone()
    };
    assert_eq!(review(&report), Vec::<Value>::new(), "{c}");
    assert_eq!((bytes(&p.direct), bytes(&p.daemon)), before);
    let r = p.ok(&["review", "record", "resolve", "r1", &fid]);
    assert_eq!(r["record"]["findings"][&fid]["reason"], "cleared", "{r}");
}

#[test]
fn an_adopted_finding_takes_a_severity_override() {
    let p = Pair::breakout();
    p.ok(&["disconnect", "breakout/r1/1"]);
    let erc = p.ok(&["erc"]);
    let from = erc["designs"][0]["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["code"] == "pin_unconnected")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    p.ok(&["review", "record", "add", "--id", "r1"]);
    let a = p.ok(&[
        "review",
        "record",
        "finding",
        "r1",
        "--from",
        &from,
        "--severity",
        "warning",
        "--message",
        "left open on purpose until the next spin",
    ]);
    let fid = a["finding"].as_str().unwrap();
    let rec = &a["record"]["findings"][fid];
    assert_eq!(rec["severity"], "warning", "{a}");
    assert_eq!(
        rec["message"], "left open on purpose until the next spin",
        "{a}"
    );
    assert_eq!(rec["code"], "pin_unconnected", "{a}");
}

#[test]
fn an_unknown_finding_id_is_refused_with_where_to_look() {
    let p = Pair::breakout();
    p.ok(&["review", "record", "add", "--id", "r1"]);
    let e = p.fails(
        &[
            "review",
            "record",
            "finding",
            "r1",
            "--from",
            "0123456789abcdef",
        ],
        "invalid_param",
        1,
    );
    assert_eq!(e["details"]["from"], "0123456789abcdef", "{e}");
    assert_eq!(e["details"]["param"], "from", "{e}");
    let hint = e["details"]["hint"].as_str().unwrap_or_default();
    assert!(
        hint.contains("review brief") && hint.contains("check"),
        "{e}"
    );
}

/// A board's DRC finding adopted with --board.
#[test]
fn a_board_finding_is_adopted_with_board() {
    let p = Pair::breakout();
    for args in breakout_board::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let id = breakout_board::BOARD;
    p.ok(&["board", "rules", "set", id, "clearance=0.3mm"]);
    let d = p.both_in("board", &["board", "drc", id]).1;
    let gap = d["error"]["details"]["report"]["findings"]
        .as_array()
        .unwrap_or_else(|| panic!("errors under 0.3 mm: {d}"))
        .iter()
        .find(|f| f["code"] == "drc_clearance")
        .unwrap_or_else(|| panic!("a gap under 0.3 mm: {d}"))
        .clone();
    let from = gap["id"].as_str().unwrap();
    p.ok(&["review", "record", "add", "--id", "r1", "--board", id]);
    let a = p.ok(&[
        "review", "record", "finding", "r1", "--from", from, "--board", id,
    ]);
    let fid = a["finding"].as_str().unwrap();
    let rec = &a["record"]["findings"][fid];
    assert_eq!(rec["code"], "drc_clearance", "{a}");
    assert_eq!(rec["refs"], gap["refs"], "{a}");
    assert_eq!(rec["from"], json!({"check": "drc", "id": from}), "{a}");
}

/// A recorded finding takes the code of any check (ryueda 22.F): ERC's,
/// a part's, DRC's, PI's, a built-in rule's, a testbench measure's; a
/// code no check reports is refused.
#[test]
fn a_finding_records_under_a_checks_code() {
    let p = Pair::buck();
    p.ok(&["review", "record", "add", "--id", "r1"]);
    let finding = |code: &str| {
        [
            "review",
            "record",
            "finding",
            "r1",
            "--code",
            code,
            "--ref",
            "buck/r9",
            "--message",
            "seen in review",
            "--dry-run",
        ]
        .map(str::to_owned)
    };
    for code in [
        "net_short",
        "part_unidentified",
        "pin_unconnected",
        "drc_clearance",
        "pi_decoupling_far",
        "sch_decoupling_missing",
        "sim_measure",
    ] {
        let args = finding(code);
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let d = p.ok(&args);
        assert_eq!(d["dry_run"], true, "{code}: {d}");
    }
    let args = finding("check_failed");
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let e = p.fails(&args, "invalid_param", 1);
    assert_eq!(e["details"]["param"], "code", "{e}");
}

/// Design review on the buck (ryueda 12.F): the built-in checks judge
/// what the parts' data lets them (nothing before the regulator is one),
/// a checklist file's checks hold or don't, a recorded review's open
/// error fails `check` until it is waived, a finding naming what was
/// deleted is `review_stale`, and the brief holds it all, alike in
/// process and through the daemon.
#[test]
fn the_bucks_review_checks_records_and_brief() {
    let p = Pair::buck();
    let r = p.ok(&["review", "checklist", "run"]);
    assert_eq!(r["findings"], json!([]));
    let judged = |r: &Value, code: &str| -> u64 {
        r["coverage"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["code"] == code)
            .and_then(|c| c["judged"].as_u64())
            .unwrap_or(0)
    };
    assert_eq!(judged(&r, "review_divider_ratio"), 0);
    for args in review_round::buck() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let r = p.ok(&["review", "checklist", "run"]);
    assert_eq!(r["findings"], json!([]), "R8 and R7 over R9 set 3.3 V");
    assert_eq!(judged(&r, "review_divider_ratio"), 1);
    assert_eq!(judged(&r, "review_regulator_caps"), 1);
    // R9 10 kΩ: the divider sets 1.63 V.
    p.ok(&["component", "edit", "buck/r9", "--value", "10 kOhm"]);
    let r = p.ok(&["review", "checklist", "run"]);
    let f = &r["findings"][0];
    assert_eq!(
        (&f["code"], &f["details"]["top"], &f["details"]["bottom"]),
        (
            &json!("review_divider_ratio"),
            &json!("R8+R7"),
            &json!("R9")
        )
    );
    assert_eq!(f["details"]["set_volts"], 1.626);
    assert_eq!(f["severity"], "warning");
    p.ok(&["component", "edit", "buck/r9", "--value", "3.3 kOhm"]);
    // A checklist file: VIN's capacitor holds, a 10 µF bulk doesn't, nor
    // EN's pull-up to +5V (R22 pulls it down).
    p.write(
        "board/review/checklists/power.json",
        r#"{"kind": "ryueda.checklist", "format": 1, "name": "Power", "checks": [
            {"id": "vin-cap", "message": "VIN wants a capacitor to ground",
             "select": {"category": "regulator", "pin_name": "VIN"},
             "require": {"part_on_net": {"category": "capacitor", "to": "ground", "min": "4.7 uF"}}},
            {"id": "vin-bulk", "message": "VIN wants 10 uF of bulk",
             "select": {"category": "regulator", "pin_name": "VIN"},
             "require": {"part_on_net": {"category": "capacitor", "to": "ground", "min": "10 uF"}}},
            {"id": "en-pulled", "message": "EN wants a pull-up to +5V",
             "select": {"category": "regulator", "pin_name": "EN"},
             "require": {"pulled_to": {"rail": "+5V"}}}]}"#,
    );
    let l = p.ok(&["review", "checklist", "list"]);
    assert_eq!(l["builtin"].as_array().unwrap().len(), 9);
    assert_eq!(
        l["checklists"][0]["checks"],
        json!(["vin-cap", "vin-bulk", "en-pulled"])
    );
    let r = p.ok(&["review", "checklist", "run"]);
    let checks: Vec<&Value> = r["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| &f["details"]["check"])
        .collect();
    // By code, then references: U1/2 before U1/3.
    assert_eq!(checks, [&json!("vin-bulk"), &json!("en-pulled")], "{r}");
    // A checklist that doesn't read is a fault `check` reports.
    p.write(
        "board/review/checklists/bad.json",
        r#"{"kind": "ryueda.checklist", "format": 1, "name": "Bad", "checks": [
            {"id": "x", "message": "m", "select": {"category": "resistor"},
             "require": {"pulled_to": {"rail": "+5V"}}}]}"#,
    );
    let e = p.fails(&["check"], "check_failed", 1);
    assert!(
        e.to_string().contains("pulled_to needs pins or nets"),
        "{e}"
    );
    for top in [&p.direct, &p.daemon] {
        fs::remove_file(top.join("board/review/checklists/bad.json")).unwrap();
    }
    // A review: a finding recorded, refused twice, with a code no review
    // takes or a reference that doesn't resolve.
    let a = p.ok(&["review", "record", "add", "--id", "r1"]);
    assert_eq!(a["record"]["author"], "agent");
    assert!(a["record"]["revisions"]["project"].is_string());
    let finding = [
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
        "--ref",
        "buck/r9",
        "--message",
        "the divider needs a second look",
    ];
    // A dry run judges the finding (its refs resolved, its ID) and
    // writes nothing (the round's first agent wanted to try refs first).
    let mut dry = finding.to_vec();
    dry.push("--dry-run");
    let d = p.ok(&dry);
    assert_eq!(d["dry_run"], true, "{d}");
    let shown = p.ok(&["review", "record", "show", "r1"]);
    assert_eq!(shown["findings"], json!([]), "{shown}");
    let f = p.ok(&finding);
    assert_eq!(f["finding"], d["finding"]);
    let fid = f["finding"].as_str().unwrap().to_owned();
    p.fails(&finding, "duplicate_id", 1);
    let mut bad = finding;
    bad[5] = "invalid_param";
    p.fails(&bad, "invalid_param", 1);
    let mut bad = finding;
    bad[11] = "buck/r99";
    p.fails(&bad, "ref_unresolved", 1);
    // `check` lists the open error until it is waived.
    let e = p.fails(&["check"], "check_failed", 1);
    let review = &e["details"]["report"]["review"];
    assert_eq!(review[0]["code"], "review_divider_ratio", "{e}");
    assert_eq!(review[0]["details"]["finding"], json!(fid));
    p.fails(
        &["review", "record", "waive", "r1", &fid, "--reason", " "],
        "invalid_param",
        1,
    );
    p.ok(&[
        "review",
        "record",
        "waive",
        "r1",
        &fid,
        "--reason",
        "the ratio is the datasheet's",
    ]);
    let c = p.ok(&["check"]);
    assert!(c.get("review").is_none(), "{c}");
    // A finding naming R22, which is then deleted: review_stale.
    let f = p.ok(&[
        "review",
        "record",
        "finding",
        "r1",
        "--code",
        "review_note",
        "--ref",
        "buck/r22",
        "--message",
        "R22 could go",
    ]);
    let note = f["finding"].as_str().unwrap().to_owned();
    p.ok(&["disconnect", "buck/r22/1"]);
    p.ok(&["disconnect", "buck/r22/2"]);
    p.ok(&["component", "delete", "buck/r22"]);
    let c = p.ok(&["check"]);
    assert_eq!(c["review"][0]["code"], "review_stale", "{c}");
    assert_eq!(c["review"][0]["details"]["refs"], json!(["buck/r22"]));
    let s = p.ok(&["review", "record", "show", "r1"]);
    let shown = s["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["id"] == note.as_str())
        .unwrap();
    assert_eq!(shown["stale"], json!(["buck/r22"]));
    p.ok(&[
        "review",
        "record",
        "resolve",
        "r1",
        &note,
        "--reason",
        "R22 is gone",
    ]);
    let l = p.ok(&["review", "record", "list"]);
    assert_eq!(
        l["reviews"][0]["findings"],
        json!({"open": 0, "resolved": 1, "waived": 1})
    );
    p.fails(
        &["review", "record", "show", "r9"],
        "review_record_not_found",
        1,
    );
    // The brief: the design whole, the checklists and the review, and its
    // sheets drawn.
    let b = p.ok(&["review", "brief", "--out", "brief"]);
    assert_eq!(b["reviews"][0]["review"], "r1");
    assert!(
        b["components"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["refdes"] == "U1" && c["category"] == "regulator")
    );
    assert_eq!(b["files"], json!(["sheets-buck.svg", "sheets-buck.png"]));
    assert_eq!(
        fs::read(p.direct.join("board/brief/sheets-buck.svg")).unwrap(),
        fs::read(p.daemon.join("board/brief/sheets-buck.svg")).unwrap()
    );
}

impl Pair {
    /// The buck and its board (`buck_board`), made in a [`Pair`] whose
    /// every command, the daemon's included, reads the clock and draws
    /// IDs from `env`.
    fn buck_board_with_env(env: &[(&str, &str)]) -> Pair {
        let p = Pair::projects_in(Pair::with_env(env));
        for (path, text) in buck_parts::footprints() {
            p.write(&format!("board/{path}"), &text);
        }
        for args in buck::script()
            .into_iter()
            .chain(buck_parts::script())
            .chain(buck_board::script())
        {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            p.ok(&args);
        }
        p
    }

    /// The buck with 7.G's board replayed (ryueda 17.A's scenarios).
    fn buck_board() -> Pair {
        Pair::fixture("buck-board")
    }
}

/// Comments, requests and assumptions on the buck (ryueda 19.A), alike
/// in process and through the daemon: a comment pinned to a board part
/// and an area, numbered while open; a request whose suggested rule is
/// checked as a dry run, applied and resolved in one change, then stale
/// once the board moves; an assumption made by `assume` and one marked on
/// a write with `--assume`, which `check` lists until a verdict, and
/// which undo takes back with its write; a part gone outdating its
/// comment; and comments never moving the project's revision.
#[test]
fn comments_requests_and_assumptions_on_the_buck() {
    let p = Pair::buck_board_with_env(&[("RYUEDA_NOW", "1765800000"), ("RYUEDA_ID_SEED", "19a")]);
    let rev = p.ok(&["info"])["revision"].clone();
    // A comment on TP3 by the board's name, held by the board's ID with
    // TP3's occurrence, and on an area.
    let c = p.ok(&[
        "comment",
        "add",
        "buck:TP3",
        "--text",
        "TP3 sits too close to the corner",
        "--id",
        "c1",
    ]);
    assert_eq!(
        (&c["comment"], &c["status"]),
        (&json!("c1"), &json!("open")),
        "{c}"
    );
    let a = p.ok(&[
        "comment",
        "add",
        "--area",
        "buck:2,2,6,6",
        "--text",
        "keep this corner clear",
        "--id",
        "c2",
    ]);
    assert_eq!(a["comment"], "c2");
    assert_eq!(
        p.ok(&["info"])["revision"],
        rev,
        "comments are in no revision"
    );
    let l = p.ok(&["comments"]);
    assert_eq!(l["open"], 2);
    let first = &l["comments"][0];
    assert_eq!(first["comment"], "c1");
    assert_eq!(first["number"], 1);
    assert_eq!(
        first["by"],
        json!({"participant": "agent", "kind": "agent"})
    );
    assert_eq!(first["at"], 1765800000);
    assert_eq!(
        first["pins"][0]["ref"],
        format!("{}:TP3", buck_board::BOARD)
    );
    assert!(first["pins"][0]["occurrence"].is_string(), "{first}");
    let at = &first["at_now"][0];
    assert_eq!(
        (&at["stands"], &at["kind"], &at["side"]),
        (&json!(true), &json!("part"), &json!("top")),
        "{at}"
    );
    assert_eq!(at["board"], buck_board::BOARD);
    assert_eq!(
        l["comments"][1]["at_now"][0],
        json!({"area": true, "stands": true, "board": buck_board::BOARD,
               "box": [[2000000, 2000000], [6000000, 6000000]]})
    );
    // Nothing the board doesn't draw, and no pin at all, is refused.
    p.fails(
        &["comment", "add", "buck:C99", "--text", "x"],
        "board_reference_not_found",
        1,
    );
    p.fails(&["comment", "add", "--text", "x"], "usage", 2);
    // A thread: a reply, a claim, someone else can't resolve it, the
    // claimer resolves it naming the change.
    let r = p.ok(&["comment", "reply", "c1", "--text", "moving it"]);
    assert!(r["reply"].is_string(), "{r}");
    p.ok(&["comment", "claim", "c1"]);
    p.fails(
        &["--as", "other", "comment", "resolve", "c1", "--note", "x"],
        "comment_not_open",
        1,
    );
    let moved = p.ok(&[
        "board",
        "place",
        "buck",
        "--ops",
        // Up, clear of the ground via at (4, 2.5): on it, TP3's pad would
        // be drc_via_in_pad (#1475).
        // 16.B: TP3's designator, by J5's pad 2 there, takes DRC's first fix.
        r#"[{"ref": "TP3", "at": ["2.5mm", "3.5mm"], "rotation": "0", "fields": {"reference": {"at": ["3.05mm", "0mm"], "rotation": "0"}}}]"#,
    ]);
    assert!(moved.is_object(), "{moved}");
    let l = p.ok(&["comments", "--ref", "TP3"]);
    assert_eq!(l["comments"][0]["moved"], true, "{l}");
    p.ok(&[
        "comment",
        "resolve",
        "c1",
        "--note",
        "moved in 0.5 mm",
        "--change",
        "7",
    ]);
    let s = p.ok(&["comment", "show", "c1"]);
    assert_eq!(s["state"]["status"], "resolved");
    assert_eq!(s["state"]["resolution"]["activity"], 7);
    assert!(s.get("number").is_none(), "{s}");
    p.fails(&["comment", "claim", "c1"], "comment_not_open", 1);
    p.ok(&["comment", "reopen", "c1"]);
    p.ok(&["comment", "reject", "c1", "--note", "fine as it is"]);
    // A request suggesting a rule: checked as a dry run, its delta kept;
    // applied, the rule is written and the request resolved.
    let suggest = r#"{"method": "board.rules.set", "params": {"board": "buck", "set": ["clearance=0.15mm"]}}"#;
    let q = p.ok(&[
        "comment",
        "add",
        "buck:U1",
        "--text",
        "loosen the clearance",
        "--suggest",
        suggest,
        "--id",
        "q1",
    ]);
    assert_eq!(q["comment"], "q1");
    let shown = p.ok(&["comment", "show", "q1"]);
    assert_eq!(shown["type"], "request");
    assert_eq!(shown["suggest"]["method"], "board.rules.set");
    assert!(shown["suggest"]["delta"]["drc"].is_object(), "{shown}");
    assert!(shown["suggest"]["revisions"][format!("board:{}", buck_board::BOARD)].is_string());
    let applied = p.ok(&["comment", "apply", "q1"]);
    assert_eq!(applied["comment"]["status"], "resolved", "{applied}");
    let rules = p.ok(&["board", "rules", "show", "buck"]);
    assert!(rules.to_string().contains("150000"), "{rules}");
    p.fails(&["comment", "apply", "q1"], "comment_not_open", 1);
    // A second request goes stale once the board moves under it.
    let q2 = r#"{"method": "board.rules.set", "params": {"board": "buck", "set": ["clearance=0.16mm"]}}"#;
    p.ok(&[
        "comment",
        "add",
        "buck:U1",
        "--text",
        "or 0.16",
        "--suggest",
        q2,
        "--id",
        "q2",
    ]);
    p.ok(&["board", "rules", "set", "buck", "clearance=0.17mm"]);
    assert!(p.ok(&["comment", "show", "q2"])["stale"].is_object());
    p.fails(&["comment", "apply", "q2"], "comment_stale", 1);
    // A request someone else has claimed isn't applied: refused before
    // its write, so the rule doesn't change (19.A's review).
    let q3 = r#"{"method": "board.rules.set", "params": {"board": "buck", "set": ["clearance=0.18mm"]}}"#;
    p.ok(&[
        "comment",
        "add",
        "buck:U1",
        "--text",
        "or 0.18",
        "--suggest",
        q3,
        "--id",
        "q3",
    ]);
    p.ok(&["--as", "other", "comment", "claim", "q3"]);
    p.fails(&["comment", "apply", "q3"], "comment_not_open", 1);
    let rules = p.ok(&["board", "rules", "show", "buck"]);
    assert!(!rules.to_string().contains("180000"), "{rules}");
    // Assumptions: one made, one marked on a write; `check` lists both
    // as warnings; undo takes the write and its mark back together.
    p.ok(&[
        "assume",
        "buck/r9",
        "--text",
        "R9 is 3.3 kOhm per the reference design",
        "--confirm",
        "the TPS54331 datasheet's divider table",
        "--field",
        "value",
        "--id",
        "a1",
    ]);
    p.fails(&["assume", "buck/r9", "--text", "x"], "usage", 2);
    let w = p.ok(&[
        "component",
        "edit",
        "buck/r8",
        "--value",
        "10 kOhm",
        "--assume",
        "R8 placeholder until the rail is settled",
        "--confirm",
        "the 3V3 rail's final voltage",
        "--assume-ref",
        "buck/r8",
    ]);
    assert_eq!(w["assumptions"].as_array().map(Vec::len), Some(1), "{w}");
    // A mark that can't be made refuses its write too: R8 keeps 10 kOhm
    // (19.A's review).
    p.fails(
        &[
            "component",
            "edit",
            "buck/r8",
            "--value",
            "11 kOhm",
            "--assume",
            "x",
            "--confirm",
            "y",
            "--assume-ref",
            "buck/nonexistent",
        ],
        "ref_unresolved",
        1,
    );
    let r8 = p.ok(&["component", "show", "buck/r8"]);
    assert!(!r8.to_string().contains("11 kOhm"), "{r8}");
    // `release check` lists the open assumptions and isn't refused for
    // them.
    let r = p.ok(&["release", "check"]);
    let listed: Vec<&Value> = r["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["code"] == "assumption_open")
        .map(|f| &f["details"]["comment"])
        .collect();
    assert!(listed.contains(&&json!("a1")), "{r}");
    assert_eq!(r["passed"], true, "{r}");
    let b = p.ok(&["review", "brief"]);
    let briefed: Vec<&Value> = b["comments"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| &c["comment"])
        .collect();
    assert!(briefed.contains(&&json!("a1")), "{briefed:?}");
    // A render marks open comments' and assumptions' pins on the board.
    p.ok(&[
        "board",
        "render",
        "buck",
        "--out",
        "comments.svg",
        "--comments",
    ]);
    for top in [&p.direct, &p.daemon] {
        let svg = fs::read_to_string(top.join("board/comments.svg")).unwrap();
        assert!(
            svg.contains("<g data-layer=\"comments\">"),
            "comments drawn"
        );
        assert!(
            !svg.contains("data-layer=\"assumptions\""),
            "no assumption is on the board"
        );
    }
    // And a sheet's render marks the assumptions on R9 and R8.
    p.ok(&[
        "render",
        "--block",
        "buck",
        "--out",
        "sheet.svg",
        "--comments",
    ]);
    for top in [&p.direct, &p.daemon] {
        let svg = fs::read_to_string(top.join("board/sheet.svg")).unwrap();
        let marks = svg
            .split("<g data-layer=\"assumptions\"")
            .nth(1)
            .expect("assumptions drawn");
        assert_eq!(marks.matches("<circle").count(), 2, "{marks}");
    }
    let c = p.ok(&["check"]);
    let codes: Vec<&Value> = c["comments"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| &f["code"])
        .collect();
    assert_eq!(
        codes,
        [&json!("assumption_open"), &json!("assumption_open")],
        "{c}"
    );
    assert_eq!(
        c["comments"][0]["details"]["confirm"],
        "the TPS54331 datasheet's divider table"
    );
    // Undo is the daemon's: the write and its mark go in one step there,
    // and the in-process copy is given the same files.
    let marked = w["assumptions"][0]["path"].as_str().unwrap().to_owned();
    let (code, u) = p.run_in(&p.daemon, "board", &["undo"]);
    assert_eq!(code, 0, "{u}");
    let files: Vec<&str> = u["result"]["entry"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["path"].as_str().unwrap())
        .collect();
    assert_eq!(
        files,
        ["blocks/buck/components/r8.json", marked.as_str()],
        "{u}"
    );
    fs::copy(
        p.daemon.join("board/blocks/buck/components/r8.json"),
        p.direct.join("board/blocks/buck/components/r8.json"),
    )
    .unwrap();
    fs::remove_file(p.direct.join("board").join(&marked)).unwrap();
    let l = p.ok(&["comments", "--type", "assumption"]);
    assert_eq!(l["comments"].as_array().unwrap().len(), 1, "{l}");
    p.fails(&["comment", "resolve", "a1"], "invalid_param", 1);
    p.fails(
        &["comment", "resolve", "a1", "--verdict", "confirmed"],
        "invalid_param",
        1,
    );
    p.ok(&[
        "comment",
        "resolve",
        "a1",
        "--verdict",
        "confirmed",
        "--evidence",
        "https://www.ti.com/lit/ds/symlink/tps54331.pdf table 2",
    ]);
    let c = p.ok(&["check"]);
    assert!(c.get("comments").is_none(), "{c}");
    // A comment whose part leaves the board is outdated, and `check` says.
    p.ok(&[
        "comment",
        "add",
        "buck:R22",
        "--text",
        "R22 could go",
        "--id",
        "c3",
    ]);
    p.ok(&["board", "unplace", "buck", "R22"]);
    // (R22 unplaced is the board's error; the comment is a warning.)
    let e = p.fails(&["check"], "check_failed", 1);
    let c = &e["details"]["report"];
    assert_eq!(c["comments"][0]["code"], "comment_outdated", "{c}");
    let s = p.ok(&["comment", "show", "c3"]);
    assert_eq!(s["outdated"][0]["why"], "gone", "{s}");
    // Only its author changes or deletes a comment.
    p.fails(
        &["--as", "other", "comment", "delete", "c3"],
        "comment_not_open",
        1,
    );
    p.ok(&["comment", "edit", "c3", "--text", "R22 is gone now"]);
    p.ok(&["comment", "delete", "c3"]);
    p.fails(&["comment", "show", "c3"], "comment_not_found", 1);
}

/// A watcher of `comments` hears a person's comment as it is made and an
/// agent's reply on it (ryueda 19.A): `comment.changed` with the comment,
/// whether it was added or changed, its type and status, its author and
/// who last spoke.
#[test]
fn watchers_hear_of_comments() {
    let p = Pair::breakout();
    let board = p.daemon.join("board");
    let mut watch = ryueda_std(&p.run);
    watch.current_dir(&board).args([
        "--as",
        "agent",
        "watch",
        "--topic",
        "comments",
        "--count",
        "3",
        "--timeout",
        "60",
    ]);
    let child = watch
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let waiting = std::thread::spawn(move || child.wait_with_output().unwrap());
    // Wait until the watcher's `comments` subscription is registered, not
    // only its participant (#1225, #1678): `daemon status` says what each
    // participant watches, and a comment made before then is no news to
    // it. The deadline fails only a hang, and says which wait it was.
    let subscribed = || {
        let (_, v) = p.run_in(&p.daemon, "board", &["daemon", "status"]);
        v["result"]["participants"].as_array().is_some_and(|l| {
            l.iter().any(|x| {
                x["watching"]
                    .as_array()
                    .is_some_and(|t| t.iter().any(|t| t == "comments"))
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
            since.elapsed() < std::time::Duration::from_secs(60),
            "the watcher never subscribed to comments"
        );
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    // The watcher has subscribed (above): comments are made (each its
    // own, and a reply on it) until it has heard three changes, among
    // them one comment's making and its reply, one after the other.
    let mut n = 0;
    while !waiting.is_finished() && n < 100 {
        let id = format!("c{n}");
        let (code, v) = p.run_in(
            &p.daemon,
            "board",
            &[
                "--as",
                "ann",
                "comment",
                "add",
                "breakout/r1",
                "--text",
                "R1?",
                "--id",
                &id,
            ],
        );
        assert_eq!(code, 0, "{v}");
        let (code, v) = p.run_in(
            &p.daemon,
            "board",
            &["comment", "reply", &id, "--text", "looking"],
        );
        assert_eq!(code, 0, "{v}");
        n += 1;
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let (code, v) = parse(waiting.join().unwrap(), &p.daemon);
    assert_eq!(code, 0, "{v}");
    let notes = v["result"]["notifications"].as_array().unwrap();
    assert_eq!(notes.len(), 3, "{v}");
    assert!(
        notes.iter().all(|n| n["method"] == "comment.changed"),
        "{v}"
    );
    let i = (0..2)
        .find(|&i| notes[i]["params"]["change"] == "added")
        .expect("a comment's making among the first two");
    let (a, b) = (&notes[i]["params"], &notes[i + 1]["params"]);
    assert_eq!(a["comment"], b["comment"], "{v}");
    assert_eq!(
        (&a["change"], &a["type"], &a["status"], &a["by"]),
        (
            &json!("added"),
            &json!("comment"),
            &json!("open"),
            &json!("ann")
        ),
        "{v}"
    );
    assert_eq!(
        (&b["change"], &b["last"]),
        (&json!("changed"), &json!("agent")),
        "{v}"
    );
}

#[test]
fn board_near_lists_what_lies_round_a_pad_and_a_point() {
    let p = Pair::buck_board();
    let id = buck_board::BOARD;
    let v = p.ok(&["board", "near", id, "C4/2", "--within", "1mm"]);
    let items = v["items"].as_array().unwrap();
    assert!(!items.is_empty(), "{v}");
    // C4/2's own track (net ss) touches it: distance 0, first.
    assert_eq!(items[0]["distance_nm"], 0, "{v}");
    assert!(
        items
            .iter()
            .any(|x| x["reference"] == format!("{id}:track/ne6fzro7zc") && x["distance_nm"] == 0),
        "{v}"
    );
    let d: Vec<i64> = items
        .iter()
        .map(|x| x["distance_nm"].as_i64().unwrap())
        .collect();
    assert!(d.windows(2).all(|w| w[0] <= w[1]), "{d:?}");
    assert!(d.iter().all(|x| *x <= 1_000_000));
    // A point, one kind.
    let v = p.ok(&[
        "board",
        "near",
        id,
        "8.3,6.5",
        "--within",
        "2mm",
        "--kind",
        "courtyard",
    ]);
    let items = v["items"].as_array().unwrap();
    assert!(items.iter().all(|x| x["kind"] == "courtyard"), "{v}");
    assert!(
        items.iter().any(|x| x["reference"] == format!("{id}:C4")),
        "{v}"
    );
    p.fails(
        &[
            "board", "near", id, "C4/2", "--within", "1mm", "--kind", "bogus",
        ],
        "invalid_param",
        1,
    );
}

#[test]
fn board_overlaps_lists_each_kind_on_the_buck() {
    let p = Pair::buck_board();
    let id = buck_board::BOARD;
    let mut counts = Vec::new();
    for kind in ["silk-mask", "track-courtyard", "via-pad", "track-split"] {
        let v = p.ok(&["board", "overlaps", id, "--kind", kind]);
        assert_eq!(v["kind"], kind, "{v}");
        counts.push((kind, v["overlaps"].as_array().unwrap().len()));
    }
    println!("buck overlaps: {counts:?}");
    // The buck's DRC is clean, so a via on a pad is its own net's.
    let vp = p.ok(&["board", "overlaps", id, "--kind", "via-pad"]);
    assert!(
        vp["overlaps"]
            .as_array()
            .unwrap()
            .iter()
            .all(|x| x["same_net"] == true),
        "{vp}"
    );
    let split = p.ok(&["board", "overlaps", id, "--kind", "track-split"]);
    assert!(
        split["overlaps"].as_array().unwrap().iter().all(|x| {
            let v = x["void_ppm"].as_i64().unwrap();
            v > 0 && v < 1_000_000
        }),
        "{split}"
    );
    p.fails(
        &["board", "overlaps", id, "--kind", "bogus"],
        "invalid_param",
        1,
    );
    p.fails(
        &[
            "board", "overlaps", id, "--kind", "via-pad", "--layer", "in7",
        ],
        "board_layer_not_found",
        1,
    );
}

#[test]
fn board_describe_gives_the_buck_in_words() {
    let p = Pair::buck_board();
    let id = buck_board::BOARD;
    let v = p.ok(&["board", "describe", id]);
    let parts = v["parts"].as_array().unwrap();
    assert_eq!(parts.len(), 20, "{v}");
    let u1 = parts
        .iter()
        .find(|x| x["reference"] == format!("{id}:U1"))
        .unwrap();
    assert!(
        u1["neighbours"]
            .as_object()
            .unwrap()
            .values()
            .any(|s| !s.as_array().unwrap().is_empty()),
        "{u1}"
    );
    assert!(u1["crowding_ppm"].as_i64().unwrap() > 0, "{u1}");
    assert!(
        v["nets"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["net"] == "ss"),
        "{v}"
    );
    assert!(v["summary"]["findings"].is_object(), "{v}");
    assert_eq!(v["summary"]["density"].as_array().unwrap().len(), 4, "{v}");
    // Narrowed.
    let one = p.ok(&["board", "describe", id, "--ref", "C4", "--net", "ss"]);
    assert_eq!(one["parts"].as_array().unwrap().len(), 1, "{one}");
    assert_eq!(one["nets"].as_array().unwrap().len(), 1, "{one}");
    assert!(one["parts"][0]["open"].is_array(), "{one}");
}

/// #1681: a --ref that names no placed part is refused, not answered
/// with no parts.
#[test]
fn board_describe_refuses_a_part_it_doesnt_place() {
    let p = Pair::buck_board();
    let id = buck_board::BOARD;
    let e = p.fails(&["board", "describe", id, "--ref", "NOPE"], "not_found", 1);
    assert_eq!(e["details"]["part"], "NOPE", "{e}");
}

#[test]
fn board_unroute_leaves_a_parts_connections_as_ratsnest_and_undoes() {
    let p = Pair::buck_board();
    let id = buck_board::BOARD;
    // A net, then a track by ID, each to its junctions (dry runs).
    let n = p.ok(&["--dry-run", "board", "unroute", id, "--net", "comp"]);
    assert_eq!(
        n["removed"]["tracks"],
        json!([format!("{id}:track/5d5zfq2aya")]),
        "{n}"
    );
    let t = p.ok(&["--dry-run", "board", "unroute", id, "track/ne6fzro7zc"]);
    assert_eq!(
        t["removed"]["tracks"],
        json!([format!("{id}:track/ne6fzro7zc")]),
        "{t}"
    );
    p.fails(&["board", "unroute", id, "Q99"], "not_found", 1);
    p.fails(&["board", "unroute", id], "invalid_param", 1);
    // A part, written.
    let v = p.ok(&["board", "unroute", id, "C4"]);
    let tracks: Vec<&str> = v["removed"]["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_str().unwrap())
        .collect();
    assert!(
        tracks.contains(&format!("{id}:track/ne6fzro7zc").as_str()),
        "{v}"
    );
    // ss is open now, as ratsnest:ss:0.
    let open = v["open"].as_array().unwrap();
    assert!(
        open.iter()
            .any(|x| x["net"] == "ss" && x["connection"] == "ratsnest:ss:0"),
        "{v}"
    );
    assert!(v["drc"].is_object(), "{v}");
    // The route command takes the connection it names.
    let dry = p.ok(&[
        "--dry-run",
        "board",
        "route",
        id,
        "--net",
        "ss",
        "--connection",
        "ratsnest:ss:0",
    ]);
    assert_eq!(dry["dry_run"], true, "{dry}");
    // One change: undone through the daemon, ss is routed again.
    let (code, u) = p.run_in(&p.daemon, "board", &["undo"]);
    assert_eq!(code, 0, "{u}");
    let (code, after) = p.run_in(
        &p.daemon,
        "board",
        &["board", "ratsnest", id, "--net", "ss"],
    );
    assert_eq!(code, 0, "{after}");
    assert_eq!(after["result"]["connections"], json!([]), "{after}");
}

/// #1546's case: the buck's C4 swapped from its 0603 (`c_0_1uf`) to the
/// 0805 library component (`c_4_7uf`), its copper judged, its open
/// connections answered, and undone as one change.
#[test]
fn board_swap_keeps_what_still_reaches_and_answers_the_rest_as_ratsnest() {
    let p = Pair::buck_board();
    let id = buck_board::BOARD;
    p.fails(&["board", "swap", id, "C4"], "invalid_param", 1);
    // 15.A: swapped to a footprint whose courtyard touches R22's (drc_courtyard_overlap)
    let v = p.ok(&[
        "board",
        "swap",
        id,
        "C4",
        "--of",
        "c_4_7uf",
        "--allow-errors",
    ]);
    println!("swap: {v}");
    assert_eq!(
        v["swapped"]["occurrences"].as_array().unwrap().len(),
        1,
        "{v}"
    );
    let n = |x: &Value| x["tracks"].as_array().unwrap().len() + x["vias"].as_array().unwrap().len();
    assert!(n(&v["kept"]) + n(&v["removed"]) >= 1, "{v}");
    for x in v["open"].as_array().unwrap() {
        assert!(
            x["connection"].as_str().unwrap().starts_with("ratsnest:"),
            "{v}"
        );
    }
    // No error the swap made names a kept item.
    let kept: Vec<&str> = v["kept"]["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .chain(v["kept"]["vias"].as_array().unwrap())
        .map(|x| x.as_str().unwrap())
        .collect();
    for f in v["drc"]["added"].as_array().into_iter().flatten() {
        if f["severity"] == "error" {
            assert!(
                !f["refs"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|r| kept.contains(&r.as_str().unwrap())),
                "{f}"
            );
        }
    }
    // The component took the new library component.
    let c = p.ok(&["component", "show", "buck/c4"]);
    assert!(c.to_string().contains("c_4_7uf"), "{c}");
    // One change: undone through the daemon, C4 is the 0603 again.
    let (code, u) = p.run_in(&p.daemon, "board", &["undo"]);
    assert_eq!(code, 0, "{u}");
    let (_, c) = p.run_in(&p.daemon, "board", &["component", "show", "buck/c4"]);
    assert!(c.to_string().contains("c_0_1uf"), "{c}");
}

#[test]
fn board_swap_refuses_a_part_the_board_doesnt_place() {
    let p = Pair::buck_board();
    let id = buck_board::BOARD;
    p.ok(&["board", "unplace", id, "C4"]);
    p.fails(
        &["board", "swap", id, "C4", "--of", "c_4_7uf"],
        "swap_not_placed",
        1,
    );
}

/// A component's change that leaves copper off its pads names it
/// (ryueda 17.A): a stub of ss inside C4/2's 0603 pad but clear of the
/// 1206's pads, stranded by `component edit --of c_47uf`.
#[test]
fn component_edit_names_copper_it_strands_and_the_swap() {
    let p = Pair::buck_board();
    let id = buck_board::BOARD;
    p.ok(&[
        "board",
        "track",
        "add",
        "buck",
        "--ops",
        r#"[{"net":"ss","layer":"top","width":"0.1mm","path":[["8.8mm","6.2mm"],["8.8mm","5.0mm"]],"id":"stubsabcde"}]"#,
    ]);
    // A value strands nothing: no key.
    let v = p.ok(&["component", "edit", "buck/c4", "--value", "220nF"]);
    assert!(v.get("stranded").is_none(), "{v}");
    // 15.A: the larger part's courtyard touches R22's (drc_courtyard_overlap)
    let v = p.ok(&[
        "component",
        "edit",
        "buck/c4",
        "--of",
        "c_47uf",
        "--allow-errors",
    ]);
    let s = v["stranded"].as_array().unwrap();
    assert_eq!(s.len(), 1, "{v}");
    assert_eq!(s[0]["board"], id, "{v}");
    assert_eq!(
        s[0]["tracks"],
        json!([format!("{id}:track/stubsabcde")]),
        "{v}"
    );
    assert!(
        s[0]["hint"].as_str().unwrap().contains("board unroute"),
        "{v}"
    );
}

/// `board swap` removes what no longer reaches (#1546): the stub of ss
/// inside C4/2's 0603 pad, clear of the 1206's, goes; ss's own track
/// still reaches pad 2 and stays.
#[test]
fn board_swap_removes_what_no_longer_reaches() {
    let p = Pair::buck_board();
    let id = buck_board::BOARD;
    p.ok(&[
        "board",
        "track",
        "add",
        "buck",
        "--ops",
        r#"[{"net":"ss","layer":"top","width":"0.1mm","path":[["8.8mm","6.2mm"],["8.8mm","5.0mm"]],"id":"stubsabcde"}]"#,
    ]);
    // 15.A: swapped to a footprint whose courtyard touches R22's (drc_courtyard_overlap)
    let v = p.ok(&[
        "board",
        "swap",
        id,
        "C4",
        "--of",
        "c_47uf",
        "--allow-errors",
    ]);
    assert_eq!(
        v["removed"]["tracks"],
        json!([format!("{id}:track/stubsabcde")]),
        "{v}"
    );
    assert_eq!(
        v["kept"]["tracks"],
        json!([format!("{id}:track/ne6fzro7zc")]),
        "{v}"
    );
}

/// Review of 17.A: `board swap` keeps locked copper at the swapped part's
/// pads, and copper the walk wouldn't take, and names it as stranded
/// rather than deleting it.
#[test]
fn board_swap_keeps_locked_copper_and_names_it_stranded() {
    let p = Pair::buck_board();
    let id = buck_board::BOARD;
    p.ok(&[
        "board",
        "track",
        "add",
        "buck",
        "--ops",
        r#"[{"net":"ss","layer":"top","width":"0.1mm","path":[["8.8mm","6.2mm"],["8.8mm","5.0mm"]],"id":"stubsabcde"}]"#,
    ]);
    p.ok(&["board", "track", "edit", id, "stubsabcde", "--lock"]);
    // 15.A: swapped to a footprint whose courtyard touches R22's (drc_courtyard_overlap)
    let v = p.ok(&[
        "board",
        "swap",
        id,
        "C4",
        "--of",
        "c_47uf",
        "--allow-errors",
    ]);
    let stub = format!("{id}:track/stubsabcde");
    assert_eq!(v["removed"]["tracks"], json!([]), "{v}");
    assert_eq!(v["stranded"]["tracks"], json!([stub]), "{v}");
    // #1682: and says why. 16.D's via in C4/1's pad (the buck's
    // smd_to_plane repair) stays too: the ground pours hold it.
    assert_eq!(
        v["stranded_why"],
        json!([
            {"ref": stub, "why": "locked"},
            {
                "ref": format!("{id}:via/c4padvia"),
                "why": "pour",
                "by": [format!("{id}:pour/gnd_in1"), format!("{id}:pour/gnd_top")],
            },
        ]),
        "{v}"
    );
}

/// Review of 17.A: `board unroute` takes a part by its hierarchical
/// occurrence reference (`s1/u1`) as by its designator (`U1`).
#[test]
fn board_unroute_takes_a_hierarchical_occurrence() {
    let p = Pair::breakout();
    for args in breakout_board::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let id = breakout_board::BOARD;
    let by_label = p.ok(&["--dry-run", "board", "unroute", id, "U1"]);
    let by_occ = p.ok(&["--dry-run", "board", "unroute", id, "s1/u1"]);
    assert!(
        !by_label["removed"]["tracks"].as_array().unwrap().is_empty(),
        "{by_label}"
    );
    assert_eq!(by_occ["removed"], by_label["removed"], "{by_occ}");
    // A pad, in the board's own form, still works.
    let pad = p.ok(&["--dry-run", "board", "unroute", id, "U1/5"]);
    assert!(
        !pad["removed"]["tracks"].as_array().unwrap().is_empty(),
        "{pad}"
    );
}

/// The paths an SVG's group `layer` draws; 0 when it has none.
fn svg_group_paths(svg: &str, layer: &str) -> usize {
    svg.split(&format!("<g data-layer=\"{layer}\""))
        .nth(1)
        .map_or(0, |g| g[..g.find("</g>").unwrap()].matches("<path").count())
}

/// `board render --net` on the buck, alike in process and through the
/// daemon: the ground pour's net lights its vias on in1, under their
/// edges, with their holes cut; buck_en's bottom track and via light on
/// the bottom (#1557, #1174).
#[test]
fn board_render_net_lights_tracks_vias_and_holes_on_the_buck() {
    let p = Pair::buck_board();
    let b = buck_board::BOARD;
    for (net, layer, out) in [
        ("rail:gnd", "copper.in1", "gnd.svg"),
        ("buck_en", "copper.bottom", "en.svg"),
    ] {
        p.ok(&[
            "board", "render", b, "--net", net, "--layer", layer, "--out", out,
        ]);
        let svg = fs::read_to_string(p.direct.join("board").join(out)).unwrap();
        assert_eq!(
            svg,
            fs::read_to_string(p.daemon.join("board").join(out)).unwrap(),
            "{out}: alike both ways"
        );
        let lit = svg_group_paths(&svg, &format!("{layer}:net"));
        let holes = svg_group_paths(&svg, &format!("{layer}:holes"));
        let at = |g: &str| svg.find(&format!("data-layer=\"{layer}:{g}\"")).unwrap();
        assert!(at("net") < at("holes") && at("holes") < at("edge"), "{out}");
        match net {
            // The in1 pour and the eighteen ground vias, at least.
            "rail:gnd" => assert!(lit >= 19, "{out}: {lit} lit"),
            // The bottom track and the via it starts at.
            _ => assert!(lit >= 2, "{out}: {lit} lit"),
        }
        assert!(
            holes >= 19,
            "{out}: every via's hole and the parts' ({holes})"
        );
    }
}

/// ryueda 17.B: on the buck, buck_en's first connection, opened, is
/// refused as asked and routed by the search, which says what it did.
#[test]
fn board_route_searches_where_the_route_as_asked_is_refused() {
    let p = Pair::buck_board();
    let id = buck_board::BOARD;
    p.ok(&["board", "unroute", id, "--net", "buck_en"]);
    let conn = [
        "--net",
        "buck_en",
        "--connection",
        "ratsnest:buck_en:0",
        "--mode",
        "walkaround",
    ];
    let mut off = vec!["board", "route", id, "--search", "off"];
    off.extend(conn);
    p.fails(&off, "route_blocked", 1);
    let mut on = vec!["--dry-run", "board", "route", id];
    on.extend(conn);
    let v = p.ok(&on);
    let s = &v["searched"];
    assert!(s["expanded"].as_u64().unwrap() > 0, "{v}");
    assert!(!s["steps"].as_array().unwrap().is_empty(), "{v}");
    let errors = v["drc"]["added"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["severity"] == "error" && f["code"] != "net_open")
        .count();
    assert_eq!(errors, 0, "{v}");
    // Strict mode never searches.
    p.fails(
        &[
            "board",
            "route",
            id,
            "--net",
            "buck_en",
            "--connection",
            "ratsnest:buck_en:0",
            "--mode",
            "strict",
        ],
        "route_blocked",
        1,
    );
}

/// ryueda 17.B: candidates are answered, DRC-judged, fewest vias then
/// shortest first, nothing written, and each one's ops writes it.
#[test]
fn board_route_answers_candidates_that_replay() {
    let p = Pair::buck_board();
    let id = buck_board::BOARD;
    p.ok(&["board", "unroute", id, "--net", "buck_en"]);
    let v = p.ok(&[
        "board",
        "route",
        id,
        "--net",
        "buck_en",
        "--connection",
        "ratsnest:buck_en:0",
        "--candidates",
        "3",
    ]);
    assert_eq!(v["dry_run"], true, "{v}");
    let c = v["candidates"].as_array().unwrap();
    assert!(!c.is_empty() && c.len() <= 3, "{v}");
    let key = |x: &Value| {
        (
            x["vias"].as_u64().unwrap(),
            x["length_nm"].as_u64().unwrap(),
        )
    };
    assert!(c.windows(2).all(|w| key(&w[0]) <= key(&w[1])), "{v}");
    // Nothing was written: the connection is still open.
    let open = p.ok(&["board", "ratsnest", id, "--net", "buck_en"]);
    assert!(!open["connections"].as_array().unwrap().is_empty());
    // The first candidate's ops write it, as asked.
    let ops = c[0]["ops"].to_string();
    let r = p.ok(&["--dry-run", "board", "route", id, "--ops", &ops]);
    assert!(r["searched"].is_null(), "{r}");
    p.fails(
        &[
            "board",
            "route",
            id,
            "--net",
            "buck_en",
            "--connection",
            "ratsnest:buck_en:0",
            "--candidates",
            "9",
        ],
        "invalid_param",
        1,
    );
}

/// ryueda 17.B (the review of #1607): `--candidates` searches only when
/// the route as asked would. In strict mode, with `--search off`, and over
/// waypoints the agent gave, the answer is at most the route as asked.
#[test]
fn board_route_candidates_never_search_where_route_would_not() {
    let p = Pair::buck_board();
    let id = buck_board::BOARD;
    p.ok(&["board", "unroute", id, "--net", "buck_en"]);
    let before = p.ok(&["board", "show", id])["revision"].clone();
    let ask = |extra: &[&str]| {
        let mut a = vec![
            "board",
            "route",
            id,
            "--net",
            "buck_en",
            "--connection",
            "ratsnest:buck_en:0",
            "--candidates",
            "3",
        ];
        a.extend_from_slice(extra);
        p.ok(&a)
    };
    let unsearched = |v: &Value| {
        assert_eq!(v["dry_run"], true, "{v}");
        assert_eq!(v["searched"]["expanded"], 0, "{v}");
        assert_eq!(v["searched"]["windows"], 0, "{v}");
        let c = v["candidates"].as_array().unwrap().clone();
        assert!(c.len() <= 1, "{v}");
        c
    };
    // Strict: the route as asked is blocked, so nothing is offered, and
    // the answer says why: the route as asked's refusal, what blocked it
    // and what to do (ryueda 17.D's round, finding 2).
    let strict = ask(&["--mode", "strict"]);
    assert!(unsearched(&strict).is_empty(), "{strict}");
    let why = &strict["why"];
    assert_eq!(why["code"], "route_blocked", "{strict}");
    assert!(
        why["by"].as_str().is_some_and(|b| !b.is_empty()),
        "{strict}"
    );
    assert!(why["message"].as_str().is_some(), "{strict}");
    assert!(
        why["fix"]
            .as_str()
            .is_some_and(|f| f.contains("--mode strict")),
        "{strict}"
    );
    // `--search off`: at most the route as asked, with no steps.
    let off = ask(&["--search", "off"]);
    for c in unsearched(&off) {
        let steps = &c["ops"]["steps"];
        assert!(steps.as_array().is_none_or(Vec::is_empty), "{off}");
    }
    // A waypoint given: the route through it, and none that drops it.
    let through = ask(&["--through", "7mm,9mm"]);
    let c = unsearched(&through);
    assert_eq!(c.len(), 1, "{through}");
    assert_eq!(
        c[0]["ops"]["steps"],
        json!([{"through": [7_000_000, 9_000_000]}]),
        "{through}"
    );
    // Nothing was written.
    assert_eq!(p.ok(&["board", "show", id])["revision"], before);
}

/// ryueda 17.B (#1590): legal places for a via with its stub, a
/// designator and a part, each judged by DRC and answered with ops that
/// write it; nothing written.
#[test]
fn board_find_site_answers_vias_designators_and_parts() {
    let p = Pair::buck_board();
    let id = buck_board::BOARD;
    let before = p.ok(&["board", "show", id])["revision"].clone();
    let v = p.ok(&[
        "board",
        "find-site",
        id,
        "--via",
        "--net",
        "rail:gnd",
        "--for",
        "C4/1",
    ]);
    let s = v["sites"].as_array().unwrap();
    assert!(!s.is_empty() && s.len() <= 3, "{v}");
    let stub = |x: &Value| x["stub_length_nm"].as_i64().unwrap();
    assert!(s.windows(2).all(|w| stub(&w[0]) <= stub(&w[1])), "{v}");
    let ops = s[0]["ops"].to_string();
    let r = p.ok(&["--dry-run", "board", "route", id, "--ops", &ops]);
    assert_eq!(r["vias"].as_array().unwrap().len(), 1, "{r}");
    let v = p.ok(&[
        "board",
        "find-site",
        id,
        "--via",
        "--net",
        "ss",
        "--near",
        "12,4",
        "--count",
        "2",
    ]);
    assert_eq!(v["sites"].as_array().unwrap().len(), 2, "{v}");
    let d = p.ok(&["board", "find-site", id, "--designator", "C4"]);
    let first = d["sites"][0]["ops"].to_string();
    // #1666: an angle in ops says its unit.
    let rot = &d["sites"][0]["ops"][0]["ref_rotation"];
    assert!(rot.as_str().is_some_and(|s| s.ends_with(" deg")), "{d}");
    let mdeg = d["sites"][0]["rotation_mdeg"].as_i64().unwrap();
    assert_eq!(rot.as_str().unwrap(), format!("{} deg", mdeg / 1000), "{d}");
    let r = p.ok(&["--dry-run", "board", "place", id, "--ops", &first]);
    assert!(
        r["drc"]["added"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| !f["code"].as_str().unwrap().starts_with("silk_")),
        "{r}"
    );
    let part = p.ok(&["board", "find-site", id, "--part", "C4", "--near", "U1"]);
    let ps = part["sites"].as_array().unwrap();
    assert!(
        ps.iter().all(|s| s["ops"][0]["rotation"]
            .as_str()
            .is_some_and(|r| r.ends_with(" deg"))),
        "{part}"
    );
    assert!(!ps.is_empty(), "{part}");
    let rn = |x: &Value| x["ratsnest_nm"].as_i64().unwrap();
    assert!(ps.windows(2).all(|w| rn(&w[0]) <= rn(&w[1])), "{part}");
    // Nothing written.
    assert_eq!(p.ok(&["board", "show", id])["revision"], before);
    p.fails(
        &["board", "find-site", id, "--via", "--net", "ss"],
        "invalid_param",
        1,
    );
    p.fails(
        &[
            "board",
            "find-site",
            id,
            "--via",
            "--net",
            "ss",
            "--near",
            "12,4",
            "--count",
            "9",
        ],
        "invalid_param",
        1,
    );
}

/// The DRC findings no waiver covers. The reference boards waive only
/// their exposed pads' thermal vias (#1475), and those must be all.
fn unwaived(findings: &serde_json::Value) -> serde_json::Value {
    let all = findings.as_array().expect("findings");
    for f in all.iter().filter(|f| !f["waived"].is_null()) {
        assert_eq!(f["code"], "drc_via_in_pad", "{f}");
        assert_eq!(f["waived"]["reason"], "thermal vias in EP, intended", "{f}");
    }
    serde_json::Value::Array(
        all.iter()
            .filter(|f| f["waived"].is_null())
            .cloned()
            .collect(),
    )
}

/// The codes of `findings`, in order.
fn codes(findings: &serde_json::Value) -> Vec<String> {
    findings
        .as_array()
        .expect("findings")
        .iter()
        .map(|f| f["code"].as_str().unwrap_or("").to_owned())
        .collect()
}

/// Plan 18.A: a template file written into a project's own library, in
/// both tops of a pair.
fn write_template(p: &Pair, id: &str, t: Value) {
    let text = format!(
        "{}\n",
        ryu_doc::canonical::to_string(&{
            let mut t = t;
            t["kind"] = json!("ryueda.title_block");
            t["format"] = json!(1);
            t
        })
    );
    p.write(&format!("board/library/title_blocks/{id}.json"), &text);
}

/// Plan 18.A: a file of bytes in both tops of a pair.
fn write_bytes(p: &Pair, rel: &str, bytes: &[u8]) {
    for top in [&p.direct, &p.daemon] {
        let f = top.join(rel);
        fs::create_dir_all(f.parent().unwrap()).unwrap();
        fs::write(f, bytes).unwrap();
    }
}

fn texts_of(scene: &Value) -> Vec<String> {
    scene["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["type"] == "text")
        .map(|i| i["text"].as_str().unwrap().to_owned())
        .collect()
}

/// Plan 18.A (#1470): a taller template takes its height from the
/// drawing area; its cells read the page, the pages and the paper; the
/// first page draws the first block.
#[test]
fn a_title_block_template_is_drawn_and_sizes_the_band() {
    let p = Pair::with_placed_resistor();
    p.ok(&["layout"]);
    let area = |p: &Pair| -> f64 {
        let d = p.ok(&["describe", "--block", "top"]);
        d["blocks"][0]["sheets"][0]["paper"]["area_mm"][1]
            .as_str()
            .unwrap()
            .parse()
            .unwrap()
    };
    let before = area(&p);
    write_template(
        &p,
        "two",
        json!({"name": "Two", "variants": {
            "first": {"size": [100_000_000, 30_000_000], "cells": [{"rect": [0, 0, 100_000_000, 30_000_000], "text": "FIRST {page}/{pages} {paper} {organisation}", "size": 2_500_000}]},
            "continuation": {"size": [100_000_000, 8_000_000], "cells": [{"rect": [0, 0, 100_000_000, 8_000_000], "text": "CONT {page}/{pages}", "size": 2_500_000}]}
        }}),
    );
    p.ok(&["project", "edit", "--property", "organisation=Acme"]);
    let set = p.ok(&["style", "title-block", "set", "--template", "two"]);
    let field = |v: &Value, f: &str| {
        v["title_block"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["field"] == f)
            .cloned()
            .unwrap()
    };
    assert_eq!(field(&set, "template")["value"], "two");
    assert_eq!(field(&set, "template")["from"], "project");
    assert_eq!(before - area(&p), 14.0, "30 + 4 mm against 20");
    let scene = p.ok(&["scene"]);
    let texts = texts_of(&scene);
    assert!(
        texts
            .iter()
            .any(|t| t.starts_with("FIRST 1/1 A") && t.ends_with("Acme")),
        "{texts:?}"
    );
    // A template that doesn't resolve is a warning, and the built-in
    // block is drawn.
    p.ok(&["style", "title-block", "set", "--template", "nowhere"]);
    let (_, check) = p.both_in("board", &["check"]);
    assert!(check.to_string().contains("template_not_found"), "{check}");
    assert!(texts_of(&p.ok(&["scene"])).contains(&"Organisation".to_owned()));
}

/// Plan 18.A (#1469): style title-block sets fields, says where each
/// came from, refuses unknown ones and unsets them.
#[test]
fn style_title_block_sets_fields_and_says_where_they_came_from() {
    let p = Pair::with_placed_resistor();
    let v = p.ok(&[
        "style",
        "title-block",
        "set",
        "title={project_title}",
        "date={date}",
    ]);
    let field = |v: &Value, f: &str| {
        v["title_block"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["field"] == f)
            .cloned()
            .unwrap()
    };
    assert_eq!(field(&v, "title")["value"], "{project_title}");
    assert_eq!(field(&v, "title")["from"], "project");
    assert_eq!(field(&v, "number")["from"], "builtin");
    assert_eq!(field(&v, "template")["value"], "ryu");
    let shown = p.ok(&["style"]);
    assert_eq!(field(&shown, "date")["value"], "{date}");
    let bad = p.fails(
        &["style", "title-block", "set", "bogus=x"],
        "invalid_param",
        1,
    );
    assert!(
        bad["message"]
            .as_str()
            .unwrap()
            .contains("title, number, revision, date, organisation"),
        "{bad}"
    );
    p.ok(&["style", "title-block", "unset", "title", "date"]);
    assert_eq!(p.ok(&["style"])["project"], json!({}));
}

/// Plan 18.A (#1469): an organisation's library project locks its title
/// block; a project is refused; a project has no locks of its own.
#[test]
fn an_organisation_locks_its_title_block() {
    let p = Pair::with_resistor();
    p.write(
        "passives/style.json",
        "{\"format\":1,\"kind\":\"ryueda.style\"}\n",
    );
    p.ok(&["project", "edit", "--style-from", "passives"]);
    p.ok_in(
        "passives",
        &["style", "title-block", "set", "organisation=Acme Ltd"],
    );
    let v = p.ok_in("passives", &["style", "lock", "title_block.organisation"]);
    assert!(
        v["locks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|l| l == "title_block.organisation"),
        "{v}"
    );
    assert!(
        v["lock_details"]
            .as_array()
            .unwrap()
            .iter()
            .any(|l| l["lock"] == "title_block.organisation"),
        "{v}"
    );
    // The library project's own style holds locks without a fault.
    let (_, c) = p.both_in("passives", &["check"]);
    assert!(!c.to_string().contains("style_invalid"), "{c}");
    p.fails(
        &["style", "title-block", "set", "organisation=Other"],
        "style_locked",
        1,
    );
    let shown = p.ok(&["style"]);
    let org = shown["title_block"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["field"] == "organisation")
        .cloned()
        .unwrap();
    assert_eq!(org["from"], "organisation");
    assert_eq!(org["locked"], true);
    assert_eq!(org["value"], "Acme Ltd");
    let no = p.fails(&["style", "lock", "title_block"], "invalid_param", 1);
    assert!(
        no["message"].as_str().unwrap().contains("style_from"),
        "{no}"
    );
    p.ok_in("passives", &["style", "unlock", "title_block.organisation"]);
    p.ok(&["style", "title-block", "set", "organisation=Other"]);
}

/// Plan 18.A (#1470): title-block put with a PNG and an SVG logo, list,
/// show and remove.
#[test]
fn title_blocks_are_put_listed_shown_and_removed() {
    let p = Pair::with_placed_resistor();
    write_bytes(&p, "board/logo.png", &resvg_png(4, 2));
    p.write(
        "board/mark.svg",
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><path d="M0 0 L10 0 L10 10 L5 5 L0 10 Z" fill="#003366"/></svg>"##,
    );
    p.write(
        "board/acme.json",
        r#"{"name": "Acme", "variants": {"first": {"size": [100000000, 20000000], "cells": [{"rect": [0, 0, 60000000, 20000000], "label": "TITLE", "text": "{title}", "size": 3500000}]}}}"#,
    );
    let v = p.ok(&[
        "title-block",
        "put",
        "acme",
        "--json",
        "@acme.json",
        "--logo",
        "logo.png",
        "--logo-rect",
        "60000000,0,80000000,20000000",
        "--logo",
        "mark.svg",
        "--logo-rect",
        "80000000,0,100000000,20000000",
    ]);
    assert_eq!(v["id"], "acme");
    let dir = p.direct.join("board/library/title_blocks");
    assert!(dir.join("acme-logo-1.png").exists());
    let t: Value = serde_json::from_slice(&fs::read(dir.join("acme.json")).unwrap()).unwrap();
    assert_eq!(
        t["variants"]["first"]["images"][0]["file"],
        "acme-logo-1.png"
    );
    let shape = &t["variants"]["first"]["shapes"][0];
    assert_eq!(shape["fill"], "#003366");
    assert_eq!(shape["points"].as_array().unwrap().len(), 6, "{shape}");
    let list = p.ok(&["title-block", "list"]);
    let all = list["title_blocks"].as_array().unwrap();
    assert!(
        all.iter()
            .any(|x| x["id"] == "acme" && x["library"] == "self")
    );
    assert!(all.iter().any(|x| x["id"] == "ryu" && x["drawn"] == true));
    assert_eq!(
        p.ok(&["title-block", "show", "acme"])["template"]["name"],
        "Acme"
    );
    p.ok(&["style", "title-block", "set", "--template", "acme"]);
    let scene = p.ok(&["scene"]);
    assert!(
        scene["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["type"] == "image"),
        "the logo is drawn"
    );
    p.ok(&["style", "title-block", "unset", "template"]);
    p.ok(&["title-block", "remove", "acme"]);
    assert!(!dir.join("acme.json").exists());
    assert!(
        !dir.join("acme-logo-1.png").exists(),
        "its logos go with it"
    );
}

fn resvg_png(w: u32, h: u32) -> Vec<u8> {
    let mut px = resvg::tiny_skia::Pixmap::new(w, h).unwrap();
    px.fill(resvg::tiny_skia::Color::from_rgba8(0, 80, 160, 255));
    px.encode_png().unwrap()
}

/// Plan 18.A: output --date takes YYYY-MM-DD or today, nothing else.
#[test]
fn output_takes_a_date() {
    let p = Pair::with_placed_resistor();
    p.ok(&["output", "--out", "a.pdf", "--date", "2026-12-15"]);
    p.ok(&["output", "--out", "b.pdf", "--date", "today"]);
    p.fails(
        &["output", "--out", "c.pdf", "--date", "15/12/2026"],
        "invalid_param",
        1,
    );
}

/// Plan 18.A (#1483): render draws each sheet on its paper with its title
/// block unless fitted or told not to; never with --frame.
#[test]
fn render_draws_the_title_block_unless_fitted_or_told_not_to() {
    let p = Pair::with_placed_resistor();
    p.ok(&["layout"]);
    p.ok(&["project", "edit", "--property", "doc_number=D-0042"]);
    let svg = |args: &[&str]| {
        let mut a = vec!["render", "--block", "top", "--out", "r.svg"];
        a.extend_from_slice(args);
        let v = p.ok(&a);
        (fs::read_to_string(p.direct.join("board/r.svg")).unwrap(), v)
    };
    let (paper, v) = svg(&[]);
    assert!(paper.contains(">D-0042<"), "the title block's number");
    assert_eq!(v["paper"], true);
    assert!(!svg(&["--fit"]).0.contains(">D-0042<"));
    assert!(!svg(&["--no-paper"]).0.contains(">D-0042<"));
    assert!(svg(&["--fit", "--paper"]).0.contains(">D-0042<"));
    let png = p.ok(&["render", "--block", "top", "--out", "r.png"]);
    assert_eq!(png["paper"], true);
    p.fails(
        &[
            "render", "--block", "top", "--fit", "--paper", "--sheet", "s1", "--frame", "working",
            "--out", "x.svg",
        ],
        "invalid_param",
        1,
    );
    // --comments marks the frameless canvas: no paper by default, and
    // --paper refused (ryueda 19.A's pins are in canvas coordinates).
    let (marked, v) = svg(&["--comments"]);
    assert!(
        !marked.contains(">D-0042<"),
        "no title block with --comments"
    );
    assert_eq!(v["paper"], false, "{v}");
    p.fails(
        &[
            "render",
            "--block",
            "top",
            "--comments",
            "--paper",
            "--out",
            "x.svg",
        ],
        "invalid_param",
        1,
    );
}

/// Plan 18.A (#952): scene lists every block the design places, each
/// once, with its occurrences and sheets.
#[test]
fn scene_lists_every_block_the_design_places() {
    let p = Pair::breakout();
    p.ok(&["layout"]);
    let s = p.ok(&["scene"]);
    let blocks = s["blocks"].as_array().expect("blocks");
    let ids: Vec<&str> = blocks
        .iter()
        .map(|b| b["block"].as_str().unwrap())
        .collect();
    assert_eq!(ids[0], s["block"].as_str().unwrap(), "the root first");
    assert!(ids.len() >= 2, "{ids:?}");
    let mut sorted = ids.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(sorted.len(), ids.len(), "each block once");
    for b in blocks {
        assert!(b["laid_out"].as_bool().unwrap(), "{b}");
        let sheets = b["sheets"].as_array().unwrap();
        assert!(!sheets.is_empty(), "{b}");
        assert!(sheets[0]["id"].is_string() && sheets[0]["paper"].is_string());
        assert!(!b["instances"].as_array().unwrap().is_empty());
    }
    let one = p.ok(&["scene", "--block", ids[1]]);
    assert!(
        one.get("blocks").is_none() || one["blocks"].is_null() || one["blocks"] == s["blocks"],
        "{one}"
    );
}

/// Plan 18.A (#1471): a pin named ~{PB} reads as PB in the netlist and
/// the scene, its name as written beside it.
#[test]
fn an_active_low_pin_reads_without_its_markup() {
    let p = Pair::with_placed_resistor();
    p.ok(&[
        "symbol",
        "edit",
        "r",
        "--ops",
        r#"[{"op":"set","pin":"1","name":"~{PB}"}]"#,
    ]);
    let n = p.ok(&["netlist"]).to_string();
    assert!(n.contains(r#""name":"~{PB}""#), "{n}");
    assert!(n.contains(r#""text":"PB""#), "{n}");
    let s = p.ok(&["scene"]);
    let pin = s["pins"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["name"] == "~{PB}")
        .cloned()
        .expect("the pin");
    assert_eq!(pin["text"], "PB");
}

/// A `.SchDot` as Altium writes one: a FileHeader of records and a
/// Storage stream of zlib images (plan 18.A).
fn schdot(recs: &[&str], images: &[(&str, &[u8])]) -> Vec<u8> {
    fn text(b: &[u8]) -> Vec<u8> {
        let mut out = ((b.len() + 1) as u32).to_le_bytes().to_vec();
        out.extend_from_slice(b);
        out.push(0);
        out
    }
    let mut b = ryu_cfb::testing::Builder::default();
    let mut data = text(
        format!(
            "|HEADER=Protel for Windows - Schematic Capture Binary File Version 5.0|Weight={}",
            recs.len()
        )
        .as_bytes(),
    );
    for r in recs {
        data.extend(text(r.as_bytes()));
    }
    b.stream("FileHeader", &data);
    let mut store = text(format!("|HEADER=Icon storage|Weight={}", images.len()).as_bytes());
    for (name, bytes) in images {
        let packed = miniz_oxide::deflate::compress_to_vec_zlib(bytes, 6);
        let mut body = vec![0xD0, name.len() as u8];
        body.extend(name.as_bytes());
        body.extend(&(packed.len() as u32).to_le_bytes());
        body.extend(&packed);
        let mut rec = ((body.len() as u32) | (1 << 24)).to_le_bytes().to_vec();
        rec.extend(body);
        store.extend(rec);
    }
    b.stream("Storage", &store);
    b.build()
}

/// Plan 18.A (#1470): an Altium sheet template imported as a title
/// block, its logo beside it, a JPEG left out with a warning; again,
/// byte for byte.
#[test]
fn a_schdot_becomes_a_title_block() {
    let p = Pair::with_placed_resistor();
    let file = schdot(
        &[
            "|RECORD=31|FontIdCount=2|Size1=10|Size2=16|Bold2=T",
            "|RECORD=14|Location.X=1000|Location.Y=0|Corner.X=1500|Corner.Y=120",
            "|RECORD=13|Location.X=1000|Location.Y=80|Corner.X=1500|Corner.Y=80|LineWidth=2",
            "|RECORD=4|Location.X=1010|Location.Y=100|Text=TITLE|FontID=1",
            "|RECORD=4|Location.X=1010|Location.Y=85|Text==Title|FontID=2",
            "|RECORD=4|Location.X=1010|Location.Y=40|Text=DWG NO =DocumentNumber|FontID=1",
            "|RECORD=4|Location.X=1010|Location.Y=25|Text=SIZE =SheetSize|FontID=1",
            "|RECORD=4|Location.X=1010|Location.Y=10|Text=SHEET =SheetNumber OF =SheetTotal|FontID=1",
            "|RECORD=4|Location.X=1200|Location.Y=60|Text=ACME|FontID=2",
            "|RECORD=30|Location.X=1400|Location.Y=10|Corner.X=1490|Corner.Y=70|EmbedImage=T|FileName=C:\\logos\\acme.png",
            "|RECORD=30|Location.X=1300|Location.Y=10|Corner.X=1390|Corner.Y=70|EmbedImage=T|FileName=x.jpg",
        ],
        &[
            ("C:\\logos\\acme.png", &resvg_png(3, 2)),
            ("x.jpg", &[0xFF, 0xD8, 0xFF]),
        ],
    );
    write_bytes(&p, "board/ACME_A3.SchDot", &file);
    let v = p.ok(&["import", "altium", "ACME_A3.SchDot", "--id", "acme_a3"]);
    assert_eq!(v["title_blocks"][0]["id"], "acme_a3");
    assert!(
        v["notes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["code"] == "title_block_image_unsupported"),
        "{v}"
    );
    let path = p.direct.join("board/library/title_blocks/acme_a3.json");
    let t: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let first = &t["variants"]["first"];
    assert_eq!(first["size"], json!([127_000_000, 30_480_000]));
    let texts: Vec<&str> = first["cells"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["text"].as_str().unwrap())
        .collect();
    for want in [
        "{title}", "{number}", "{paper}", "{page}", "{pages}", "TITLE", "ACME",
    ] {
        assert!(
            texts.iter().any(|t| t.contains(want)),
            "{want} in {texts:?}"
        );
    }
    assert_eq!(first["images"][0]["file"], "acme_a3-logo-1.png");
    assert!(
        p.direct
            .join("board/library/title_blocks/acme_a3-logo-1.png")
            .exists()
    );
    let before = fs::read(&path).unwrap();
    p.ok(&["import", "altium", "ACME_A3.SchDot", "--id", "acme_a3"]);
    assert_eq!(before, fs::read(&path).unwrap(), "again, byte for byte");
    p.ok(&["style", "title-block", "set", "--template", "acme_a3"]);
    let texts = texts_of(&p.ok(&["scene"]));
    assert!(
        texts.iter().any(|t| t.starts_with("SHEET 1 OF")),
        "{texts:?}"
    );
}

/// `board fanout` on the RP2040 placed with its planes and no copper
/// (ryueda 17.C): U3's QFN recognised as a quad, its ten plane pads each
/// given a via to its plane (GND to in1, +3V3 to in2) and a stub, most at
/// the pattern's sites; DRC adds nothing; the exposed pad takes a via in
/// its own copper only when named; a class fans out its signals; the
/// write is one change, done once and undone.
/// A fanout's DRC delta: nothing but `silk_over_via` warnings (ryueda
/// 16.B) and `smd_to_corner` ones (16.D). Its vias don't keep clear of
/// silk yet: one by U3 lies under its outline art, one under C8's
/// designator; the fabricator prints silk over a tented via unevenly, a
/// warning. And its stubs don't keep their first bend 0.2 mm out yet
/// (U3/49's bends 0.17 mm out): #1883, for 16.F.
fn adds_only_silk_over_via(v: &Value) {
    for f in v["drc"]["added"].as_array().unwrap() {
        assert!(
            ["silk_over_via", "smd_to_corner"].contains(&f["code"].as_str().unwrap())
                && f["severity"] == "warning",
            "{v}"
        );
    }
}

#[test]
fn board_fanout_escapes_the_rp2040s_qfn_to_its_planes() {
    let p = Pair::fixture("rp2040-placed");
    let id = rp2040_board::BOARD;
    let v = p.ok(&["--dry-run", "board", "fanout", id, "U3"]);
    assert_eq!(v["arrays"], json!({"U3": "quad"}), "{v}");
    assert_eq!(v["left"], json!([]), "{v}");
    adds_only_silk_over_via(&v);
    assert_eq!(v["rounds"], 1, "{v}");
    let fanned = v["fanned"].as_array().unwrap();
    assert_eq!(fanned.len(), 10, "{v}");
    for f in fanned {
        let want = if f["net"] == "rail:gnd" { "in1" } else { "in2" };
        assert_eq!(f["via"]["to_layer"], want, "{f}");
        assert!(f["stub"]["length_nm"].as_i64().unwrap() <= 2_000_000, "{f}");
    }
    // U3/49's pattern site would touch U3/48's via (both +3V3): the
    // guard refuses it and the finder's site is taken.
    let pattern = fanned.iter().filter(|f| f["site"] == "pattern").count();
    assert_eq!(pattern, 7, "{v}");
    assert_eq!(
        fanned.iter().find(|f| f["pad"] == "U3/49").unwrap()["site"],
        "finder"
    );
    // The exposed pad (U3/57, GND) takes its via in its own copper only
    // when named.
    assert_eq!(
        fanned.iter().find(|f| f["pad"] == "U3/57").unwrap()["site"],
        "finder"
    );
    let in_pad = [
        "--dry-run",
        "board",
        "fanout",
        id,
        "U3",
        "--via-in-pad",
        "U3/57",
    ];
    // jlc-4l fills and caps vias in pads (ryueda 16.A's `via_in_pad`
    // rule, `filled` by default): it sits wholly in its own pad.
    let v = p.ok(&in_pad);
    let ep = v["fanned"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["pad"] == "U3/57")
        .unwrap_or_else(|| panic!("{v}"))
        .clone();
    assert_eq!(
        (ep["site"].clone(), ep["stub"].clone()),
        (json!("in_pad"), Value::Null),
        "{ep}"
    );
    // A rule forbidding vias in U3's pads makes it drc_via_in_pad (#1475):
    // refused, the pad left.
    p.ok(&[
        "board",
        "rules",
        "add",
        id,
        "nofill",
        "--scope",
        r#"{"part":"U3"}"#,
        "--priority",
        "1",
        "via_in_pad=forbidden",
    ]);
    let v = p.ok(&in_pad);
    let left = v["left"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["pad"] == "U3/57")
        .unwrap_or_else(|| panic!("{v}"));
    assert_eq!(left["code"], "route_blocked", "{v}");
    p.ok(&["board", "rules", "remove", id, "nofill"]);
    // A class's signals (the QSPI bus) on U3 alone.
    let v = p.ok(&["--dry-run", "board", "fanout", id, "U3", "--class", "qspi"]);
    assert_eq!(v["fanned"].as_array().unwrap().len(), 6, "{v}");
    assert_eq!(v["left"], json!([]), "{v}");
    // Written: once. Again, nothing is left to fan out; undo puts it back.
    let v = p.ok(&["board", "fanout", id, "U3"]);
    adds_only_silk_over_via(&v);
    let e = p.fails(&["board", "fanout", id, "U3"], "fanout_none", 1);
    assert_eq!(e["details"]["considered"], 10, "{e}");
    let (code, _) = p.run_in(&p.daemon, "board", &["undo"]);
    assert_eq!(code, 0);
    let (code, v) = p.run_in(
        &p.daemon,
        "board",
        &["--dry-run", "board", "fanout", id, "U3"],
    );
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["result"]["fanned"].as_array().unwrap().len(), 10, "{v}");
}

/// `board fanout --id P` (ryueda 17.D): each fanned pad's stub tracks
/// are `P-<pad>-0`, `-1` … and its via `P-<pad>-v0`, the pad written as
/// an ID (`U1/4` as `u1-4`), so a round's fixture can pin them; an ID
/// that isn't one is refused before anything is built.
#[test]
fn board_fanout_names_its_copper_by_id() {
    let p = Pair::fixture("rp2040-placed");
    let id = rp2040_board::BOARD;
    let v = p.ok(&["board", "fanout", id, "U1", "--id", "f1"]);
    let fanned = v["fanned"].as_array().unwrap();
    assert!(!fanned.is_empty(), "{v}");
    for f in fanned {
        let slug = f["pad"].as_str().unwrap().to_lowercase().replace('/', "-");
        assert_eq!(f["via"]["id"], json!(format!("f1-{slug}-v0")), "{f}");
        for (i, t) in f["stub"]["tracks"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            assert_eq!(t, &json!(format!("f1-{slug}-{i}")), "{f}");
        }
    }
    let via = fanned[0]["via"]["id"].as_str().unwrap();
    for top in [&p.direct, &p.daemon] {
        let proj = ryueda::project::Project::load(&top.join("board")).unwrap();
        let bid = ryueda::id::Id::parse(id, "board").unwrap();
        assert!(
            proj.boards[&bid].vias.keys().any(|k| k.as_str() == via),
            "{via} isn't on the board"
        );
    }
    p.fails(
        &["board", "fanout", id, "U3", "--id", "F 1"],
        "invalid_id",
        1,
    );
    // Without --id, as 17.C wrote it.
    let (code, _) = p.run_in(&p.daemon, "board", &["undo"]);
    assert_eq!(code, 0);
    let (code, again) = p.run_in(
        &p.daemon,
        "board",
        &["--dry-run", "board", "fanout", id, "U1"],
    );
    assert_eq!(code, 0, "{again}");
    assert!(!again.to_string().contains("\"f1-"), "{again}");
}

/// `board fanout` on a partly routed board (ryueda 17.C's review): a GND
/// track already passes over U3/19's pattern site. The pad's via and
/// stub never touch it (the owner's line: no autorouter): the site is
/// refused, the pad takes another or is left naming the track under
/// `joins`, and once written the pad and the track are still apart
/// (`board measure`'s `same_island`).
#[test]
fn board_fanout_never_joins_its_nets_copper() {
    let p = Pair::fixture("rp2040-placed");
    let id = rp2040_board::BOARD;
    let v = p.ok(&["--dry-run", "board", "fanout", id, "U3"]);
    let f19 = v["fanned"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["pad"] == "U3/19")
        .unwrap()
        .clone();
    assert_eq!(f19["site"], "pattern", "{f19}");
    assert_eq!(f19["via"]["at"], json!([27_788_000, 10_000_000]), "{f19}");
    p.ok(&[
        "board",
        "track",
        "add",
        id,
        "--net",
        "rail:gnd",
        "--layer",
        "top",
        "--path",
        "27.788,9.5",
        "27.788,10.5",
        "--id",
        "pass",
    ]);
    let track = format!("{id}:track/pass");
    let joined = || {
        let m = p.ok(&["board", "measure", id, "U3/19", "track/pass"]);
        m["closest"]["same_island"]
            .as_bool()
            .unwrap_or_else(|| panic!("{m}"))
    };
    assert!(!joined());
    let v = p.ok(&["board", "fanout", id, "U3"]);
    adds_only_silk_over_via(&v);
    match v["fanned"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["pad"] == "U3/19")
    {
        Some(f) => assert_ne!(f["site"], "pattern", "{v}"),
        None => {
            let l = v["left"]
                .as_array()
                .unwrap()
                .iter()
                .find(|l| l["pad"] == "U3/19")
                .unwrap();
            assert_eq!(l["joins"], track.as_str(), "{v}");
        }
    }
    assert!(!joined(), "the fanout joined U3/19 to {track}: {v}");
}

/// `board fanout`'s refusals and its rule (ryueda 17.C), on the buck:
/// nothing named, a part or pad the board doesn't have, a class with no
/// nets, and the rule's `stub_max` too short for
/// any site (`fanout_none`, every pad under `left` with `site_none`);
/// `direction=any` takes the finder's sites, never the pattern's.
#[test]
fn board_fanout_refuses_typed_and_keeps_its_rule() {
    let p = Pair::buck_board();
    let id = buck_board::BOARD;
    p.fails(&["board", "fanout", id], "invalid_param", 1);
    p.fails(&["board", "fanout", id, "U9"], "not_found", 1);
    let e = p.fails(
        &["board", "fanout", id, "C4", "--via-in-pad", "C4/9"],
        "not_found",
        1,
    );
    assert_eq!(e["details"]["param"], "via_in_pad", "{e}");
    p.fails(
        &["board", "fanout", id, "C4", "--class", "nothing"],
        "invalid_param",
        1,
    );
    p.ok(&["board", "unroute", id, "C4"]);
    // 16.D's via in C4/1's pad (the buck's smd_to_plane repair) would
    // leave C4/1 no fanout to need; the unroute leaves it, so delete it.
    p.ok(&["board", "via", "delete", id, "c4padvia"]);
    p.ok(&["board", "rules", "set", id, "fanout.stub_max=0.1mm"]);
    let e = p.fails(&["board", "fanout", id, "C4"], "fanout_none", 1);
    assert_eq!(e["details"]["left"][0]["pad"], "C4/1", "{e}");
    assert_eq!(e["details"]["left"][0]["code"], "site_none", "{e}");
    p.ok(&["board", "rules", "unset", id, "fanout.stub_max"]);
    p.ok(&["board", "rules", "set", id, "fanout.direction=any"]);
    let v = p.ok(&["--dry-run", "board", "fanout", id, "C4"]);
    assert!(v.get("arrays").is_none(), "{v}");
    assert!(
        v["fanned"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["site"] == "finder"),
        "{v}"
    );
    let shown = p.ok(&["board", "rules", "show", id]);
    assert_eq!(
        shown["rules"]["board"]["fanout"],
        json!({"direction": "any"}),
        "{shown}"
    );
}

/// `board fanout` with its pad's own pour split in two (ryueda 17.C's
/// second review): a GND pour on the top around U3/19, solid to the pad,
/// first whole: its stub and via land on the pad's own island and the
/// pattern's site is taken. Then a cutout splits the pour between the
/// pad and that site (islands kept): the site's stub and via would join
/// the far island to the pad, a connection never asked for, so the site
/// is refused, by island and not by pour.
#[test]
fn board_fanout_never_joins_its_pours_other_island() {
    let p = Pair::fixture("rp2040-placed");
    let id = rp2040_board::BOARD;
    p.ok(&[
        "board",
        "pour",
        "add",
        id,
        "--net",
        "rail:gnd",
        "--layer",
        "top",
        "--rect",
        "26,8.5,30,11.5",
        "--connect",
        "solid",
        "--islands",
        "keep",
        "--clearance",
        "0.1mm",
        "--id",
        "split",
    ]);
    let u19 = |v: &Value| {
        v["fanned"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["pad"] == "U3/19")
            .cloned()
    };
    // Whole: the pour is the pad's own island, so its site is free.
    let v = p.ok(&["--dry-run", "board", "fanout", id, "U3"]);
    let f = u19(&v).unwrap_or_else(|| panic!("{v}"));
    assert_eq!(f["site"], "pattern", "{v}");
    assert_eq!(f["via"]["at"], json!([27_788_000, 10_000_000]), "{f}");
    // Split by a cutout between the pad and that site.
    // `board pour edit` takes no cutouts: the pour's file is given one,
    // a strip 0.04 mm wide across the pour, outside the session.
    let rel = format!("board/boards/{id}/pours/split.json");
    let mut pour: Value =
        serde_json::from_str(&fs::read_to_string(p.direct.join(&rel)).unwrap()).unwrap();
    let pt = |x: i64, y: i64| json!([x, y]);
    let line = |x: i64, y: i64| json!({"type": "line", "to": [x, y]});
    pour["cutouts"] = json!([{
        "start": pt(27_620_000, 8_000_000),
        "edges": [
            line(27_660_000, 8_000_000),
            line(27_660_000, 12_000_000),
            line(27_620_000, 12_000_000),
            line(27_620_000, 8_000_000),
        ],
    }]);
    p.write(&rel, &serde_json::to_string_pretty(&pour).unwrap());
    let v = p.ok(&["--dry-run", "board", "fanout", id, "U3"]);
    match u19(&v) {
        Some(f) => assert_ne!(
            f["site"], "pattern",
            "the fanout joined the pour's islands: {v}"
        ),
        None => {
            let l = v["left"]
                .as_array()
                .unwrap()
                .iter()
                .find(|l| l["pad"] == "U3/19")
                .unwrap_or_else(|| panic!("{v}"));
            assert_eq!(l["joins"], format!("{id}:pour/split"), "{v}");
        }
    }
}

/// The KiCad demo with R3 moved to 0.45 mm under the board's top edge:
/// its pads break the edge clearance in the source itself (ryueda 22.C,
/// #1552).
fn with_kicad_carried() -> Pair {
    let p = with_kicad_demo();
    let pcb = fs::read_to_string(p.direct.join("src/ryu_demo.kicad_pcb")).unwrap();
    let moved = pcb.replacen(
        r#"(uuid "090863d6-de4b-54c9-bea5-29d12207ce3d") (at 133 110 0)"#,
        r#"(uuid "090863d6-de4b-54c9-bea5-29d12207ce3d") (at 133 100.45 0)"#,
        1,
    );
    assert_ne!(moved, pcb, "R3's place in the demo board moved");
    p.write("src/ryu_demo.kicad_pcb", &moved);
    p
}

/// An import's record, read from the direct project.
fn record_of(p: &Pair, name: &str) -> Value {
    serde_json::from_str(
        &fs::read_to_string(p.direct.join(format!("board/imports/{name}.json"))).unwrap(),
    )
    .unwrap()
}

/// #1552: an import records the DRC findings its source's board carries
/// (ryueda 22.C): format 3, sorted by ID, each its code, references and
/// measurement; a clean board's record says so with an empty list.
#[test]
fn an_import_records_the_findings_its_source_carried() {
    let p = with_kicad_carried();
    let a = p.ok(&["import", "design", "../src/ryu_demo.kicad_pro"]);
    let name = a["name"].as_str().unwrap().to_owned();
    let rec = record_of(&p, &name);
    assert_eq!(rec["format"], 3, "{rec}");
    let f = rec["findings"].as_array().unwrap();
    assert!(
        f.iter()
            .any(|x| x["code"] == "drc_edge_clearance" && x["measured"].is_i64()),
        "{rec}"
    );
    let ids: Vec<&str> = f.iter().map(|x| x["id"].as_str().unwrap()).collect();
    let mut sorted = ids.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(ids, sorted, "sorted, each once");
    // An unchanged update writes nothing, the record included.
    assert_eq!(p.ok(&["import", "update", &name])["changed"], json!([]));
    // The demo as drawn: 16.B's silk warnings, two designators on tented
    // vias and TP1's own art by its pad, and 16.D's one-layer blind via.
    let q = with_kicad_demo();
    let a = q.ok(&["import", "design", "../src/ryu_demo.kicad_pro"]);
    let rec = record_of(&q, a["name"].as_str().unwrap());
    assert_eq!(demo_carried(&rec), DEMO_CARRIED, "{rec}");
}

/// The KiCad demo with 16.B's three silk warnings drawn out of it at the
/// source: R12's and TP1's designators hidden, TP1's own silk line gone;
/// and 16.D's antenna: the blind via on N_R12_1, which joins only top
/// where its two segments meet anyway, gone.
fn with_kicad_demo_clean() -> Pair {
    let p = with_kicad_demo();
    let path = "src/ryu_demo.kicad_pcb";
    let mut pcb = fs::read_to_string(p.direct.join(path)).unwrap();
    for r in ["R12", "TP1"] {
        let at = pcb
            .find(&format!("(property \"Reference\" \"{r}\""))
            .unwrap_or_else(|| panic!("{r}"));
        let end = at + pcb[at..].find("(thickness 0.15)))").unwrap() + "(thickness 0.15))".len();
        pcb.insert_str(end, " (hide yes)");
    }
    let line = "(fp_line (start -0.15 -0.38) (end 0.15 -0.38) (stroke (width 0.12) (type solid)) (layer \"F.SilkS\") (uuid \"9db3eacd-90cf-5bb6-8728-5d123b6b8a91\"))";
    assert_eq!(pcb.matches(line).count(), 1, "TP1's silk line");
    pcb = pcb.replace(line, "");
    let via = "\t(via blind (at 137.5 112.5) (size 0.6) (drill 0.3) (layers \"F.Cu\" \"In2.Cu\") (net 10) (uuid \"c44d1927-c2a2-50bc-ac08-b24579d40057\"))\n";
    assert_eq!(pcb.matches(via).count(), 1, "N_R12_1's blind via");
    pcb = pcb.replace(via, "");
    p.write(path, &pcb);
    p
}

/// A board of a clean source records an empty list, and `import check`
/// carries nothing and finds nothing new (the coverage the demo gave
/// before 16.B found its silk).
#[test]
fn a_clean_sources_import_carries_nothing() {
    let p = with_kicad_demo_clean();
    let a = p.ok(&["import", "design", "../src/ryu_demo.kicad_pro"]);
    let name = a["name"].as_str().unwrap().to_owned();
    let rec = record_of(&p, &name);
    assert_eq!(rec["findings"], json!([]), "{rec}");
    let c = report_of(&p, &["import", "check", &name]);
    assert_eq!(c["findings"]["carried"], json!([]), "{c}");
    assert_eq!(c["findings"]["new"], json!([]), "{c}");
}

/// What the KiCad demo as drawn carries since 16.B: silk warnings, and
/// since 16.D its one-layer blind via.
const DEMO_CARRIED: [(&str, &str); 4] = [
    // 16.D: the demo's blind via on N_R12_1 (top to in2) joins its net
    // only on top, a stub through the board (copper_antenna).
    ("copper_antenna", "via/dminrcmquo"),
    ("silk_over_pad", "TP1"),
    ("silk_over_via", "R12"),
    ("silk_over_via", "TP1"),
];

/// An import record's findings, each its code and the designator its
/// refs name first, sorted.
fn demo_carried(rec: &Value) -> Vec<(&str, &str)> {
    let mut v: Vec<(&str, &str)> = rec["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            let r = f["refs"][0].as_str().unwrap();
            (
                f["code"].as_str().unwrap(),
                r.split_once(':').map_or(r, |x| x.1),
            )
        })
        .collect();
    v.sort();
    v
}

/// A command's report: its result, or the report a `check_failed` carries.
fn report_of(p: &Pair, args: &[&str]) -> Value {
    let (code, v) = p.both_in("board", args);
    match code {
        0 => v["result"].clone(),
        _ => {
            assert_eq!(v["error"]["code"], "check_failed", "{args:?}: {v}");
            v["error"]["details"]["report"].clone()
        }
    }
}

/// The project's one board's ID.
fn only_board(p: &Pair) -> String {
    let l = p.ok(&["board", "list"]);
    let boards = l["boards"].as_array().unwrap();
    assert_eq!(boards.len(), 1, "{l}");
    boards[0]["id"].as_str().unwrap().to_owned()
}

/// #1552: `board drc`, `check` and the review brief say which findings
/// the source carried (`from_source`), and `board drc` counts them by
/// import (ryueda 22.C).
#[test]
fn board_drc_says_which_findings_the_source_carried() {
    let p = with_kicad_carried();
    let a = p.ok(&["import", "design", "../src/ryu_demo.kicad_pro"]);
    let name = a["name"].as_str().unwrap().to_owned();
    let board = only_board(&p);
    let report = report_of(&p, &["board", "drc", &board]);
    let edge = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["code"] == "drc_edge_clearance")
        .unwrap_or_else(|| panic!("{report}"));
    assert_eq!(edge["from_source"], true, "{edge}");
    assert!(
        report["from_source"][&name]["count"].as_u64().unwrap() >= 1,
        "{report}"
    );
    assert_eq!(report["from_source"][&name]["cleared"], 0, "{report}");
    let check = report_of(&p, &["check"]);
    assert!(
        check.to_string().contains("\"from_source\":true"),
        "{check}"
    );
    let brief = p.ok(&["review", "brief", "--board", &board]);
    assert!(
        brief["board"]["drc"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["from_source"] == true),
        "{brief}"
    );
    // The demo as drawn carries only warnings, 16.B's silk and 16.D's
    // blind via: counted, never errors.
    let q = with_kicad_demo();
    let a = q.ok(&["import", "design", "../src/ryu_demo.kicad_pro"]);
    let demo = a["name"].as_str().unwrap().to_owned();
    let drawn = report_of(&q, &["board", "drc", &only_board(&q)]);
    assert_eq!(drawn["errors"], 0, "{drawn}");
    assert_eq!(drawn["from_source"][&demo]["count"], 4, "{drawn}");
    // A board of no import: no field at all.
    let l = q.ok(&["board", "list"]);
    let design = l["boards"][0]["design"]
        .as_str()
        .unwrap_or_else(|| panic!("{l}"));
    q.ok(&[
        "board", "create", "Blank", "--design", design, "--rect", "20,20", "--id", "blank",
    ]);
    let blank = report_of(&q, &["board", "drc", "blank"]);
    assert!(blank.get("from_source").is_none(), "{blank}");
}

/// #1552: `import check` says the findings the source carried that the
/// board still has, those cleared, and those new since the import
/// (ryueda 22.C); `ok` judges only the netlist and the copper, as before.
#[test]
fn import_check_says_what_the_source_carried_and_what_is_new() {
    let p = with_kicad_carried();
    let a = p.ok(&["import", "design", "../src/ryu_demo.kicad_pro"]);
    let name = a["name"].as_str().unwrap().to_owned();
    let c = report_of(&p, &["import", "check", &name]);
    let carried = c["findings"]["carried"].as_array().unwrap().len();
    assert!(carried >= 1, "{c}");
    assert_eq!(c["findings"]["cleared"], json!([]), "{c}");
    assert_eq!(c["findings"]["new"], json!([]), "{c}");
    // R3 moved back where the demo draws it (KiCad's 133, 110; y up
    // here): its edge, silk and open findings are cleared.
    let board = only_board(&p);
    p.ok(&["board", "place", &board, "R3", "--at", "133,-110"]);
    let c = report_of(&p, &["import", "check", &name]);
    assert!(
        !c["findings"]["cleared"].as_array().unwrap().is_empty(),
        "{c}"
    );
    // The demo as drawn: its record's silk warnings carried, nothing new.
    let q = with_kicad_demo();
    let a = q.ok(&["import", "design", "../src/ryu_demo.kicad_pro"]);
    let name = a["name"].as_str().unwrap();
    let c = report_of(&q, &["import", "check", name]);
    let rec = record_of(&q, name);
    let ids: Vec<&Value> = rec["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| &f["id"])
        .collect();
    assert_eq!(c["findings"]["carried"], json!(ids), "{c}");
    assert_eq!(c["findings"]["new"], json!([]), "{c}");
}

/// #1552, question 1928: `board waive --from-import` waives what the
/// source carried, each limited by its recorded measurement and its
/// reason naming the record; again it waives nothing more and says so;
/// it is undone as any write; a finding beside --from-import is refused
/// (ryueda 22.C).
#[test]
fn the_sources_carried_findings_are_waived_from_the_import() {
    let p = with_kicad_carried();
    let a = p.ok(&["import", "design", "../src/ryu_demo.kicad_pro"]);
    let name = a["name"].as_str().unwrap().to_owned();
    let board = only_board(&p);
    let before = report_of(&p, &["board", "drc", &board]);
    // A dry run first writes nothing (ryueda 15.A).
    let files = ryueda_files(&p.direct.join("board"));
    let d = p.ok(&[
        "board",
        "waive",
        &board,
        "--from-import",
        &name,
        "--dry-run",
    ]);
    assert_eq!(d["dry_run"], json!(true), "{d}");
    assert_eq!(ryueda_files(&p.direct.join("board")), files);
    let w = p.ok(&["board", "waive", &board, "--from-import", &name]);
    assert!(!w["waived"].as_array().unwrap().is_empty(), "{w}");
    let drc = report_of(&p, &["board", "drc", &board]);
    let edge = drc["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["code"] == "drc_edge_clearance")
        .unwrap();
    assert_eq!(
        edge["waived"]["reason"],
        format!("carried from ../src/ryu_demo.kicad_pro (imports/{name}.json)"),
        "{edge}"
    );
    assert_eq!(
        edge["waived"]["limit"], edge["details"]["distance_nm"],
        "{edge}"
    );
    // Only codes asked for, and again nothing more: said, not refused.
    let again = p.ok(&[
        "board",
        "waive",
        &board,
        "--from-import",
        &name,
        "--code",
        "drc_edge_clearance",
    ]);
    assert_eq!(again["waived"], json!([]), "{again}");
    assert_eq!(again["skipped"][0]["reason"], "waived", "{again}");
    // A finding and --from-import together: a usage error.
    let (code, _) = p.both_in(
        "board",
        &[
            "board",
            "waive",
            &board,
            "abcdef0123456789",
            "--from-import",
            &name,
        ],
    );
    assert_eq!(code, 2);
    // An import that isn't there: not_found.
    p.fails(
        &["board", "waive", &board, "--from-import", "nope"],
        "not_found",
        1,
    );
    // Undone with the activity log, as every write (the daemon's).
    let (code, v) = p.run_in(&p.daemon, "board", &["undo"]);
    assert_eq!(code, 0, "{v}");
    let (_, drc) = p.run_in(&p.daemon, "board", &["board", "drc", &board]);
    assert_eq!(
        drc["error"]["details"]["report"]["errors"], before["errors"],
        "{drc}"
    );
}

/// `ryueda` alone, with the test's own settings, in `dir`.
fn bare(dir: &Path, args: &[&str]) -> std::process::Output {
    Command::cargo_bin("ryueda")
        .unwrap()
        .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
        .env("RYUEDA_RUNTIME_DIR", dir.join("run"))
        .env("RYUEDA_CONFIG_DIR", dir.join("config"))
        .env_remove("CLAUDE_CONFIG_DIR")
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap()
}

/// ryueda 15.F: `docs` prints the guides as Markdown, with no project.
#[test]
fn docs_print_the_skills_as_markdown() {
    let dir = tempfile::tempdir().unwrap();
    let index = bare(dir.path(), &["docs"]);
    assert!(index.status.success());
    let text = String::from_utf8(index.stdout).unwrap();
    assert!(text.starts_with("# ryueda guides"), "{text}");
    for want in [
        "ryueda-start",
        "ryueda skills install",
        "ryueda docs <topic>",
    ] {
        assert!(text.contains(want), "{want}: {text}");
    }
    for name in ["ryueda-start", "start"] {
        let out = bare(dir.path(), &["docs", name]);
        assert!(out.status.success());
        let md = String::from_utf8(out.stdout).unwrap();
        assert!(md.starts_with("---\nname: ryueda-start"), "{md}");
    }
    let (code, v) = parse(bare(dir.path(), &["docs", "no-such-topic"]), dir.path());
    assert_eq!((code, &v["error"]["code"]), (1, &json!("not_found")), "{v}");
    assert!(
        v["error"]["details"]["known"]
            .as_array()
            .unwrap()
            .contains(&json!("ryueda-start")),
        "{v}"
    );
}

/// ryueda 15.F: skills install writes the stamped skills and their
/// markers; list says what is installed; a foreign folder is left alone.
#[test]
fn skills_install_and_list() {
    let dir = tempfile::tempdir().unwrap();
    let to = dir.path().join("skills");
    fs::create_dir_all(to.join("ryueda-review")).unwrap();
    fs::write(to.join("ryueda-review/SKILL.md"), "mine").unwrap();
    let (code, v) = parse(
        bare(dir.path(), &["skills", "install", "--dir", "skills"]),
        dir.path(),
    );
    assert_eq!(code, 0, "{v}");
    assert!(
        v["result"]["installed"]
            .as_array()
            .unwrap()
            .contains(&json!("ryueda-start")),
        "{v}"
    );
    assert_eq!(v["result"]["skipped"][0][0], "ryueda-review", "{v}");
    assert!(
        v["warnings"][0].as_str().unwrap().contains("ryueda-review"),
        "{v}"
    );
    assert_eq!(
        fs::read_to_string(to.join("ryueda-review/SKILL.md")).unwrap(),
        "mine"
    );
    let md = fs::read_to_string(to.join("ryueda-start/SKILL.md")).unwrap();
    assert!(md.contains("ryueda-version:"), "{md}");
    assert!(to.join("ryueda-start/.ryueda-skill").is_file());
    let (code, v) = parse(
        bare(dir.path(), &["skills", "list", "--dir", "skills"]),
        dir.path(),
    );
    assert_eq!(code, 0, "{v}");
    let state = |name: &str| {
        v["result"]["skills"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["name"] == name)
            .map(|s| s["state"].clone())
    };
    assert_eq!(state("ryueda-start"), Some(json!("installed")), "{v}");
    assert_eq!(state("ryueda-review"), Some(json!("foreign")), "{v}");
}

/// ryueda 15.F: init writes AGENTS.md (and CLAUDE.md naming it) when
/// absent, keeps them when present, and --no-agents-md writes neither.
#[test]
fn init_writes_agents_md_when_absent() {
    for (args, written) in [
        (vec!["init"], true),
        (vec!["init", "--no-agents-md"], false),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let (code, v) = parse(bare(dir.path(), &args), dir.path());
        assert_eq!(code, 0, "{v}");
        assert_eq!(dir.path().join("AGENTS.md").is_file(), written, "{args:?}");
        assert_eq!(dir.path().join("CLAUDE.md").is_file(), written, "{args:?}");
        if written {
            let text = fs::read_to_string(dir.path().join("AGENTS.md")).unwrap();
            assert!(
                text.contains("ryueda docs") && !text.contains("{{"),
                "{text}"
            );
            assert_eq!(
                fs::read_to_string(dir.path().join("CLAUDE.md")).unwrap(),
                "@AGENTS.md\n"
            );
            assert_eq!(v["result"]["agents_md"], "written");
        } else {
            assert_eq!(v["result"]["agents_md"], "skipped");
        }
    }
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("AGENTS.md"), "ours").unwrap();
    let (_, v) = parse(bare(dir.path(), &["init"]), dir.path());
    assert_eq!(v["result"]["agents_md"], "kept");
    assert_eq!(
        fs::read_to_string(dir.path().join("AGENTS.md")).unwrap(),
        "ours"
    );
    assert!(!dir.path().join("CLAUDE.md").exists());
}

/// Writes whose point is the judgement skip the guard (Q1920): a scoped
/// rule raising a clearance over copper already there, and a severity
/// making a warning an error, are written, with what they find in their
/// answer's DRC delta (ryueda 16.A's review).
#[test]
fn rule_writes_that_find_errors_are_kept() {
    let p = Pair::breakout();
    for args in breakout_board::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let id = breakout_board::BOARD;
    let added = |v: &Value| -> Vec<String> {
        let mut out = Vec::new();
        for d in [&v["drc"], &v["checks"]["boards"][0]["drc"]] {
            for f in d["added"].as_array().into_iter().flatten() {
                out.push(f["code"].as_str().unwrap_or("").to_owned());
            }
        }
        out
    };
    let v = p.ok(&[
        "board",
        "rules",
        "add",
        id,
        "wide",
        "--scope",
        r#"{"everything":true}"#,
        "--priority",
        "1",
        "clearance=3mm",
    ]);
    assert!(added(&v).iter().any(|c| c == "drc_clearance"), "{v}");
    p.ok(&["board", "rules", "remove", id, "wide"]);
    // A warning the board has, made an error.
    let drc = p.run_in(&p.direct, "board", &["board", "drc", id]).1;
    let report = if drc["ok"] == true {
        drc["result"].clone()
    } else {
        drc["error"]["details"]["report"].clone()
    };
    let warning = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["severity"] == "warning")
        .map(|f| f["code"].as_str().unwrap().to_owned())
        .expect("a warning on the breakout");
    let v = p.ok(&[
        "board",
        "rules",
        "severity",
        id,
        &format!("{warning}=error"),
    ]);
    assert_eq!(v["file"]["severity"][&warning], "error", "{v}");
    let e = p.run_in(&p.direct, "board", &["board", "drc", id]).1;
    let report = if e["ok"] == true {
        e["result"].clone()
    } else {
        e["error"]["details"]["report"].clone()
    };
    assert!(
        report["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["code"] == warning.as_str() && f["severity"] == "error"),
        "{report}"
    );
}

/// The codes a write's DRC delta added, from its `checks.boards[0].drc`
/// (ryueda 15.A).
fn added_codes(v: &Value) -> Vec<String> {
    v["checks"]["boards"][0]["drc"]["added"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|f| f["code"].as_str().unwrap_or("").to_owned())
        .collect()
}

/// The buck's stackup as a table (ryueda 19.D), alike in process and
/// through the daemon:
/// - jlc-4l's own build, matched to its published template;
/// - a proposed stackup with a plane layer and declared spans, answered
///   with its warnings and written nowhere;
/// - the proposal written, in board format 6;
/// - the template set on the board by ID, and an ID jlc-4l doesn't offer
///   refused.
///
/// Then the Rules tile's reads: the preset's floors and each class's
/// members.
#[test]
fn the_bucks_stackup_as_a_table() {
    let p = Pair::buck_board();
    let st = p.ok(&["preset", "stackups", "jlc-4l"]);
    assert_eq!(st["stackups"][0]["id"], json!("jlc04161h-7628"), "{st:#}");
    assert_eq!(
        p.ok(&["preset", "stackups", "jlc-2l"])["stackups"],
        json!([])
    );
    let id = buck_board::BOARD;
    let rev = p.ok(&["info"])["revision"].clone();
    let t = p.ok(&["board", "stackup", id]);
    assert_eq!(
        (&t["copper"], &t["own"]),
        (&json!(4), &json!(false)),
        "{t:#}"
    );
    assert_eq!(t["template"], json!("jlc04161h-7628"));
    assert_eq!(t["layers"][0]["weight_oz"], json!("1.01"));
    assert_eq!(t["layers"][0]["role"], json!("signal"));
    assert_eq!(t["spans"], json!({"declared": false, "through_only": true}));
    assert_eq!(t["warnings"], json!([]));
    let proposed = r#"{"layers":[{"kind":"copper","thickness_nm":"35um"},{"kind":"dielectric","thickness_nm":"0.2104mm","er_ppm":4400000,"form":"prepreg"},{"kind":"copper","thickness_nm":"15.2um","role":"plane","nets":["GND"]},{"kind":"dielectric","thickness_nm":"1.065mm","er_ppm":4600000,"form":"core"},{"kind":"copper","thickness_nm":"15.2um"},{"kind":"dielectric","thickness_nm":"0.2104mm","er_ppm":4400000,"form":"prepreg"},{"kind":"copper","thickness_nm":"35um"}],"spans":[{"id":"th","from":"top","to":"bottom","kind":"through"}],"finish":"enig","mask_colour":"black","thickness_tolerance_ppm":100000}"#;
    let q = p.ok(&["board", "stackup", id, "--stackup", proposed]);
    assert_eq!(q["proposed"], json!(true));
    assert_eq!(q["layers"][2]["role"], json!("plane"));
    let codes: Vec<&str> = q["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w["code"].as_str().unwrap())
        .collect();
    assert_eq!(codes, ["stackup_plane_empty"], "{:#}", q["warnings"]);
    assert_eq!(
        p.ok(&["info"])["revision"],
        rev,
        "a proposal writes nothing"
    );
    let e = p.ok(&["board", "edit", id, "--stackup", proposed]);
    assert_eq!(added_codes(&e), ["stackup_plane_empty"], "{e:#}");
    let file: Value = serde_json::from_str(
        &fs::read_to_string(p.direct.join(format!("board/boards/{id}/board.json"))).unwrap(),
    )
    .unwrap();
    assert_eq!(file["format"], json!(6));
    let back = p.ok(&["board", "stackup", id]);
    assert_eq!(
        (&back["finish"], &back["spans"]["declared"]),
        (&json!("enig"), &json!(true))
    );
    let bad = p.fails(
        &["board", "edit", id, "--stackup", "template:nope"],
        "invalid_param",
        1,
    );
    assert_eq!(
        bad["details"]["templates"],
        json!(["jlc04161h-7628", "jlc04161h-2116"]),
        "{bad:#}"
    );
    // A build taken keeps what is the board's across its layers (the
    // proposal's ENIG, black mask and 10 % tolerance), its preview and its
    // write alike; its layers are the build's, so In1 is signal again
    // (#1752's e2e).
    let previewed = p.ok(&[
        "board",
        "stackup",
        id,
        "--stackup",
        "template:jlc04161h-7628",
    ]);
    p.ok(&["board", "edit", id, "--stackup", "template:jlc04161h-7628"]);
    let taken = p.ok(&["board", "stackup", id]);
    assert_eq!(taken["template"], json!("jlc04161h-7628"));
    for t in [&previewed, &taken] {
        assert_eq!(
            (
                &t["finish"],
                &t["mask_colour"],
                &t["thickness_tolerance_ppm"],
                &t["layers"][2]["role"]
            ),
            (
                &json!("enig"),
                &json!("black"),
                &json!(100000),
                &json!("signal")
            ),
            "{t:#}"
        );
    }
    assert_eq!(taken["spans"]["declared"], json!(true), "{taken:#}");
    // Loss data (12.D) is answered, so the window's Apply can keep it.
    let lossy = proposed
        .replacen(
            r#""er_ppm":4400000,"form":"prepreg""#,
            r#""er_ppm":4400000,"loss_ppm":20000,"er_at_hz":1000000000,"form":"prepreg""#,
            1,
        )
        .replacen(
            r#""finish":"enig""#,
            r#""roughness_nm":500,"finish":"enig""#,
            1,
        );
    p.ok(&["board", "edit", id, "--stackup", &lossy]);
    let l = p.ok(&["board", "stackup", id]);
    assert_eq!(
        (&l["roughness_nm"], &l["layers"][1]["er_at_hz"]),
        (&json!(500), &json!(1_000_000_000)),
        "{l:#}"
    );
    // The Rules tile's reads.
    let r = p.ok(&["board", "rules", "show", id]);
    assert_eq!(
        r["floors"]["clearance_nm"],
        json!(90_000),
        "{:#}",
        r["floors"]
    );
    let c = p.ok(&["class", "list", "--members"]);
    assert_eq!(
        c["classes"][0]["members"],
        json!(["buck/ph", "rail/gnd", "rail/v3v3", "rail/v5v"]),
        "{c:#}"
    );
    assert!(
        p.ok(&["class", "list"])["classes"][0]
            .get("members")
            .is_none()
    );
}

/// The RP2040's stackup answers its 90 Ω pairs' solve on each signal
/// layer, and a plane In1 drops that layer from them (ryueda 19.D). The
/// board's script takes about 400 s in a debug build, past nextest's 300.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test cli the_rp2040s_stackup"
)]
fn the_rp2040s_stackup_solves_its_pairs() {
    let p = Pair::rp2040();
    for args in rp2040_board::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let id = rp2040_board::BOARD;
    let t = p.ok(&["board", "stackup", id]);
    let pairs: Vec<&Value> = t["impedance"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|z| z["pair"] == true)
        .collect();
    assert_eq!(pairs.len(), 1, "{:#}", t["impedance"]);
    assert_eq!(pairs[0]["target_mohm"], json!(90_000));
    let layers: Vec<&str> = pairs[0]["layers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["layer"].as_str().unwrap())
        .collect();
    assert_eq!(layers, ["top", "in1", "in2", "bottom"]);
    let mut s = json!({"layers": t["layers"]});
    for l in s["layers"].as_array_mut().unwrap() {
        l.as_object_mut()
            .unwrap()
            .retain(|k, _| !["layer", "weight_oz", "role", "nets"].contains(&k.as_str()));
    }
    s["layers"][2]["role"] = json!("plane");
    s["layers"][2]["nets"] = json!(["rail:gnd"]);
    let q = p.ok(&["board", "stackup", id, "--stackup", &s.to_string()]);
    let pair = q["impedance"]
        .as_array()
        .unwrap()
        .iter()
        .find(|z| z["pair"] == true)
        .unwrap();
    let layers: Vec<&str> = pair["layers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["layer"].as_str().unwrap())
        .collect();
    assert_eq!(layers, ["top", "in2", "bottom"]);
}

/// #1358: #1357's fuzz input, 2,028 holes of 3.5 mm on a 0.2 mm pitch
/// (about a million overlapping pairs, past 2 GB once), through `board
/// drc`: one finding naming every hole, and a bounded report.
#[test]
fn thousands_of_overlapping_holes_are_one_drc_finding() {
    let p = Pair::breakout();
    p.ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "40,30", "--id", "main",
    ]);
    let ops: Vec<Value> = (0..2_028_i64)
        .map(|i| {
            json!({
                "at": [5_000_000 + (i % 52) * 200_000, 5_000_000 + (i / 52) * 200_000],
                "drill": "3.5",
                "id": format!("h{i}"),
            })
        })
        .collect();
    p.write("board/holes.json", &json!(ops).to_string());
    p.ok(&[
        "board",
        "hole",
        "add",
        "main",
        "--ops",
        "@holes.json",
        "--allow-errors",
    ]);
    let e = p.fails(&["board", "drc", "main"], "check_failed", 1);
    let r = &e["details"]["report"];
    assert_eq!(r["counts"]["drc_hole_spacing"], 1, "{}", r["counts"]);
    let f = r["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["code"] == "drc_hole_spacing")
        .unwrap();
    assert_eq!(f["refs"].as_array().unwrap().len(), 2_028);
    assert_eq!(f["details"]["overlapping"], 2_028);
    assert!(r.get("truncated").is_none(), "{}", r["truncated"]);
    // The answer is the hole list and little else, not a million pairs.
    let size = e.to_string().len();
    assert!(size < 200_000, "{size} bytes");
}

/// #1383: a plated hole of no part: its ring on every layer, its net,
/// its drill in the plated file, refused without a ring.
#[test]
fn a_plated_hole_has_a_ring_a_net_and_a_plated_drill() {
    let p = Pair::breakout();
    p.ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
    ]);
    p.ok(&["board", "place", "main", "R1", "--at", "10,10"]);
    let pads = p.ok(&["board", "show", "main", "--pads"])["pads"].clone();
    let net = pads
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["reference"] == "main:R1/2")
        .unwrap()["net"]
        .as_str()
        .unwrap()
        .to_owned();
    let h = p.ok(&[
        "board",
        "hole",
        "add",
        "main",
        "--at",
        "25,15",
        "--drill",
        "3.2",
        "--plated",
        "--pad",
        "6",
        "--net",
        &net,
        "--id",
        "m1",
        "--allow-errors",
    ]);
    let hole = &h["holes"][0]["hole"];
    assert_eq!(hole["plated"], true);
    assert_eq!(hole["pad_nm"], 6_000_000);
    assert_eq!(hole["net"], json!(net));
    assert_eq!(hole["format"], 3);
    p.ok(&[
        "board", "hole", "add", "main", "--at", "5,15", "--drill", "3.2", "--plated", "--pad", "6",
        "--id", "m2",
    ]);
    for (ops, param) in [
        (r#"[{"at":["5","5"],"drill":"3.2","plated":true}]"#, "pad"),
        (
            r#"[{"at":["5","5"],"drill":"3.2","plated":true,"pad":"3"}]"#,
            "pad",
        ),
        (r#"[{"at":["5","5"],"drill":"3.2","pad":"6"}]"#, "pad"),
    ] {
        let e = p.fails(
            &["board", "hole", "add", "main", "--ops", ops],
            "invalid_param",
            1,
        );
        assert_eq!(e["details"]["param"], param, "{e}");
    }
    // The rings are pads of no part, on every layer.
    let pads = p.ok(&["board", "show", "main", "--pads"])["pads"].clone();
    let ring = pads
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["reference"] == "main:hole/m1")
        .unwrap_or_else(|| panic!("{pads}"));
    assert_eq!(ring["net"], json!(net));
    // m1 is the net's, unrouted to R1/2: an open naming it; m2, of no
    // net, alone, is nothing.
    let e = p.fails(&["board", "drc", "main"], "check_failed", 1);
    let findings = e["details"]["report"]["findings"]
        .as_array()
        .unwrap()
        .clone();
    assert!(
        findings
            .iter()
            .any(|f| f["code"] == "net_open" && f.to_string().contains("main:hole/m1")),
        "{findings:?}"
    );
    assert!(
        !findings
            .iter()
            .any(|f| f.to_string().contains("main:hole/m2")),
        "{findings:?}"
    );
    p.ok(&["board", "export", "main", "--out", "fab", "--allow-errors"]);
    for top in [&p.direct, &p.daemon] {
        let pth = fs::read_to_string(top.join("board/fab/main-pth.drl")).unwrap();
        assert!(pth.contains("Plated,PTH,MechanicalDrill"), "{pth}");
        let npth = fs::read_to_string(top.join("board/fab/main-npth.drl")).unwrap_or_default();
        assert!(!npth.contains("MechanicalDrill"), "{npth}");
        let gtl = fs::read_to_string(top.join("board/fab/main-copper-top.gtl")).unwrap();
        assert!(gtl.contains("WasherPad"), "{gtl}");
    }
    // IPC-2581 (main's, forwarded): the ring is copper on its net on
    // every layer, and the hole is in the plated drill layer.
    p.ok(&[
        "board",
        "export",
        "main",
        "--out",
        "ipc",
        "--format",
        "ipc2581",
        "--allow-errors",
        // An uncommitted board's file time is now: fixed, so the
        // in-process and daemon answers can't straddle a second (#1995).
        "--time-stamp",
        "2026-12-23T00:00:00Z",
    ]);
    for top in [&p.direct, &p.daemon] {
        let xml = fs::read_to_string(top.join("board/ipc/main.ipc2581.xml")).unwrap();
        let back = ryu_ipc2581::read::read(&xml).unwrap();
        let (layer, holes) = back
            .holes
            .iter()
            .find(|(_, hs)| hs.iter().any(|h| h.0 == [25_000_000, 15_000_000]))
            .unwrap_or_else(|| panic!("{:?}", back.holes));
        assert_eq!(layer, "drill.pth", "{:?}", back.holes);
        assert!(holes.iter().any(|h| h.1 == 3_200_000), "{holes:?}");
        for l in &back.layers {
            if !l.starts_with("copper") && !["top", "bottom"].contains(&l.as_str()) {
                continue;
            }
            assert!(
                back.features
                    .get(l)
                    .is_some_and(|sets| sets.iter().any(|x| x.0.as_deref() == Some(net.as_str()))),
                "{l}: {:?}",
                back.features.get(l)
            );
        }
    }
}

/// ryueda 16.C: the breakout with its bottom layer split under the top
/// tracks round U2: two ground pours either side of x = 5.5 mm, each
/// joined to the ground bus below them.
fn split_breakout() -> Pair {
    let p = Pair::breakout();
    for args in breakout_board::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let id = breakout_board::BOARD;
    // Two nets under the tracks: a split is a change of net (review of
    // 16.C), so `b` is sda's, not gnd's (vin's or v3v3's would be
    // stitched by C2 or C3, within 2 mm).
    for (pour, net, rect) in [
        ("a", "rail:gnd", "4.4,0.3,5.3,2.6"),
        ("b", "sda", "5.7,0.3,9.5,2.6"),
    ] {
        p.ok(&[
            "board",
            "pour",
            "add",
            id,
            "--net",
            net,
            "--layer",
            "bottom",
            "--rect",
            rect,
            "--id",
            pour,
            // sda has no pad under `b`: kept, not removed as dead copper.
            "--islands",
            "keep",
            "--allow-errors",
        ]);
    }
    p
}

/// The `drc_reference_split` findings of the breakout's DRC.
fn splits_of(p: &Pair) -> Vec<Value> {
    let drc = p
        .run_in(&p.direct, "board", &["board", "drc", breakout_board::BOARD])
        .1;
    let report = if drc["ok"] == true {
        drc["result"].clone()
    } else {
        drc["error"]["details"]["report"].clone()
    };
    report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["code"] == "drc_reference_split")
        .cloned()
        .collect()
}

/// The findings of `code` in the routed breakout's DRC.
fn breakout_findings(p: &Pair, code: &str) -> Vec<Value> {
    let drc = p
        .run_in(&p.direct, "board", &["board", "drc", breakout_board::BOARD])
        .1;
    let report = if drc["ok"] == true {
        drc["result"].clone()
    } else {
        drc["error"]["details"]["report"].clone()
    };
    report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["code"] == code)
        .cloned()
        .collect()
}

/// The routed breakout: [`Pair::breakout`] with its board's script.
fn routed_breakout() -> Pair {
    let p = Pair::breakout();
    for args in breakout_board::script() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    p
}

/// ryueda 16.D: a via deleted under a track leaves its end touching
/// nothing, `copper_antenna`, a warning naming the track, its stub from
/// the open end to U2/2's pad; deleting the track clears it.
#[test]
fn a_stub_left_by_a_deleted_via_is_an_antenna() {
    let p = routed_breakout();
    let id = breakout_board::BOARD;
    assert!(breakout_findings(&p, "copper_antenna").is_empty());
    // g_u2 joins gnd_u2 on top; the bottom bus runs through it.
    p.ok(&["board", "via", "delete", id, "g_u2", "--allow-errors"]);
    let found = breakout_findings(&p, "copper_antenna");
    assert_eq!(found.len(), 1, "{found:#?}");
    let f = &found[0];
    assert_eq!(f["severity"], "warning", "{f}");
    // gnd_u2 runs from U2/2 to the via: its last point is open.
    assert_eq!(f["refs"], json!([format!("{id}:track/gnd_u2#end")]), "{f}");
    assert_eq!(f["details"]["at"], json!([4_850_000, 2_000_000]), "{f}");
    assert_eq!(f["details"]["layer"], "top", "{f}");
    assert_eq!(f["details"]["net"], "rail:gnd", "{f}");
    // The stub stops at U2/2's copper, short of its centre.
    let pads = p.ok(&["board", "show", id, "--pads"])["pads"].clone();
    let u2 = pads
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["reference"] == format!("{id}:U2/2"))
        .unwrap()
        .clone();
    let (x, y) = (
        u2["at"][0].as_i64().unwrap() - 4_850_000,
        u2["at"][1].as_i64().unwrap() - 2_000_000,
    );
    let centre = ((x * x + y * y) as f64).sqrt();
    let len = f["details"]["length_nm"].as_i64().unwrap();
    assert!(
        len > 0 && (len as f64) < centre,
        "{len} against {centre}: {f}"
    );
    p.ok(&["board", "track", "delete", id, "gnd_u2", "--allow-errors"]);
    assert!(breakout_findings(&p, "copper_antenna").is_empty());
}

/// ryueda 16.C: a track over a split in the layer next to it is
/// `drc_reference_split`, a warning on a net with no impedance target,
/// naming both pours in the order it meets them; `return_path=off`
/// silences it.
#[test]
fn a_track_over_a_split_is_found() {
    let p = split_breakout();
    let id = breakout_board::BOARD;
    let found = splits_of(&p);
    let tracks: Vec<&str> = found
        .iter()
        .map(|f| f["details"]["track"].as_str().unwrap())
        .collect();
    // gnd_u2 alone: with `b` sda's, vin_loop no longer lies over both.
    assert_eq!(tracks, ["gnd_u2"], "{found:#?}");
    for f in &found {
        assert_eq!(f["severity"], "warning", "{f}");
        assert_eq!(f["details"]["layer"], "top", "{f}");
        assert_eq!(f["details"]["reference"], "bottom", "{f}");
        assert_eq!(f["details"]["rule"], "ryueda", "{f}");
        assert_eq!(f["details"]["rule_kind"], "return_path", "{f}");
    }
    // gnd_u2 runs from U2/2 west to its via, vin_loop's last edge east.
    assert_eq!(
        found[0]["details"]["pours"],
        json!(["b", "a"]),
        "{found:#?}"
    );
    assert_eq!(
        found[0]["details"]["nets"],
        json!(["sda", "rail:gnd"]),
        "{found:#?}"
    );
    p.ok(&["board", "rules", "set", id, "return_path=off"]);
    assert!(splits_of(&p).is_empty());
}

/// Buses in notation (ryueda 18.C, #1585): `--add-bus D[0..3]` makes the
/// bus over the block's nets of those names and makes the others with
/// readable IDs; the old `NAME=NET,…` form stays; a bus port by notation
/// makes its bus; a member twice is refused; a dry run writes nothing.
#[test]
fn a_bus_by_notation_makes_its_nets() {
    let p = Pair::projects();
    p.ok(&["block", "create", "MCU", "--id", "mcu"]);
    p.ok(&["net", "add", "mcu", "D2", "--id", "dtwo"]);
    let b = p.ok(&["block", "edit", "mcu", "--add-bus", "D[0..3]"]);
    let bus = b["block"]["buses"]
        .as_object()
        .unwrap()
        .values()
        .next()
        .unwrap()
        .clone();
    assert_eq!(bus["name"], "D", "{b}");
    assert_eq!(bus["nets"], json!(["d0", "d1", "dtwo", "d3"]), "{b}");
    let names: Vec<&str> = b["nets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["name"].as_str().unwrap())
        .collect();
    for n in ["D0", "D1", "D2", "D3"] {
        assert!(names.contains(&n), "{n} in {names:?}");
    }
    // The phase 0 form.
    let b = p.ok(&["block", "edit", "mcu", "--add-bus", "P=d0,d1"]);
    assert!(
        b["block"]["buses"]
            .as_object()
            .unwrap()
            .values()
            .any(|x| x["name"] == "P")
    );
    // A bus port in notation, with its bus; the block is format 3.
    let b = p.ok(&[
        "block",
        "edit",
        "mcu",
        "--add-port",
        "A[0..1]:bidirectional",
    ]);
    let port = b["block"]["ports"]
        .as_object()
        .unwrap()
        .values()
        .find(|x| x["name"] == "A[0..1]")
        .unwrap()
        .clone();
    assert_eq!(port["kind"], "bus", "{b}");
    let a = &b["block"]["buses"][port["bus"].as_str().unwrap()];
    assert_eq!(a["nets"], json!(["a0", "a1"]), "{b}");
    let file = fs::read_to_string(p.direct.join("board/blocks/mcu/block.json")).unwrap();
    assert!(
        file.contains("\"format\": 3") || file.contains("\"format\":3"),
        "{file}"
    );
    // A member twice.
    p.fails(
        &["block", "edit", "mcu", "--add-bus", "Q=d0,d0"],
        "bus_member_duplicate",
        1,
    );
    // Past the native limit.
    p.fails(
        &["block", "edit", "mcu", "--add-bus", "W[0..256]"],
        "invalid_param",
        1,
    );
    // A dry run writes nothing.
    let d = p.ok(&["block", "edit", "mcu", "--add-bus", "E[0..1]", "--dry-run"]);
    assert_eq!(d["dry_run"], true, "{d}");
    let b = p.ok(&["block", "show", "mcu"]);
    assert!(
        b["block"]["buses"]
            .as_object()
            .unwrap()
            .values()
            .all(|x| x["name"] != "E")
    );
    assert!(
        !b["nets"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["name"] == "E0")
    );
}

/// An instance maps a bus port to a bus of the parent with `bus:<bus>`
/// (ryueda 18.C, #1585): widths must agree, and a bus port takes only a
/// bus, a net port no bus.
#[test]
fn an_instance_maps_a_bus_port_of_the_same_width() {
    let p = Pair::projects();
    p.ok(&["block", "create", "MCU", "--id", "mcu"]);
    p.ok(&[
        "block",
        "edit",
        "mcu",
        "--add-port",
        "D[0..3]:bidirectional",
        "--add-port",
        "EN:in",
    ]);
    p.ok(&["block", "create", "Top", "--id", "top"]);
    p.ok(&[
        "block",
        "edit",
        "top",
        "--add-bus",
        "ADDR[0..3]",
        "--add-bus",
        "W[0..1]",
    ]);
    p.ok(&["instance", "add", "top", "--of", "mcu", "--id", "u1"]);
    let i = p.ok(&["instance", "edit", "top/u1", "--port", "D[0..3]=bus:ADDR"]);
    assert!(i.to_string().contains(r#"{"bus":"addr"}"#), "{i}");
    let e = p.fails(
        &["instance", "edit", "top/u1", "--port", "D[0..3]=bus:W"],
        "bus_width_mismatch",
        1,
    );
    assert_eq!(e["details"]["port_width"], 4, "{e}");
    assert_eq!(e["details"]["bus_width"], 2, "{e}");
    // A bus port takes a bus; a net port no bus.
    p.fails(
        &["instance", "edit", "top/u1", "--port", "D[0..3]=addr0"],
        "invalid_param",
        1,
    );
    p.fails(
        &["instance", "edit", "top/u1", "--port", "EN=bus:ADDR"],
        "invalid_param",
        1,
    );
    // A pin meets one net, never a bus.
    p.fails(
        &["net", "join", "top/addr0", "bus:ADDR"],
        "invalid_param",
        1,
    );
}

/// A bus port flattens member by member (ryueda 18.C, #1585): a block
/// with a `D[0..1]` bus port, placed with it mapped to the breakout's bus
/// of SDA and SCL, puts its pull-downs on SDA and SCL, and its own
/// members are no nets of their own.
#[test]
fn a_bus_port_joins_member_by_member() {
    let p = Pair::breakout();
    let before = p.ok(&["netlist"]);
    let members = |n: &Value, name: &str| -> usize {
        n["nets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["name"] == name)
            .map_or(0, |x| x["members"].as_array().unwrap().len())
    };
    p.ok(&["block", "create", "Bank", "--id", "bank"]);
    p.ok(&[
        "block",
        "edit",
        "bank",
        "--add-port",
        "D[0..1]:bidirectional",
    ]);
    for (r, net) in [("ra", "D0"), ("rb", "D1")] {
        p.ok(&["component", "add", "bank", "--of", "r_4k7", "--id", r]);
        p.ok(&["connect", &format!("bank/{r}/1"), net]);
        p.ok(&["connect", &format!("bank/{r}/2"), "rail:GND"]);
    }
    p.ok(&["block", "edit", "breakout", "--add-bus", "I2C=sda,scl"]);
    p.ok(&[
        "instance",
        "add",
        "breakout",
        "--of",
        "bank",
        "--id",
        "k1",
        "--port",
        "D[0..1]=bus:I2C",
    ]);
    let n = p.ok(&["netlist"]);
    assert_eq!(members(&n, "SDA"), members(&before, "SDA") + 1, "{n}");
    assert_eq!(members(&n, "SCL"), members(&before, "SCL") + 1, "{n}");
    for x in n["nets"].as_array().unwrap() {
        let name = x["name"].as_str().unwrap();
        assert!(
            !name.ends_with("/D0") && !name.ends_with("/D1"),
            "{name} is the parent's net"
        );
    }
}

/// Buses' ERC (ryueda 18.C): members no pin or port uses, a bus port no
/// parent maps, and a mapping whose widths stopped agreeing (the parent's
/// bus widened after it was mapped).
#[test]
fn bus_findings() {
    let p = Pair::breakout();
    p.ok(&["block", "create", "Bank", "--id", "bank"]);
    p.ok(&[
        "block",
        "edit",
        "bank",
        "--add-port",
        "D[0..1]:bidirectional",
        "--add-bus",
        "X[0..1]",
    ]);
    for (r, net) in [("ra", "D0"), ("rb", "D1")] {
        p.ok(&["component", "add", "bank", "--of", "r_4k7", "--id", r]);
        p.ok(&["connect", &format!("bank/{r}/1"), net]);
        p.ok(&["connect", &format!("bank/{r}/2"), "rail:GND"]);
    }
    p.ok(&["block", "edit", "breakout", "--add-bus", "I2C=sda,scl"]);
    p.ok(&["instance", "add", "breakout", "--of", "bank", "--id", "k1"]);
    p.ok(&[
        "instance",
        "add",
        "breakout",
        "--of",
        "bank",
        "--id",
        "k2",
        "--port",
        "D[0..1]=bus:I2C",
    ]);
    p.ok(&["net", "add", "breakout", "EXTRA", "--id", "extra"]);
    p.ok(&[
        "block",
        "edit",
        "breakout",
        "--bus-nets",
        "I2C=sda,scl,extra",
    ]);
    let erc = p.ok(&["erc"]);
    let found = |code: &str| -> Vec<Value> {
        erc["designs"][0]["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["code"] == code)
            .cloned()
            .collect()
    };
    let unused = found("bus_member_unused");
    let nets: Vec<&Value> = unused.iter().map(|f| &f["details"]["net"]).collect();
    assert_eq!(nets, [&json!("X0"), &json!("X1")], "{erc}");
    assert_eq!(unused[0]["severity"], "warning");
    let unmapped = found("bus_port_unmapped");
    assert_eq!(unmapped.len(), 1, "{erc}");
    assert_eq!(unmapped[0]["details"]["instances"], json!(["breakout/k1"]));
    let wide = found("bus_width_mismatch");
    assert_eq!(wide.len(), 1, "{erc}");
    assert_eq!(wide[0]["severity"], "error");
    assert_eq!(
        (
            &wide[0]["details"]["port_width"],
            &wide[0]["details"]["bus_width"]
        ),
        (&json!(2), &json!(3))
    );
}

/// The harness types the harness tests use (ryueda 18.C): `spi` of SCK
/// and MOSI, and `mcu_io` of an `spi` and LED[1..2], in the breakout's
/// own library.
fn write_harness_types(p: &Pair) {
    let spi = ryueda::doc::to_string(
        &json!({"name": "SPI", "members": [
            {"name": "SCK", "kind": "net"},
            {"name": "MOSI", "kind": "net"}
        ]}),
        ryueda::harness::KIND,
        ryueda::harness::FORMAT,
    );
    let io = ryueda::doc::to_string(
        &json!({"name": "MCU_IO", "members": [
            {"name": "SPI", "kind": "harness", "of": "spi"},
            {"name": "LED", "kind": "bus", "of": "LED[1..2]"}
        ]}),
        ryueda::harness::KIND,
        ryueda::harness::FORMAT,
    );
    p.write("board/library/harnesses/spi.json", &spi);
    p.write("board/library/harnesses/mcu_io.json", &io);
}

/// A harness in a block (ryueda 18.C, #1585): every leaf a net, bound or
/// made `<harness>.<leaf>`; a harness port carries it; an instance maps
/// the port to the parent's harness and flatten joins leaf by leaf.
#[test]
fn a_harness_joins_leaf_by_leaf() {
    let p = Pair::breakout();
    write_harness_types(&p);
    let before = p.ok(&["netlist"]);
    let members = |n: &Value, name: &str| -> usize {
        n["nets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["name"] == name)
            .map_or(0, |x| x["members"].as_array().unwrap().len())
    };
    p.ok(&["block", "create", "Leaf", "--id", "leaf"]);
    let b = p.ok(&["block", "edit", "leaf", "--add-harness", "IO=mcu_io"]);
    let h = &b["block"]["harnesses"]["io"];
    assert_eq!(h["type"], "mcu_io", "{b}");
    let leaves: Vec<&String> = h["bind"].as_object().unwrap().keys().collect();
    assert_eq!(leaves, ["LED1", "LED2", "SPI.MOSI", "SPI.SCK"], "{b}");
    let nets = p.ok(&["block", "show", "leaf"]);
    assert!(nets.to_string().contains("IO.SPI.SCK"), "{nets}");
    let b = p.ok(&["block", "edit", "leaf", "--add-port", "IO:harness=IO"]);
    let port = b["block"]["ports"]
        .as_object()
        .unwrap()
        .values()
        .find(|x| x["name"] == "IO")
        .unwrap()
        .clone();
    assert_eq!(port["kind"], "harness", "{b}");
    assert_eq!(port["harness"], "io");
    p.ok(&["component", "add", "leaf", "--of", "r_4k7", "--id", "ra"]);
    p.ok(&["connect", "leaf/ra/1", "IO.SPI.SCK"]);
    p.ok(&["connect", "leaf/ra/2", "rail:GND"]);
    // The parent's harness, its SCK the breakout's SDA.
    p.ok(&[
        "block",
        "edit",
        "breakout",
        "--add-harness",
        "BUS=mcu_io",
        "--bind",
        "SPI.SCK=SDA",
    ]);
    p.ok(&[
        "instance",
        "add",
        "breakout",
        "--of",
        "leaf",
        "--id",
        "k1",
        "--port",
        "IO=harness:BUS",
    ]);
    let n = p.ok(&["netlist"]);
    assert_eq!(members(&n, "SDA"), members(&before, "SDA") + 1, "{n}");
    for x in n["nets"].as_array().unwrap() {
        let name = x["name"].as_str().unwrap();
        assert!(!name.ends_with("IO.SPI.SCK"), "{name} is the parent's SDA");
    }
    // A binding of no leaf is refused.
    let e = p.fails(
        &[
            "block",
            "edit",
            "breakout",
            "--add-harness",
            "X=mcu_io",
            "--bind",
            "NOPE=SDA",
        ],
        "harness_member_extra",
        1,
    );
    assert_eq!(e["details"]["binding"], "NOPE");
}

/// The breakout with a harness (ryueda 18.C, #1585): its BUS, SCK
/// bound to SDA, carried into a leaf block by its harness port.
fn harnessed_breakout() -> Pair {
    let p = Pair::breakout();
    write_harness_types(&p);
    p.ok(&["block", "create", "Leaf", "--id", "leaf"]);
    p.ok(&["block", "edit", "leaf", "--add-harness", "IO=mcu_io"]);
    p.ok(&["block", "edit", "leaf", "--add-port", "IO:harness=IO"]);
    p.ok(&["component", "add", "leaf", "--of", "r_4k7", "--id", "ra"]);
    p.ok(&["connect", "leaf/ra/1", "IO.SPI.SCK"]);
    p.ok(&["connect", "leaf/ra/2", "rail:GND"]);
    p.ok(&[
        "block",
        "edit",
        "breakout",
        "--add-harness",
        "BUS=mcu_io",
        "--bind",
        "SPI.SCK=SDA",
    ]);
    p.ok(&[
        "instance",
        "add",
        "breakout",
        "--of",
        "leaf",
        "--id",
        "k1",
        "--port",
        "IO=harness:BUS",
    ]);
    p
}

/// Plan 18.C (Task 26): a harnessed block is drawn with a harness line
/// from its instance's harness pin to a connector whose entry SPI is the
/// breakout's SDA; format 7; `kind=harness` colours it.
#[test]
fn a_harnessed_block_is_drawn_with_a_harness_line() {
    let p = harnessed_breakout();
    p.ok(&["layout"]);
    for top in [&p.direct, &p.daemon] {
        let text = fs::read_to_string(top.join("board/blocks/breakout/layout.json")).unwrap();
        let lay: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(lay["format"], 7, "{text:.300}");
        assert!(
            lay["harnesses"]["harness:bus"].is_object(),
            "{}",
            lay["notes"]
        );
        assert!(lay["placed"]["harness:bus#1"].is_object(), "{text:.300}");
    }
    // The connector by its harness's name, in an instruction.
    p.ok(&["place", "breakout", "--dry-run", "edge harness:BUS left"]);
    p.fails(
        &["place", "breakout", "--dry-run", "edge harness:NOPE left"],
        "not_found",
        1,
    );
    p.ok(&[
        "style",
        "rule",
        "add",
        "kind=harness",
        "colour=#ff0000/#ff8888",
    ]);
    p.ok(&["render", "--block", "breakout", "--out", "h.svg"]);
    let svg = fs::read_to_string(p.daemon.join("board/h.svg")).unwrap();
    assert!(svg.contains("#ff0000"), "{svg:.400}");
    assert_eq!(
        svg,
        fs::read_to_string(p.direct.join("board/h.svg")).unwrap()
    );
}

/// Plan 18.C (Task 27): a harness's line is a `harness` owner listing its
/// members, carrying every leaf; its connector carries what its entries
/// do; a leaf's reference resolves to the harness's owner.
#[test]
fn a_harness_owner_lists_members_and_carries_them() {
    let p = harnessed_breakout();
    p.ok(&["layout"]);
    let s = p.ok(&["scene", "--block", "breakout"]);
    let owners = s["owners"].as_array().unwrap();
    let line = owners
        .iter()
        .find(|o| o["ref"] == "breakout/harness:bus")
        .unwrap_or_else(|| panic!("{owners:?}"));
    assert_eq!(line["kind"], "harness");
    assert_eq!(line["name"], "BUS");
    let members: Vec<&str> = line["members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m.as_str().unwrap())
        .collect();
    assert_eq!(members, ["SPI.SCK", "SPI.MOSI", "LED1", "LED2"], "{line}");
    assert_eq!(line["carries"], line["members"]);
    let conn = owners
        .iter()
        .find(|o| o["ref"] == "breakout/harness:bus#1")
        .unwrap_or_else(|| panic!("{owners:?}"));
    assert_eq!(conn["kind"], "harness");
    assert_eq!(conn["carries"], json!(["SPI.SCK"]), "{conn}");
    assert!(conn.get("members").is_none(), "{conn}");
    // Other owners write neither key.
    assert!(
        owners
            .iter()
            .filter(|o| o["kind"] != "harness")
            .all(|o| o.get("members").is_none() && o.get("carries").is_none())
    );
    // A leaf and the connector highlight; a leaf the harness hasn't, not.
    let run = |args: &[&str]| p.run_in(&p.daemon, "board", args);
    let (code, v) = run(&[
        "highlight",
        "breakout/harness:bus/SPI.SCK",
        "breakout/harness:bus#1",
    ]);
    assert_eq!(code, 0, "{v}");
    let (code, v) = run(&["highlight", "breakout/harness:bus/NOPE"]);
    assert_eq!((code, &v["error"]["code"]), (1, &json!("ref_unresolved")));
}

/// Harnesses' ERC (ryueda 18.C): a harness port no parent maps, one
/// mapped to a harness of another type (same leaves, another type: refused
/// at write, found once the parent's harness is replaced), and a type that
/// gained and lost a member after its harnesses were bound.
#[test]
fn harness_findings() {
    let p = Pair::breakout();
    write_harness_types(&p);
    // `other` has spi's members, but is another type.
    p.write(
        "board/library/harnesses/other.json",
        &ryueda::doc::to_string(
            &json!({"name": "OTHER", "members": [
                {"name": "SPI", "kind": "harness", "of": "spi"},
                {"name": "LED", "kind": "bus", "of": "LED[1..2]"}
            ]}),
            ryueda::harness::KIND,
            ryueda::harness::FORMAT,
        ),
    );
    p.ok(&["block", "create", "Leaf", "--id", "leaf"]);
    p.ok(&[
        "block",
        "edit",
        "leaf",
        "--add-harness",
        "IO=mcu_io",
        "--add-port",
        "IO:harness=IO",
    ]);
    p.ok(&["block", "edit", "breakout", "--add-harness", "BUS=mcu_io"]);
    p.ok(&["instance", "add", "breakout", "--of", "leaf", "--id", "k1"]);
    p.ok(&[
        "instance",
        "add",
        "breakout",
        "--of",
        "leaf",
        "--id",
        "k2",
        "--port",
        "IO=harness:BUS",
    ]);
    // Mapping a harness of another type is refused at write ...
    p.ok(&["block", "edit", "breakout", "--add-harness", "ELSE=other"]);
    p.fails(
        &[
            "instance",
            "edit",
            "breakout/k2",
            "--port",
            "IO=harness:ELSE",
        ],
        "harness_type_mismatch",
        1,
    );
    // ... and found once the parent's harness is replaced by one of
    // another type.
    p.ok(&[
        "block",
        "edit",
        "breakout",
        "--remove-harness",
        "BUS",
        "--add-harness",
        "BUS=other",
    ]);
    let found = |erc: &Value, code: &str| -> Vec<Value> {
        erc["designs"][0]["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["code"] == code)
            .cloned()
            .collect()
    };
    let erc = p.ok(&["erc"]);
    let unmapped = found(&erc, "harness_port_unmapped");
    assert_eq!(unmapped.len(), 1, "{erc}");
    assert_eq!(unmapped[0]["details"]["instances"], json!(["breakout/k1"]));
    let other = found(&erc, "harness_type_mismatch");
    assert_eq!(other.len(), 1, "{erc}");
    assert_eq!(other[0]["details"]["port_type"], "mcu_io");
    assert_eq!(other[0]["details"]["harness_type"], "other");
    assert!(found(&erc, "harness_member_missing").is_empty(), "{erc}");
    // spi gains MISO and loses MOSI: every harness of it misses one leaf
    // and binds one that is gone.
    p.write(
        "board/library/harnesses/spi.json",
        &ryueda::doc::to_string(
            &json!({"name": "SPI", "members": [
                {"name": "SCK", "kind": "net"},
                {"name": "MISO", "kind": "net"}
            ]}),
            ryueda::harness::KIND,
            ryueda::harness::FORMAT,
        ),
    );
    let erc = p.ok(&["erc"]);
    let missing = found(&erc, "harness_member_missing");
    let leaves: Vec<&Value> = missing.iter().map(|f| &f["details"]["member"]).collect();
    // BUS and ELSE of the breakout, IO of the leaf.
    assert_eq!(leaves, [&json!("SPI.MISO"); 3], "{erc}");
    assert_eq!(missing[0]["severity"], "error");
    let extra = found(&erc, "harness_member_extra");
    assert_eq!(extra.len(), 3, "{erc}");
    assert_eq!(extra[0]["severity"], "warning");
}

/// The harness commands (ryueda 18.C): types made, nested, shown with
/// their leaves, listed, edited, and refused a cycle and a removal while
/// another type names them.
#[test]
fn harness_commands() {
    let p = Pair::breakout();
    p.ok(&[
        "harness",
        "create",
        "spi",
        "--name",
        "SPI",
        "--member",
        "SCK:net",
        "--member",
        "MOSI:net",
        "--member",
        "MISO:net",
        "--member",
        "CS[0..1]:bus",
    ]);
    p.ok(&[
        "harness",
        "create",
        "mcu_io",
        "--name",
        "MCU_IO",
        "--member",
        "SPI:harness=spi",
        "--member",
        "LED:bus=LED[1..3]",
    ]);
    let show = p.ok(&["harness", "show", "mcu_io"]);
    assert_eq!(
        show["leaves"],
        json!([
            "SPI.SCK", "SPI.MOSI", "SPI.MISO", "SPI.CS0", "SPI.CS1", "LED1", "LED2", "LED3"
        ]),
        "{show}"
    );
    let list = p.ok(&["harness", "list"]);
    assert_eq!(list["harnesses"].as_array().unwrap().len(), 2, "{list}");

    let dry = p.ok(&[
        "harness",
        "edit",
        "spi",
        "--remove-member",
        "MISO",
        "--dry-run",
    ]);
    assert_eq!(dry["dry_run"], true, "{dry}");
    assert_eq!(
        p.ok(&["harness", "show", "spi"])["leaves"]
            .as_array()
            .unwrap()
            .len(),
        5
    );
    p.ok(&["harness", "edit", "spi", "--remove-member", "MISO"]);
    assert_eq!(
        p.ok(&["harness", "show", "spi"])["leaves"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
    let e = p.fails(
        &["harness", "edit", "spi", "--member", "X:harness=mcu_io"],
        "harness_invalid",
        1,
    );
    assert!(
        e["details"]["faults"][0]["details"]["cycle"].is_array(),
        "{e}"
    );

    let dry = p.fails(
        &["harness", "remove", "spi", "--dry-run"],
        "has_dependents",
        1,
    );
    assert_eq!(dry["details"]["dependents"], json!(["harness self/mcu_io"]));
    p.ok(&["harness", "remove", "mcu_io"]);
    p.ok(&["harness", "remove", "spi"]);
    assert!(
        p.ok(&["harness", "list"])["harnesses"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

/// The owner's #1585 case (plan 18.C Task 30): `MCU_IO = {SPI, I2C,
/// LED[1..3]}` from the top through a middle block to a leaf, a part on
/// every leaf at every level; each leaf is one net across the levels,
/// and ERC finds nothing of harnesses.
#[test]
fn owners_mcu_io_across_two_levels() {
    let p = Pair::breakout();
    let types: [&[&str]; 3] = [
        &[
            "harness", "create", "spi", "--name", "SPI", "--member", "SCK:net", "--member",
            "MOSI:net", "--member", "MISO:net",
        ],
        &[
            "harness", "create", "i2c", "--name", "I2C", "--member", "SDA:net", "--member",
            "SCL:net",
        ],
        &[
            "harness",
            "create",
            "mcu_io",
            "--name",
            "MCU_IO",
            "--member",
            "SPI:harness=spi",
            "--member",
            "I2C:harness=i2c",
            "--member",
            "LED:bus=LED[1..3]",
        ],
    ];
    for t in types {
        p.ok(t);
    }
    let leaves = [
        "SPI.SCK", "SPI.MOSI", "SPI.MISO", "I2C.SDA", "I2C.SCL", "LED1", "LED2", "LED3",
    ];
    p.ok(&["block", "create", "Leaf", "--id", "leaf"]);
    p.ok(&["block", "edit", "leaf", "--add-harness", "IO=mcu_io"]);
    p.ok(&["block", "edit", "leaf", "--add-port", "IO:harness=IO"]);
    p.ok(&["block", "create", "Mid", "--id", "mid"]);
    p.ok(&["block", "edit", "mid", "--add-harness", "IO=mcu_io"]);
    p.ok(&["block", "edit", "mid", "--add-port", "IO:harness=IO"]);
    p.ok(&[
        "instance",
        "add",
        "mid",
        "--of",
        "leaf",
        "--id",
        "l1",
        "--port",
        "IO=harness:IO",
    ]);
    p.ok(&["block", "edit", "breakout", "--add-harness", "BUS=mcu_io"]);
    p.ok(&[
        "instance",
        "add",
        "breakout",
        "--of",
        "mid",
        "--id",
        "m1",
        "--port",
        "IO=harness:BUS",
    ]);
    // Four resistors a level, each across two leaves.
    for (block, h) in [("leaf", "IO"), ("mid", "IO"), ("breakout", "BUS")] {
        for k in 0..4 {
            let id = format!("h{k}");
            p.ok(&["component", "add", block, "--of", "r_4k7", "--id", &id]);
            for pin in [1, 2] {
                let leaf = leaves[2 * k + pin - 1];
                p.ok(&[
                    "connect",
                    &format!("{block}/{id}/{pin}"),
                    &format!("{h}.{leaf}"),
                ]);
            }
        }
    }
    let nl = p.ok(&["netlist"]);
    // Each leaf's net: the three levels' pins on it, by the resistor's
    // path (`m1/l1/h0`, `m1/h0`, `h0`) and pin.
    let nets = nl["nets"].as_array().unwrap();
    for (j, leaf) in leaves.iter().enumerate() {
        let (k, pin) = (j / 2, (j % 2 + 1).to_string());
        let with: Vec<&Value> = nets
            .iter()
            .filter(|n| {
                n["members"].as_array().unwrap().iter().any(|m| {
                    m["number"] == pin.as_str() && m.to_string().contains(&format!("h{k}"))
                })
            })
            .collect();
        assert_eq!(with.len(), 1, "{leaf}: one net across the levels: {with:?}");
        let members = with[0]["members"].as_array().unwrap();
        assert_eq!(members.len(), 3, "{leaf}: {}", with[0]);
    }
    let erc = p.ok(&["erc"]);
    let text = erc.to_string();
    assert!(!text.contains("\"code\":\"harness_"), "{erc}");
}

/// A netlist's nets as sets of `refdes.pin`: what flattening joins,
/// whatever the blocks.
fn joined(nl: &Value) -> std::collections::BTreeSet<std::collections::BTreeSet<String>> {
    nl["nets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| {
            n["members"]
                .as_array()
                .unwrap()
                .iter()
                .map(|m| {
                    format!(
                        "{}.{}",
                        m["refdes"].as_str().unwrap(),
                        m["number"].as_str().unwrap()
                    )
                })
                .collect()
        })
        .collect()
}

/// The RP2040 with a bus port and an SPI-typed harness (plan 18.C Task
/// 30, design 1362 Testing): its flash U1 moved into a child block
/// `flash` whose bus port `D[0..3]` takes the top's `QSPI_SD` and whose
/// harness port `SPI` (type `spi`: SCK, CS) the top's `QSPI` harness,
/// bound to QSPI_SCLK and QSPI_SS. What flattening joins is what it was,
/// ERC finds what it found, and the scene draws a bus and a harness. The
/// shared corpus (`support/rp2040.rs`) stays flat, so its board, BOM,
/// exports and goldens don't move: this test restructures a copy.
#[test]
fn the_rp2040_gains_a_bus_port_and_an_spi_harness() {
    let p = Pair::projects();
    for (path, text) in rp2040_parts::footprints() {
        p.write(&format!("board/{path}"), &text);
    }
    for args in rp2040::script().into_iter().chain(rp2040_parts::script()) {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let before = p.ok(&["netlist", "pico"]);
    let erc_codes = |v: &Value| -> std::collections::BTreeMap<String, usize> {
        let mut out = std::collections::BTreeMap::new();
        for f in v["findings"].as_array().unwrap() {
            *out.entry(f["code"].as_str().unwrap().to_owned())
                .or_default() += 1;
        }
        out
    };
    let erc_before = erc_codes(&p.ok(&["erc", "pico"]));
    for args in rp2040::harnessed() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        p.ok(&args);
    }
    let after = p.ok(&["netlist", "pico"]);
    assert_eq!(joined(&after), joined(&before), "{after}");
    assert_eq!(erc_codes(&p.ok(&["erc", "pico"])), erc_before);
    p.ok(&["layout"]);
    // Every sheet's owners, the top's and the flash's.
    let mut kinds: std::collections::BTreeMap<String, std::collections::BTreeSet<String>> =
        Default::default();
    for (block, sheet) in [("mitayi", "s1"), ("mitayi", "s2"), ("flash", "s1")] {
        let s = p.ok(&["scene", "--block", block, "--sheet", sheet]);
        for o in s["owners"].as_array().unwrap() {
            kinds
                .entry(o["kind"].as_str().unwrap().to_owned())
                .or_default()
                .insert(format!("{block}/{sheet}"));
        }
    }
    // The top's harness line to the instance, and the flash's bus and
    // harness from its ports (the top's QSPI_SD may go by labels where
    // its trunk finds no way, `bus_not_drawn`).
    assert!(
        kinds["harness"].contains("mitayi/s1") || kinds["harness"].contains("mitayi/s2"),
        "{kinds:?}"
    );
    assert!(kinds["harness"].contains("flash/s1"), "{kinds:?}");
    assert!(kinds["bus"].contains("flash/s1"), "{kinds:?}");
}

/// ryueda 18.E: `libcomp edit --pin-data` writes a pin's I/O data by
/// field, `--unset-pin-data` takes a pin's off, and a field that isn't a
/// voltage is refused with its pointer.
#[test]
fn libcomp_edit_writes_pin_data() {
    let p = Pair::rp2040();
    p.ok(&[
        "libcomp",
        "edit",
        "rp2040_rp2040",
        "--pin-data",
        "GPIO0=domain:IOVDD,tolerant:3.63V",
    ]);
    p.ok(&[
        "libcomp",
        "edit",
        "rp2040_rp2040",
        "--pin-data",
        "RUN=role:reset",
    ]);
    let shown = p.ok(&["libcomp", "show", "rp2040_rp2040"]);
    assert_eq!(
        shown["libcomp"]["pin_data"]["GPIO0"]["domain"], "IOVDD",
        "{shown}"
    );
    assert_eq!(shown["libcomp"]["pin_data"]["GPIO0"]["tolerant"], "3.63V");
    assert_eq!(shown["libcomp"]["pin_data"]["RUN"]["role"], "reset");
    let bad = p.fails(
        &[
            "libcomp",
            "edit",
            "rp2040_rp2040",
            "--pin-data",
            "GPIO0=tolerant:fast",
        ],
        "parameter_invalid",
        1,
    );
    assert_eq!(
        bad["details"]["pointer"], "/pin_data/GPIO0/tolerant",
        "{bad}"
    );
    // A pin the symbol hasn't is refused too.
    p.fails(
        &[
            "libcomp",
            "edit",
            "rp2040_rp2040",
            "--pin-data",
            "GPIO99=role:boot",
        ],
        "parameter_invalid",
        1,
    );
    p.ok(&[
        "libcomp",
        "edit",
        "rp2040_rp2040",
        "--unset-pin-data",
        "GPIO0",
    ]);
    let shown = p.ok(&["libcomp", "show", "rp2040_rp2040"]);
    assert!(
        shown["libcomp"]["pin_data"].get("GPIO0").is_none(),
        "{shown}"
    );
    assert_eq!(shown["libcomp"]["pin_data"]["RUN"]["role"], "reset");
}

/// ryueda 18.E: a footprint-only library component (J10, the RP2040's
/// one-pad GND test pad, `conn1_gnd`) is placed, its copper there, but
/// never bought: no BOM line.
#[test]
fn a_footprint_only_part_is_placed_but_never_bought() {
    let p = Pair::rp2040();
    let names_j10 = |v: &Value| v.to_string().contains("\"J10\"");
    assert!(names_j10(&p.ok(&["bom"])), "J10 is bought before");
    p.ok(&["libcomp", "edit", "conn1_gnd", "--footprint-only", "true"]);
    let shown = p.ok(&["libcomp", "show", "conn1_gnd"]);
    assert_eq!(shown["libcomp"]["footprint_only"], true, "{shown}");
    assert!(!names_j10(&p.ok(&["bom"])), "no BOM line");
    assert!(names_j10(&p.ok(&["netlist"])), "still placed");
    p.ok(&["libcomp", "edit", "conn1_gnd", "--footprint-only", "false"]);
    let shown = p.ok(&["libcomp", "show", "conn1_gnd"]);
    assert!(shown["libcomp"].get("footprint_only").is_none(), "{shown}");
    assert!(names_j10(&p.ok(&["bom"])), "bought again");
}

/// The review of #1929: ERC never asks where a footprint-only part is
/// bought. The flash, given an MPN and no offers, is `part_unsourced`
/// until it is made footprint-only.
#[test]
fn a_footprint_only_part_is_never_unsourced() {
    let p = Pair::rp2040();
    let lc = "w25q_w25q32jvssiq";
    p.ok(&[
        "libcomp",
        "edit",
        lc,
        "--manufacturer",
        "Winbond",
        "--mpn",
        "W25Q32JVSSIQ",
    ]);
    let codes = |p: &Pair| -> Vec<String> {
        p.ok(&["erc"])["designs"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|d| d["findings"].as_array().unwrap())
            .filter(|f| f["refs"][0] == format!("lib/self/libcomp/{lc}"))
            .map(|f| f["code"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(codes(&p), ["part_unsourced"]);
    p.ok(&["libcomp", "edit", lc, "--footprint-only", "true"]);
    assert_eq!(codes(&p), Vec::<String>::new());
}

/// ryueda 18.E: `net show` and `describe` give a net's level and how it
/// was found.
#[test]
fn net_show_and_describe_give_a_nets_level() {
    let p = Pair::rp2040();
    let shown = p.ok(&["net", "show", "mitayi/gpio25"]);
    assert_eq!(shown["level"]["text"], "3.3 V", "{shown}");
    assert_eq!(shown["level"]["from"], "supply U3 (+3V3, its highest)");
    p.ok(&["layout"]);
    let d = p.ok(&["describe", "--block", "mitayi"]);
    let nets: Vec<&Value> = d["blocks"][0]["sheets"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|s| s["nets"].as_array().unwrap())
        .collect();
    let of = |key: &str| nets.iter().find(|n| n["net"] == key).copied().unwrap();
    assert_eq!(of("rail:v3v3")["level"]["from"], "rail", "{d}");
    assert_eq!(of("gpio25")["level"]["text"], "3.3 V");
}

/// ryueda 16.D: a via whose span the layer pairs don't name is
/// `drc_layer_pair`, an error; a scoped rule's pairs let it through.
#[test]
fn a_via_outside_the_layer_pairs_is_refused() {
    let p = Pair::breakout();
    p.ok(&["preset", "create", "acme-4l", "--from", "jlc-4l"]);
    p.ok(&["preset", "edit", "acme-4l", "blind_vias=true"]);
    p.ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "26,20", "--layers", "4", "--id",
        "main", "--preset", "acme-4l",
    ]);
    p.ok(&[
        "board",
        "rules",
        "set",
        "main",
        "layer_pairs=top:bottom,top:in1",
    ]);
    let pairs = |p: &Pair| -> Vec<Value> {
        let drc = p.run_in(&p.direct, "board", &["board", "drc", "main"]).1;
        let report = if drc["ok"] == true {
            drc["result"].clone()
        } else {
            drc["error"]["details"]["report"].clone()
        };
        report["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["code"] == "drc_layer_pair")
            .cloned()
            .collect()
    };
    p.ok(&[
        "board",
        "via",
        "add",
        "main",
        "--net",
        "rail:gnd",
        "--at",
        "10,10",
        "--from",
        "top",
        "--to",
        "in2",
        "--id",
        "v1",
        "--allow-errors",
    ]);
    let f = pairs(&p);
    assert_eq!(f.len(), 1, "{f:?}");
    assert_eq!(f[0]["severity"], "error", "{f:?}");
    assert_eq!(f[0]["refs"], json!(["main:via/v1"]), "{f:?}");
    assert_eq!(
        f[0]["details"]["allowed"],
        json!([["top", "bottom"], ["top", "in1"]]),
        "{f:?}"
    );
    assert_eq!(f[0]["details"]["from"], "top", "{f:?}");
    assert_eq!(f[0]["details"]["to"], "in2", "{f:?}");
    assert_eq!(f[0]["details"]["rule"], "board", "{f:?}");
    p.ok(&[
        "board", "via", "add", "main", "--net", "rail:gnd", "--at", "14,10", "--from", "top",
        "--to", "in1", "--id", "v2",
    ]);
    assert_eq!(pairs(&p).len(), 1, "only v1");
    p.ok(&[
        "board",
        "rules",
        "add",
        "main",
        "gnd-pairs",
        "--scope",
        r#"{"net":"rail:gnd"}"#,
        "--priority",
        "1",
        "layer_pairs=top:in1,top:in2",
    ]);
    // A scoped rule's pairs replace the board's, whole.
    assert!(pairs(&p).is_empty(), "{:?}", pairs(&p));
}

/// ryueda 18.D: a project rule's findings appear wherever the lint's do,
/// both ways: describe, a layout's summary, place's description, the
/// scene, and `lint`'s list of rules in effect.
#[test]
fn a_project_rule_is_judged_in_describe_place_scene_and_lint() {
    let p = Pair::breakout();
    p.ok(&["layout"]);
    p.write(
        "board/rules/no_nets.json",
        r#"{"kind":"ryueda.rule","format":1,"id":"no_nets","what":"Nets are named NOPE",
        "weight":2,"select":{"kind":"net"},"require":{"name":"NOPE"}}"#,
    );
    let d = p.ok(&["describe", "--block", "breakout"]);
    let found: Vec<&Value> = d["blocks"][0]["sheets"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|s| s["findings"].as_array().unwrap())
        .filter(|f| f["code"] == "user_no_nets")
        .collect();
    assert!(!found.is_empty(), "{d}");
    assert!(found.iter().all(|f| f["source"] == "rule"
        && f["points"] == 2
        && f["details"]["rule"] == "project:no_nets"));
    let placed = p.ok(&["place", "breakout", "--dry-run", "orient R1 90"]);
    assert!(
        placed["description"].to_string().contains("user_no_nets"),
        "{placed}"
    );
    let s = p.ok(&["scene", "--block", "breakout"]);
    assert!(s["findings"].to_string().contains("user_no_nets"), "{s}");
    let l = p.ok(&["lint"]);
    let rules = &l["user_rules"]["rules"];
    assert_eq!(rules[0]["full"], "project:no_nets", "{l}");
    assert_eq!(
        (rules[0]["weight"].clone(), rules[0]["layer"].clone()),
        (json!(2), json!("project"))
    );
}

/// ryueda 18.D Task 21: a placement rule steers the layout (its finding
/// gone once laid out), its instructions are never stored, and a written
/// instruction saying otherwise wins, `rule_overridden` noted.
#[test]
fn a_decoupling_left_rule_steers_the_layout_and_a_written_instruction_wins() {
    let p = Pair::rp2040();
    p.write(
        "board/rules/dec_left.json",
        r#"{"kind":"ryueda.rule","format":1,"id":"dec_left","what":"Decoupling left of its IC",
        "select":{"all":[{"kind":"component"},{"idiom":"decoupling"},{"name":"C9"}]},
        "require":{"position":{"of":{"name":"U3"},"side":"left"}}}"#,
    );
    p.ok(&["layout", "--relayout", "mitayi"]);
    let d = p.ok(&["describe", "--block", "mitayi"]);
    assert!(!d.to_string().contains("user_dec_left"), "{d}");
    let lay = fs::read_to_string(p.direct.join("board/blocks/mitayi/layout.json")).unwrap();
    assert!(
        !lay.contains("dec_left") && !lay.contains("\"d:"),
        "derived instructions aren't stored"
    );
    let placed = p.ok(&["place", "mitayi", "beside C9 U3 right"]);
    assert!(placed.to_string().contains("rule_overridden"), "{placed}");
    assert!(placed.to_string().contains("project:dec_left"), "{placed}");
}

/// ryueda 18.D: a rule steers, never refuses. Turning J4 90 degrees
/// breaks the RP2040's overlap rule when laid out again (as the written
/// `orient J4 90` is refused); the derived instruction gives way, noted,
/// and the layout is written.
#[test]
fn a_steering_rule_that_breaks_a_hard_rule_gives_way() {
    let p = Pair::rp2040();
    p.write(
        "board/rules/turned.json",
        r#"{"kind":"ryueda.rule","format":1,"id":"turned","what":"J4 turned",
        "select":{"all":[{"kind":"component"},{"name":"J4"}]},
        "require":{"orient":{"rotation":90}}}"#,
    );
    let laid = p.ok(&["layout", "--relayout", "mitayi"]);
    let notes = laid["blocks"][0]["notes"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let gave: Vec<&Value> = notes
        .iter()
        .filter(|n| n["code"] == "rule_overridden")
        .collect();
    assert!(!gave.is_empty(), "{laid}");
    assert!(
        gave.iter().all(|n| n["details"]["rule"] == "project:turned"
            && n["details"]["by"].as_str().unwrap().starts_with("hard:")),
        "{gave:?}"
    );
}

/// ryueda 18.D Task 22: a rule write whose derived instructions change a
/// laid-out block's drawing lays that block out again, in the same
/// logged change (one undo puts both back).
#[test]
fn a_rule_write_lays_its_blocks_out_again_in_the_same_change() {
    let p = Pair::rp2040();
    p.ok(&["layout"]);
    let file = "board/blocks/mitayi/layout.json";
    let read = |top: &std::path::Path| fs::read_to_string(top.join(file)).unwrap();
    let before = read(&p.daemon);
    let out = p.ok(&[
        "lint",
        "rule",
        "add",
        "--project",
        "--json",
        r#"{"id":"dec_left","what":"w","select":{"all":[{"kind":"component"},{"name":"C9"}]},
        "require":{"position":{"of":{"name":"U3"},"side":"left"}}}"#,
    ]);
    assert_eq!(out["laid_out"], json!(["mitayi"]), "{out}");
    assert_ne!(before, read(&p.daemon));
    assert_eq!(read(&p.direct), read(&p.daemon));
    let d = p.ok(&["describe", "--block", "mitayi"]);
    assert!(!d.to_string().contains("user_dec_left"), "{d}");
    let (code, u) = p.run_in(&p.daemon, "board", &["undo"]);
    assert_eq!(code, 0, "{u}");
    assert_eq!(before, read(&p.daemon), "one logged change");
    assert!(!p.daemon.join("board/rules/dec_left.json").exists());
}

/// ryueda 18.D Task 24: `lint rule list` groups the rules by layer, each
/// with its state and its findings, and `lint --explain` takes a user
/// rule's full ID.
#[test]
fn lint_rule_list_groups_by_layer_with_state_and_counts() {
    let p = Pair::breakout_with_org_rules();
    p.ok(&["layout"]);
    p.ok(&["lint", "configure", "--severity", "project:r1_left=off"]);
    p.write(
        "board/rules/no_nets.json",
        r#"{"kind":"ryueda.rule","format":1,"id":"no_nets","what":"Nets are named NOPE",
        "severity":"off","select":{"kind":"net"},"require":{"name":"NOPE"}}"#,
    );
    let l = p.ok(&["lint", "rule", "list"]);
    let layers: Vec<&str> = l["layers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["layer"].as_str().unwrap())
        .collect();
    assert_eq!(layers, ["builtin", "org", "project", "me"], "{l}");
    assert!(!l["layers"][0]["rules"].as_array().unwrap().is_empty());
    // An off rule is still counted: what turning it on would find.
    let nope = &l["layers"][2]["rules"][0];
    assert_eq!(nope["full"], "project:no_nets");
    assert_eq!(nope["state"], "off", "{l}");
    assert!(nope["findings"].as_u64().unwrap() > 0, "{l}");
    let r1 = &l["layers"][2]["rules"][1];
    assert_eq!(r1["full"], "project:r1_left");
    assert_eq!(r1["state"], "off", "{l}");
    assert!(r1["findings"].is_u64(), "{l}");
    let upper = &l["layers"][1]["rules"][0];
    assert_eq!(
        (upper["full"].as_str(), upper["state"].as_str()),
        (Some("org:upper"), Some("on"))
    );
    let e = p.ok(&["lint", "--explain", "org:upper"]);
    assert_eq!(e["rule"]["what"], "Nets are in capitals");
    assert_eq!(e["locked"], false);
    assert_eq!(e["severity_now"], "warning");
    let e = p.fails(&["lint", "--explain", "org:nope"], "not_found", 1);
    assert_eq!(
        e["details"]["rules"],
        json!(["org:upper", "project:no_nets", "project:r1_left"])
    );
    // Without an organisation, passives is a library's layer.
    let l = Pair::breakout().ok(&["lint", "rule", "list"]);
    let layers: Vec<&str> = l["layers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["layer"].as_str().unwrap())
        .collect();
    assert_eq!(layers, ["builtin", "lib/passives", "project", "me"]);
}

/// ryueda 18.D Task 25: `lint rule test` judges one rule, by JSON or full
/// ID, and `--dry-run` answers each sheet's score with and without a
/// rule; neither writes anything.
#[test]
fn lint_rule_test_and_dry_run_save_nothing() {
    let p = Pair::breakout();
    p.ok(&["layout"]);
    let body = r#"{"id":"caps","what":"w","select":{"kind":"net"},"require":{"name":"NOPE"}}"#;
    let t = p.ok(&["lint", "rule", "test", body]);
    let found = t["findings"].as_array().unwrap();
    assert!(!found.is_empty(), "{t}");
    assert!(
        found
            .iter()
            .all(|f| f["code"] == "user_caps" && f["block"].is_string())
    );
    assert!(!p.direct.join("board/rules/caps.json").exists());
    let bad = p.ok(&[
        "lint",
        "rule",
        "test",
        r#"{"id":"x","what":"w","select":{"kind":"via"},"require":{"name":"*"}}"#,
    ]);
    assert_eq!(bad["faults"][0]["code"], "rule_invalid", "{bad}");
    let d = p.ok(&[
        "lint",
        "rule",
        "add",
        "--project",
        "--json",
        body,
        "--dry-run",
    ]);
    assert_eq!(d["dry_run"], true, "{d}");
    let s = &d["blocks"][0]["sheets"][0];
    assert!(
        s["after"]["score"].as_u64().unwrap() < s["before"]["score"].as_u64().unwrap(),
        "{d}"
    );
    assert!(!s["came"].as_array().unwrap().is_empty(), "{d}");
    assert!(!p.direct.join("board/rules/caps.json").exists());
    assert!(!p.daemon.join("board/rules/caps.json").exists());
    p.ok(&["lint", "rule", "add", "--project", "--json", body]);
    let t = p.ok(&["lint", "rule", "test", "project:caps"]);
    assert!(!t["findings"].as_array().unwrap().is_empty(), "{t}");
    let d = p.ok(&[
        "lint",
        "rule",
        "edit",
        "project:caps",
        "--severity",
        "off",
        "--dry-run",
    ]);
    let s = &d["blocks"][0]["sheets"][0];
    assert!(!s["went"].as_array().unwrap().is_empty(), "{d}");
    p.fails(
        &[
            "lint",
            "rule",
            "add",
            "--personal",
            "--json",
            body,
            "--dry-run",
        ],
        "usage",
        2,
    );
}

/// ryueda 18.D Task 26: `lint rule add --from-comment` starts a rule from a
/// recorded review finding: its message, an ID from it, what it names.
#[test]
fn a_rule_starts_from_a_recorded_review_finding() {
    let p = Pair::breakout();
    p.ok(&["review", "record", "add", "--design", "board", "--id", "r1"]);
    let rec = p.ok(&[
        "review",
        "record",
        "finding",
        "r1",
        "--code",
        "review_note",
        "--ref",
        "breakout/r1",
        "--message",
        "Pull-ups are 4k7 on I2C",
    ]);
    let fid = rec["finding"].as_str().unwrap();
    let req = r#"{"value":{"param":"value","min":"4.7k","max":"4.7k"}}"#;
    p.fails(&["lint", "rule", "add", "--from-comment", fid], "usage", 2);
    let r = p.ok(&[
        "lint",
        "rule",
        "add",
        "--project",
        "--from-comment",
        fid,
        "--require",
        req,
    ]);
    assert_eq!(r["full"], "project:pull_ups_are_4k7_on_i2c", "{r}");
    let shown = p.ok(&["lint", "rule", "show", r["full"].as_str().unwrap()]);
    assert_eq!(shown["rule"]["what"], "Pull-ups are 4k7 on I2C");
    assert_eq!(
        shown["rule"]["why"],
        format!("From review finding r1/{fid}")
    );
    assert_eq!(
        shown["rule"]["select"],
        json!({"all": [{"kind": "component"}, {"any": [{"part": "R1"}]}]}),
        "{shown}"
    );
    // Again: a new ID beside the first.
    let again = p.ok(&[
        "lint",
        "rule",
        "add",
        "--from-comment",
        &format!("r1/{fid}"),
        "--require",
        req,
    ]);
    assert_eq!(
        again["full"], "project:pull_ups_are_4k7_on_i2c_2",
        "{again}"
    );
}

/// `from` copied into `to`, its `rules/` left out.
fn copy_project(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for e in fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let name = e.file_name();
        if name == "rules" {
            continue;
        }
        if e.file_type().unwrap().is_dir() {
            copy_project(&e.path(), &to.join(&name));
        } else {
            fs::copy(e.path(), to.join(&name)).unwrap();
        }
    }
}

/// ryueda 18.D Task 27: `lint test` runs each rule's test cases, each a
/// project under `rules/<id>.test/<case>/` with the findings it should
/// give; a case that gives others fails with `check_failed`, naming them.
#[test]
fn lint_test_runs_each_rules_fixtures() {
    let p = Pair::breakout();
    p.write(
        "board/rules/caps.json",
        r#"{"kind":"ryueda.rule","format":1,"id":"caps","what":"Nets in capitals",
        "select":{"kind":"net"},"require":{"name":"/^[A-Z0-9_]+$/"},"examples":["lower"]}"#,
    );
    let case = "board/rules/caps.test/lower";
    for top in [&p.direct, &p.daemon] {
        copy_project(&top.join("board"), &top.join(case));
        let m = top.join(case).join("ryueda.json");
        let text = fs::read_to_string(&m).unwrap();
        fs::write(
            &m,
            text.replace("\"../passives\"", "\"../../../../passives\""),
        )
        .unwrap();
    }
    p.ok_in(case, &["net", "add", "breakout", "lower_case"]);
    p.write(
        &format!("{case}/expect.json"),
        r#"{"findings":[{"code":"user_caps","rule":"project:caps","refs":["lower_case"]}]}"#,
    );
    // The case's folder is no fault of the project's.
    p.ok(&["check"]);
    let ok = p.ok(&["lint", "test"]);
    assert_eq!(ok["rules"][0]["full"], "project:caps", "{ok}");
    assert_eq!(ok["rules"][0]["cases"][0]["pass"], true, "{ok}");
    p.write(&format!("{case}/expect.json"), r#"{"findings":[]}"#);
    let bad = p.fails(&["lint", "test", "project:caps"], "check_failed", 1);
    let extra = &bad["details"]["rules"][0]["cases"][0]["extra"];
    assert_eq!(extra.as_array().unwrap().len(), 1, "{bad}");
    assert_eq!(extra[0]["refs"], json!(["lower_case"]));
    p.fails(&["lint", "test", "project:nope"], "not_found", 1);
}

/// ryueda 18.D Task 28: `lint rule list` on the breakout with an
/// organisation (a rule it locks), a project rule and a person's: the
/// app's Lint rules tile reads this answer in its tests
/// (`crates/ryueda-app/tests/data/lint_rule_list.json`, written with
/// `UPDATE_GOLDEN=1`).
#[test]
fn lint_rule_list_golden() {
    let p = Pair::breakout_with_org_rules();
    p.write(
        "passives/style.json",
        r#"{"kind": "ryueda.style", "format": 1, "locks": ["lint.rules.org:upper"]}"#,
    );
    p.personal_rules(
        r#"{"bus_straight":{"what":"Buses drawn straight","select":{"kind":"bus"},"require":{"drawn_as":"bus"}}}"#,
    );
    p.ok(&["layout"]);
    let mut l = p.ok(&["lint", "rule", "list"]);
    l["revision"] = json!("-");
    let text = format!("{}\n", serde_json::to_string_pretty(&l).unwrap());
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../ryueda-app/tests/data/lint_rule_list.json");
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, &text).unwrap();
    }
    assert_eq!(
        fs::read_to_string(&path)
            .unwrap_or_default()
            .replace("\r\n", "\n"),
        text,
        "the app's lint rule list fixture: UPDATE_GOLDEN=1 cargo test -p ryueda --test cli lint_rule_list_golden"
    );
    let layers: Vec<&str> = l["layers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["layer"].as_str().unwrap())
        .collect();
    assert_eq!(layers, ["builtin", "org", "project", "me"]);
    assert_eq!(l["layers"][1]["rules"][0]["state"], "locked", "{l}");
    assert_eq!(l["layers"][3]["rules"][0]["full"], "me:bus_straight", "{l}");
}

/// [`Pair::rp2040`] whose organisation's library is `passives`, its style
/// locking the rule `org:active_low_n` (ryueda 18.D, #1589).
fn rp2040_with_org() -> Pair {
    let p = Pair::rp2040();
    let m = fs::read_to_string(p.direct.join("board/ryueda.json")).unwrap();
    let mut v: Value = serde_json::from_str(&m).unwrap();
    v["schematic"] = json!({"style_from": "passives"});
    p.write("board/ryueda.json", &ryueda::canonical::to_string(&v));
    p.write(
        "passives/style.json",
        r#"{"kind": "ryueda.style", "format": 1, "locks": ["lint.rules.org:active_low_n"]}"#,
    );
    p
}

/// #1589, the owner's cases. "Active-low nets follow the convention", as
/// an organisation rule it locks: judged on the sheets, and no project
/// turns it off. (The WS2812's level mismatch, #1589's last case, is
/// 18.E's: pin attributes.)
#[test]
fn owners_active_low_rule_from_the_organisation() {
    let p = rp2040_with_org();
    p.ok(&["layout"]);
    p.ok(&[
        "lint",
        "rule",
        "add",
        "--org",
        "--json",
        r#"{"id":"active_low_n","what":"Active-low nets follow the convention",
        "select":{"kind":"net"},"require":{"naming":"active_low"}}"#,
    ]);
    let d = p.ok(&["describe", "--block", "mitayi"]).to_string();
    assert!(d.contains("org:active_low_n"), "{d}");
    assert!(d.contains("RUN"), "{d}");
    p.fails(
        &["lint", "configure", "--severity", "org:active_low_n=off"],
        "style_locked",
        1,
    );
}

/// #1589: "decoupling left of its IC" steers the layout: U1's decoupling
/// capacitors, found unmet before the rule, are placed by it.
#[test]
fn owners_decoupling_left_rule_steers() {
    let p = Pair::rp2040();
    p.ok(&["layout"]);
    let rule = r#"{"id":"dec_left","what":"Decoupling left of its IC",
        "select":{"all":[{"kind":"component"},{"idiom":"decoupling"},
            {"any":[{"name":"C1"},{"name":"C6"},{"name":"C8"}]}]},
        "require":{"position":{"of":{"name":"U1"},"side":"left"}}}"#;
    let before = p.ok(&["lint", "rule", "test", rule])["findings"]
        .as_array()
        .unwrap()
        .len();
    assert!(before > 0, "the plain layout already meets it: no test");
    let out = p.ok(&["lint", "rule", "add", "--json", rule]);
    assert_eq!(out["laid_out"], json!(["mitayi"]), "{out}");
    let after = p.ok(&["lint", "rule", "test", "project:dec_left"]);
    let n = after["findings"].as_array().unwrap().len();
    assert!(n < before, "{before} before, {n} after: {after}");
}

/// #1589: a person's own rule is shown, as a preference, and never fails
/// `check`, even at error.
#[test]
fn owners_personal_rule_never_fails_check() {
    let p = Pair::breakout();
    p.ok(&["layout"]);
    p.personal_rules(
        r#"{"mine":{"what":"w","severity":"error","select":{"kind":"net"},"require":{"name":"NOPE"}}}"#,
    );
    let d = p.ok(&["describe", "--block", "breakout"]).to_string();
    assert!(d.contains("me:mine") && d.contains("\"preference\""), "{d}");
    p.ok(&["check"]);
}

/// ryueda 18.D Task 23: `lint rule add`, `edit`, `remove` and `show` in
/// the project's, a library's, the organisation's and a person's layer;
/// a file write is one logged change, undone as one; a bad rule is
/// `rule_invalid` at its pointer.
#[test]
fn lint_rule_writes_in_each_layer() {
    let p = Pair::breakout();
    let exists = |rel: &str| {
        let (a, b) = (p.direct.join(rel).is_file(), p.daemon.join(rel).is_file());
        assert_eq!(a, b, "{rel}: in process vs daemon");
        a
    };
    let added = p.ok(&[
        "lint",
        "rule",
        "add",
        "--project",
        "--select",
        "kind=net",
        "--require",
        r#"{"name":"*"}"#,
        "--what",
        "Every net named",
        "--id",
        "named",
    ]);
    assert_eq!(added["full"], "project:named", "{added}");
    assert!(exists("board/rules/named.json"));
    let shown = p.ok(&["lint", "rule", "show", "project:named"]);
    assert_eq!(shown["rule"]["what"], "Every net named");
    assert_eq!(shown["layer"], "project");
    p.ok(&["lint", "rule", "edit", "project:named", "--weight", "4"]);
    let shown = p.ok(&["lint", "rule", "show", "project:named"]);
    assert_eq!(shown["effective"]["weight"], 4, "{shown}");
    p.fails(
        &[
            "lint",
            "rule",
            "add",
            "--json",
            r#"{"id":"named","what":"w","select":{"kind":"net"},"require":{"name":"*"}}"#,
        ],
        "duplicate_id",
        1,
    );
    // A library's layer: its library project's rules/.
    let lib = p.ok(&[
        "lint",
        "rule",
        "add",
        "--library",
        "passives",
        "--json",
        r#"{"id":"r2","what":"w","select":{"kind":"component"},"require":{"value_format":"rkm"}}"#,
    ]);
    assert_eq!(lib["full"], "lib/passives:r2", "{lib}");
    assert!(exists("passives/library/rules/r2.json"));
    p.ok(&["lint", "rule", "remove", "lib/passives:r2"]);
    assert!(!exists("passives/library/rules/r2.json"));
    let e = p.fails(
        &[
            "lint",
            "rule",
            "add",
            "--project",
            "--json",
            r#"{"id":"bad","what":"w","select":{"kind":"via"},"require":{"name":"*"}}"#,
        ],
        "rule_invalid",
        1,
    );
    assert_eq!(e["details"]["pointer"], "/select", "{e}");
    p.fails(&["lint", "rule", "show", "project:nope"], "not_found", 1);
    // A person's: their preferences, never the project's files.
    let mine = p.ok(&[
        "lint",
        "rule",
        "add",
        "--personal",
        "--json",
        r#"{"id":"mine","what":"w","select":{"kind":"bus"},"require":{"drawn_as":"bus"}}"#,
    ]);
    assert_eq!(mine["full"], "me:mine", "{mine}");
    let shown = p.ok(&["lint", "rule", "show", "me:mine"]);
    assert_eq!(shown["effective"]["severity"], "preference", "{shown}");
    assert!(!exists("board/rules/mine.json"));
    // A remove is one logged change; undo (the daemon's) puts it back.
    p.ok(&["lint", "rule", "remove", "project:named"]);
    assert!(!exists("board/rules/named.json"));
    let (code, u) = p.run_in(&p.daemon, "board", &["undo"]);
    assert_eq!(code, 0, "{u}");
    assert!(p.daemon.join("board/rules/named.json").is_file());
}

/// ryueda 18.D Task 23: with an organisation, `--org` writes its
/// library's rules; that library is no longer a library layer.
#[test]
fn lint_rule_add_writes_the_organisations_rules() {
    let p = Pair::breakout_with_org_rules();
    let org = p.ok(&[
        "lint",
        "rule",
        "add",
        "--org",
        "--json",
        r#"{"id":"r3","what":"w","select":{"kind":"net"},"require":{"name":"*"}}"#,
    ]);
    assert_eq!(org["full"], "org:r3", "{org}");
    assert!(p.direct.join("passives/library/rules/r3.json").is_file());
    p.fails(
        &[
            "lint",
            "rule",
            "add",
            "--library",
            "passives",
            "--json",
            r#"{"id":"r4","what":"w","select":{"kind":"net"},"require":{"name":"*"}}"#,
        ],
        "usage",
        2,
    );
}

/// ryueda 18.D: `check` reports a rule's findings as `lint_rule` (an
/// error rule's as errors), a lint.json setting turns it off, and a
/// person's own rules never fail it.
#[test]
fn check_carries_rule_findings_as_lint_rule_and_never_personal_ones() {
    let p = Pair::breakout();
    p.ok(&["layout"]);
    p.ok(&["check"]);
    p.write(
        "board/rules/caps.json",
        r#"{"kind":"ryueda.rule","format":1,"id":"caps","what":"Nets are named NOPE",
        "severity":"error","select":{"kind":"net"},"require":{"name":"NOPE"}}"#,
    );
    let e = p.fails(&["check"], "check_failed", 1);
    let schematic = e["details"]["report"]["schematic"].as_array().unwrap();
    let f = schematic.iter().find(|f| f["code"] == "lint_rule").unwrap();
    assert_eq!(f["severity"], "error");
    assert_eq!(f["details"]["rule"], "project:caps");
    assert_eq!(f["details"]["code"], "user_caps");
    assert_eq!(f["details"]["layer"], "project");
    p.ok(&["lint", "configure", "--severity", "project:caps=off"]);
    p.ok(&["check"]);
    // A bad rule file is rule_invalid at its pointer.
    p.write(
        "board/rules/bad.json",
        r#"{"kind":"ryueda.rule","format":1,"id":"bad","what":"w",
        "select":{"kind":"track"},"require":{"name":"*"}}"#,
    );
    let e = p.fails(&["check"], "check_failed", 1);
    let schematic = e["details"]["report"]["schematic"].as_array().unwrap();
    let f = schematic
        .iter()
        .find(|f| f["code"] == "rule_invalid")
        .unwrap();
    assert_eq!(
        (
            f["details"]["path"].clone(),
            f["details"]["pointer"].clone()
        ),
        (json!("rules/bad.json"), json!("/select"))
    );
    fs::remove_file(p.direct.join("board/rules/bad.json")).unwrap();
    fs::remove_file(p.daemon.join("board/rules/bad.json")).unwrap();
    // A person's rule finds the same, and check never reads it.
    p.personal_rules(
        r#"{"mine": {"what": "w", "severity": "error",
        "select": {"kind": "net"}, "require": {"name": "NOPE"}}}"#,
    );
    p.ok(&["check"]);
    let d = p.ok(&["describe", "--block", "breakout"]);
    assert!(d.to_string().contains("user_mine"), "{d}");
    assert!(d.to_string().contains(r#""severity":"preference""#), "{d}");
}

impl Pair {
    /// [`Pair::breakout`] whose organisation's style is the `passives`
    /// library's (`schematic.style_from`), with a rule there, and a
    /// project rule (ryueda 18.D).
    fn breakout_with_org_rules() -> Pair {
        let p = Pair::breakout();
        let m = fs::read_to_string(p.direct.join("board/ryueda.json")).unwrap();
        let mut v: Value = serde_json::from_str(&m).unwrap();
        v["schematic"] = json!({"style_from": "passives"});
        p.write("board/ryueda.json", &ryueda::canonical::to_string(&v));
        p.write(
            "passives/style.json",
            r#"{"kind": "ryueda.style", "format": 1}"#,
        );
        p.write(
            "passives/library/rules/upper.json",
            r#"{"kind":"ryueda.rule","format":1,"id":"upper","what":"Nets are in capitals",
            "select":{"kind":"net"},"require":{"name":"/^[A-Z0-9_]+$/"}}"#,
        );
        p.write(
            "board/rules/r1_left.json",
            r#"{"kind":"ryueda.rule","format":1,"id":"r1_left","what":"R1 left of J1","weight":1,
            "select":{"all":[{"kind":"component"},{"name":"R1"}]},
            "require":{"position":{"of":{"name":"J1"},"side":"left"}}}"#,
        );
        p
    }
}

/// ryueda 18.D: a rule file moves its layer's revision: a project rule
/// the project's, an organisation's rule the style's (and its library's).
#[test]
fn a_rule_change_moves_its_layers_revision() {
    let p = Pair::breakout_with_org_rules();
    p.ok(&["layout"]);
    let revs = || p.ok(&["scene", "--block", "breakout"])["revisions"].clone();
    let r0 = revs();
    let l = p.ok(&["lint"]);
    let full: Vec<&str> = l["user_rules"]["rules"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["full"].as_str().unwrap())
        .collect();
    assert_eq!(full, ["org:upper", "project:r1_left"], "{l}");
    let text = fs::read_to_string(p.direct.join("board/rules/r1_left.json")).unwrap();
    p.write(
        "board/rules/r1_left.json",
        &text.replace("\"weight\":1", "\"weight\":2"),
    );
    let r1 = revs();
    assert_ne!(r0["project"], r1["project"]);
    assert_eq!(r0["style"], r1["style"]);
    let text = fs::read_to_string(p.direct.join("passives/library/rules/upper.json")).unwrap();
    p.write(
        "passives/library/rules/upper.json",
        &text.replace("capitals", "CAPITALS"),
    );
    let r2 = revs();
    assert_ne!(r1["style"], r2["style"]);
    assert_ne!(r1["lib/passives"], r2["lib/passives"]);
    assert_eq!(r1["project"], r2["project"]);
}

/// The findings of `code` on block `block`, from `describe` (ryueda 18.E's
/// rule tests).
fn findings_of(p: &Pair, block: &str, code: &str) -> Vec<Value> {
    let d = p.ok(&["describe", "--block", block]);
    d["blocks"][0]["sheets"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|s| s["findings"].as_array().cloned().unwrap_or_default())
        .filter(|f| f["code"] == code)
        .collect()
}

/// ryueda 18.E Task 9: the twelve correctness rules are built-ins,
/// explained and listed with their default severities.
#[test]
fn the_correctness_rules_are_built_ins() {
    let p = Pair::rp2040();
    let e = p.ok(&["lint", "--explain", "sch_input_floating"]);
    assert_eq!(e["severity_now"], "error", "{e}");
    assert!(e["rule"]["evidence"].as_str().unwrap().len() > 20);
    let e = p.ok(&["lint", "--explain", "sch_testpoint_missing"]);
    assert_eq!(e["severity_now"], "off");
    let list = p.ok(&["lint", "rule", "list"]);
    let builtin = &list["layers"][0]["rules"];
    let row = |c: &str| {
        builtin
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["full"] == c)
            .cloned()
    };
    assert_eq!(
        row("sch_testpoint_missing").unwrap()["state"],
        "off",
        "{list}"
    );
    assert_eq!(row("sch_level_mismatch").unwrap()["severity"], "warning");
    p.ok(&[
        "lint",
        "configure",
        "--severity",
        "sch_testpoint_missing=warning",
    ]);
    let e = p.ok(&["lint", "--explain", "sch_testpoint_missing"]);
    assert_eq!(e["severity_now"], "warning");
}

/// A library part written into the RP2040 fixture's own library and
/// placed in `mitayi` (ryueda 18.E's rule tests): `pins` as
/// (number, name, type, side), `params` its library component's
/// parameters, `category` its category.
fn add_part(
    p: &Pair,
    id: &str,
    refdes: &str,
    pins: &[(&str, &str, &str, &str)],
    category: &str,
    params: Value,
) {
    let mut ps = serde_json::Map::new();
    for (k, (n, name, ty, side)) in pins.iter().enumerate() {
        let y = 2_540_000 * (k as i64);
        ps.insert(
            (*n).into(),
            json!({"at": [if *side == "left" { -7_620_000 } else { 7_620_000 }, y],
                "length_nm": 2_540_000, "name": name, "shape": "line", "side": side, "type": ty}),
        );
    }
    p.write(
        &format!("board/library/symbols/{id}.json"),
        &json!({"kind": "ryueda.symbol", "format": 1, "name": id, "pins": ps, "units": 1,
            "graphics": {"g1": {"type": "rect", "start": [-5_080_000, -2_540_000],
                "end": [5_080_000, 2_540_000 * pins.len() as i64], "fill": "body"}}})
        .to_string(),
    );
    p.write(
        &format!("board/library/components/{id}.json"),
        &json!({"kind": "ryueda.libcomp", "format": 4, "symbol": {"id": id}, "prefix": &refdes[..1],
            "category": category, "parameters": params,
            "footprints": [{"footprint": {"id": "c_0402"}}]})
        .to_string(),
    );
    p.ok(&[
        "component",
        "add",
        "mitayi",
        "--of",
        id,
        "--id",
        &refdes.to_lowercase(),
        "--refdes",
        refdes,
    ]);
}

/// A new net in `mitayi` holding `pins` (`<component>/<pin>`).
fn net_of(p: &Pair, name: &str, pins: &[&str]) {
    p.ok(&["net", "add", "mitayi", name, "--id", &name.to_lowercase()]);
    for pin in pins {
        p.ok(&["connect", &format!("mitayi/{pin}"), name]);
    }
}

/// Every reference of `findings`.
fn refs_of(findings: &[Value]) -> Vec<String> {
    findings
        .iter()
        .flat_map(|x| {
            x["refs"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| r.as_str().unwrap().to_owned())
        })
        .collect()
}

/// ryueda 18.E Task 10: an input nothing drives, pulls or marks is
/// floating; an input with no net is too (lint, not check: ERC's
/// pin_unconnected says that there). The RP2040's regulator is clean: its
/// EN is tied to VSYS by a 0 Ω jumper and reaches a header, and its BP
/// (an input to its symbol, a bypass pin to its pin_data) is held by a
/// capacitor; a logic input with only a capacitor is not.
#[test]
fn a_floating_input_is_found() {
    let p = Pair::rp2040();
    p.ok(&["layout"]);
    let clean = findings_of(&p, "mitayi", "sch_input_floating");
    assert!(clean.is_empty(), "the RP2040 is clean: {clean:?}");
    add_part(
        &p,
        "buf1",
        "U90",
        &[
            ("1", "A", "input", "left"),
            ("2", "Y", "output", "right"),
            ("3", "VCC", "power_in", "left"),
            ("4", "GND", "power_in", "left"),
            ("5", "B", "input", "left"),
            ("6", "C", "input", "left"),
        ],
        "ic",
        json!({}),
    );
    p.ok(&["connect", "mitayi/u90/3", "rail:v3v3"]);
    p.ok(&["connect", "mitayi/u90/4", "rail:gnd"]);
    // A sits on a net with only a series resistor that leads nowhere: no
    // driver, no pull.
    p.ok(&[
        "component",
        "add",
        "mitayi",
        "--of",
        "r_10k",
        "--id",
        "r90",
        "--refdes",
        "R90",
    ]);
    net_of(&p, "FLOAT", &["u90/1", "r90/1"]);
    net_of(&p, "NOWHERE", &["r90/2"]);
    // C holds a logic input with only a capacitor to ground: still
    // floating (a capacitor holds only an analog, bypass or reference pin).
    p.ok(&[
        "component",
        "add",
        "mitayi",
        "--of",
        "c_0_1uf",
        "--id",
        "c90",
        "--refdes",
        "C90",
    ]);
    net_of(&p, "CAPPED", &["u90/6", "c90/1"]);
    p.ok(&["connect", "mitayi/c90/2", "rail:gnd"]);
    p.ok(&["layout"]);
    let f = findings_of(&p, "mitayi", "sch_input_floating");
    let refs = refs_of(&f);
    assert!(refs.contains(&"u90/1".to_owned()), "A: {f:?}");
    assert!(refs.contains(&"u90/5".to_owned()), "B, no net: {f:?}");
    assert!(
        refs.contains(&"u90/6".to_owned()),
        "C, a capacitor alone: {f:?}"
    );
    let e = p.fails(&["check"], "check_failed", 1);
    let in_check: Vec<&Value> = e["details"]["report"]["schematic"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|x| x["code"] == "sch_input_floating")
        .collect();
    assert_eq!(in_check.len(), 2, "A and C: B's no net is ERC's: {e}");
    assert_eq!(in_check[0]["severity"], "error");
}

/// ryueda 18.E Task 11: a supply pin's capacitors to ground, near it,
/// counted against the library component's `decoupling` (default one per
/// supply pin on the net).
#[test]
fn decoupling_is_counted_against_the_parts_spec() {
    let p = Pair::rp2040();
    p.ok(&["layout"]);
    let before = findings_of(&p, "mitayi", "sch_decoupling_missing").len();
    p.ok(&[
        "libcomp",
        "edit",
        "rp2040_rp2040",
        "--param",
        "decoupling=40x100nF+2x47uF",
    ]);
    p.ok(&["layout"]);
    let f = findings_of(&p, "mitayi", "sch_decoupling_missing");
    assert!(f.len() > before, "{f:?}");
    let on_3v3 = f
        .iter()
        .find(|x| {
            x["details"]["want"]
                .as_str()
                .is_some_and(|w| w.contains("40x100nF"))
        })
        .unwrap_or_else(|| panic!("{f:?}"));
    assert!(
        on_3v3["refs"][0].as_str().unwrap().starts_with("u3"),
        "{on_3v3}"
    );
    assert!(on_3v3["details"]["found"].as_str().is_some(), "{on_3v3}");
    // A spec that doesn't read is the library component's fault, not a
    // finding.
    p.fails(
        &[
            "libcomp",
            "edit",
            "rp2040_rp2040",
            "--param",
            "decoupling=lots",
        ],
        "parameter_invalid",
        1,
    );
}

/// The review of #1929: a pin-data fault already in a library
/// component's file (a KiCad import's `decoupling` field, say) refuses no
/// unrelated edit; a fault the edit adds still does.
#[test]
fn a_libcomp_edit_refuses_only_the_faults_it_adds() {
    let p = Pair::rp2040();
    let rel = "board/library/components/rp2040_rp2040.json";
    let mut c: Value =
        serde_json::from_str(&fs::read_to_string(p.direct.join(rel)).unwrap()).unwrap();
    c["parameters"] = json!({"decoupling": "lots"});
    p.write(rel, &ryueda::canonical::to_string(&c));
    let edited = p.ok(&[
        "libcomp",
        "edit",
        "rp2040_rp2040",
        "--description",
        "RP2040 microcontroller",
    ]);
    assert_eq!(
        edited["libcomp"]["parameters"]["decoupling"], "lots",
        "{edited}"
    );
    p.fails(
        &[
            "libcomp",
            "edit",
            "rp2040_rp2040",
            "--param",
            "decoupling=more",
        ],
        "parameter_invalid",
        1,
    );
}

/// ryueda 18.E Task 12: an open-collector net with no pull-up, and a
/// reset pin (by pin_data's role, else by name) with neither pull nor
/// driver.
#[test]
fn a_missing_pull_is_found() {
    let p = Pair::rp2040();
    add_part(
        &p,
        "oc1",
        "U91",
        &[
            ("1", "INT", "open_collector", "right"),
            ("2", "NRST", "input", "left"),
            ("3", "VCC", "power_in", "left"),
            ("4", "GND", "power_in", "left"),
        ],
        "ic",
        json!({}),
    );
    p.ok(&["connect", "mitayi/u91/3", "rail:v3v3"]);
    p.ok(&["connect", "mitayi/u91/4", "rail:gnd"]);
    p.ok(&[
        "component",
        "add",
        "mitayi",
        "--of",
        "c_0_1uf",
        "--id",
        "c91",
        "--refdes",
        "C91",
    ]);
    net_of(&p, "INT", &["u91/1"]);
    net_of(&p, "NRST", &["u91/2", "c91/1"]);
    p.ok(&["connect", "mitayi/c91/2", "rail:gnd"]);
    p.ok(&["layout"]);
    let f = findings_of(&p, "mitayi", "sch_pull_missing");
    let msgs: Vec<&str> = f.iter().map(|x| x["message"].as_str().unwrap()).collect();
    assert!(
        msgs.iter()
            .any(|m| m.contains("INT") && m.contains("pull-up")),
        "{msgs:?}"
    );
    assert!(msgs.iter().any(|m| m.contains("NRST")), "{msgs:?}");
    // A resistor to ground is a pull-down, not a pull-up: INT is still
    // missing one (the review of #1929).
    p.ok(&[
        "component",
        "add",
        "mitayi",
        "--of",
        "r_10k",
        "--id",
        "r92",
        "--refdes",
        "R92",
    ]);
    p.ok(&["connect", "mitayi/r92/1", "INT"]);
    p.ok(&["connect", "mitayi/r92/2", "rail:gnd"]);
    p.ok(&["layout"]);
    let f = findings_of(&p, "mitayi", "sch_pull_missing");
    assert!(
        f.iter().any(|x| {
            let m = x["message"].as_str().unwrap();
            m.contains("INT") && m.contains("pull-up")
        }),
        "a pull-down passed as a pull-up: {f:?}"
    );
    // A pull-up clears INT.
    p.ok(&[
        "component",
        "add",
        "mitayi",
        "--of",
        "r_10k",
        "--id",
        "r91",
        "--refdes",
        "R91",
    ]);
    p.ok(&["connect", "mitayi/r91/1", "INT"]);
    p.ok(&["connect", "mitayi/r91/2", "rail:v3v3"]);
    p.ok(&["layout"]);
    let f = findings_of(&p, "mitayi", "sch_pull_missing");
    assert!(
        !f.iter()
            .any(|x| x["message"].as_str().unwrap().contains("INT")),
        "{f:?}"
    );
    assert!(
        f.iter()
            .any(|x| x["message"].as_str().unwrap().contains("NRST")),
        "{f:?}"
    );
}

/// ryueda 18.E (Task 11, the coxswain's review): a net's capacitors are
/// pooled among the parts it supplies, and each counts once: two ICs on
/// one net with one capacitor between them is one finding.
#[test]
fn decoupling_is_pooled_per_net() {
    let p = Pair::rp2040();
    for r in ["U92", "U93"] {
        add_part(
            &p,
            &format!("ic_{}", r.to_lowercase()),
            r,
            &[
                ("1", "VCC", "power_in", "left"),
                ("2", "GND", "power_in", "left"),
            ],
            "ic",
            json!({}),
        );
        p.ok(&[
            "connect",
            &format!("mitayi/{}/2", r.to_lowercase()),
            "rail:gnd",
        ]);
    }
    p.ok(&[
        "component",
        "add",
        "mitayi",
        "--of",
        "c_0_1uf",
        "--id",
        "c92",
        "--refdes",
        "C92",
    ]);
    net_of(&p, "VX", &["u92/1", "u93/1", "c92/1"]);
    p.ok(&["connect", "mitayi/c92/2", "rail:gnd"]);
    p.ok(&["layout"]);
    let on_vx = |p: &Pair| -> Vec<Value> {
        findings_of(p, "mitayi", "sch_decoupling_missing")
            .into_iter()
            .filter(|f| f["message"].as_str().unwrap().contains("VX"))
            .collect()
    };
    let f = on_vx(&p);
    assert_eq!(f.len(), 1, "one capacitor for two parts: {f:?}");
    assert_eq!(f[0]["refs"][0], "u93", "{f:?}");
    assert_eq!(f[0]["details"]["found"], "0 of 1", "{f:?}");
    // A second capacitor covers both.
    p.ok(&[
        "component",
        "add",
        "mitayi",
        "--of",
        "c_0_1uf",
        "--id",
        "c93",
        "--refdes",
        "C93",
    ]);
    p.ok(&["connect", "mitayi/c93/1", "VX"]);
    p.ok(&["connect", "mitayi/c93/2", "rail:gnd"]);
    p.ok(&["layout"]);
    assert!(on_vx(&p).is_empty());
}

/// A WS2812 on VBUS (5 V), its data in on net LED_DATA with the RP2040's
/// GPIO2 (U3/4; ryueda 18.E, #1589's case).
fn ws2812(p: &Pair) {
    add_part(
        p,
        "ws2812b",
        "D90",
        &[
            ("1", "VDD", "power_in", "left"),
            ("2", "DOUT", "output", "right"),
            ("3", "GND", "power_in", "left"),
            ("4", "DIN", "input", "left"),
        ],
        "led",
        json!({}),
    );
    p.ok(&["connect", "mitayi/d90/1", "rail:vbus"]);
    p.ok(&["connect", "mitayi/d90/3", "rail:gnd"]);
    p.ok(&["disconnect", "mitayi/u3/4"]);
    net_of(p, "LED_DATA", &["u3/4", "d90/4"]);
    p.ok(&["nc", "mitayi/d90/2"]);
}

/// ryueda 18.E Task 13: an output driving an input whose domain it
/// doesn't reach, judged where both levels are known; with the input's
/// VIH in pin_data, against that.
#[test]
fn a_level_mismatch_is_found_where_both_levels_are_known() {
    let p = Pair::rp2040();
    // Laid out first, so the next layout places only the LED: the RP2040
    // laid out whole with it takes the engine a minute in a debug build.
    p.ok(&["layout"]);
    ws2812(&p);
    p.ok(&["layout"]);
    let f = findings_of(&p, "mitayi", "sch_level_mismatch");
    assert_eq!(f.len(), 1, "{f:?}");
    assert_eq!(f[0]["refs"][0], "d90", "{f:?}");
    assert_eq!(f[0]["details"]["driver_level"], "3.3 V");
    assert_eq!(f[0]["details"]["input_level"], "5 V");
    // A VIH the 3.3 V drive clears (by 10%) matches.
    p.ok(&["libcomp", "edit", "ws2812b", "--pin-data", "DIN=vih:2.6V"]);
    p.ok(&["layout"]);
    assert!(findings_of(&p, "mitayi", "sch_level_mismatch").is_empty());
    // The WS2812's 0.7 VDD doesn't.
    p.ok(&["libcomp", "edit", "ws2812b", "--pin-data", "DIN=vih:3.5V"]);
    p.ok(&["layout"]);
    let f = findings_of(&p, "mitayi", "sch_level_mismatch");
    assert_eq!(f[0]["details"]["input_level"], "3.5 V", "{f:?}");
    // On +3V3 with no VIH the same LED matches.
    p.ok(&["libcomp", "edit", "ws2812b", "--unset-pin-data", "DIN"]);
    p.ok(&["connect", "mitayi/d90/1", "rail:v3v3"]);
    p.ok(&["layout"]);
    assert!(findings_of(&p, "mitayi", "sch_level_mismatch").is_empty());
}

/// ryueda 18.E Task 14: a net's level above an input's tolerance
/// (pin_data) or its domain's voltage plus 0.3 V; a 5 V tolerant pin is
/// fine.
#[test]
fn an_input_above_its_limit_is_found() {
    let p = Pair::rp2040();
    p.ok(&["layout"]);
    let clean = findings_of(&p, "mitayi", "sch_input_overvoltage");
    assert!(clean.is_empty(), "the RP2040 is clean: {clean:?}");
    add_part(
        &p,
        "buf2",
        "U94",
        &[
            ("1", "A", "input", "left"),
            ("2", "VCC", "power_in", "left"),
            ("3", "GND", "power_in", "left"),
        ],
        "ic",
        json!({}),
    );
    p.ok(&["connect", "mitayi/u94/2", "rail:v3v3"]);
    p.ok(&["connect", "mitayi/u94/3", "rail:gnd"]);
    p.ok(&["connect", "mitayi/u94/1", "rail:vbus"]);
    p.ok(&["layout"]);
    let f = findings_of(&p, "mitayi", "sch_input_overvoltage");
    assert_eq!(f.len(), 1, "{f:?}");
    assert_eq!(
        (
            f[0]["details"]["level"].as_str(),
            f[0]["details"]["limit"].as_str()
        ),
        (Some("5 V"), Some("3.6 V")),
        "{f:?}"
    );
    assert_eq!(f[0]["refs"][1], "u94/1", "{f:?}");
    p.ok(&["libcomp", "edit", "buf2", "--pin-data", "A=tolerant:5.5V"]);
    p.ok(&["layout"]);
    assert!(findings_of(&p, "mitayi", "sch_input_overvoltage").is_empty());
}

/// ryueda 18.E Task 15: a capacitor rated under 1.5x the voltage across
/// it, and a resistor between two rails dissipating more than half its
/// rating. Parts with no rating aren't judged.
#[test]
fn ratings_are_held_to_their_margins() {
    let p = Pair::rp2040();
    p.ok(&["layout"]);
    assert!(findings_of(&p, "mitayi", "sch_cap_rating").is_empty());
    assert!(findings_of(&p, "mitayi", "sch_resistor_power").is_empty());
    let two = [
        ("1", "1", "passive", "left"),
        ("2", "2", "passive", "right"),
    ];
    add_part(
        &p,
        "c63v",
        "C91",
        &two,
        "capacitor",
        json!({"capacitance": "10 uF", "voltage_rating": "6.3 V"}),
    );
    add_part(
        &p,
        "c16v",
        "C92",
        &two,
        "capacitor",
        json!({"capacitance": "10 uF", "voltage_rating": "16 V"}),
    );
    add_part(
        &p,
        "r100",
        "R91",
        &two,
        "resistor",
        json!({"resistance": "100 Ohm", "power_rating": "62.5 mW"}),
    );
    add_part(
        &p,
        "r10k2",
        "R92",
        &two,
        "resistor",
        json!({"resistance": "10 kOhm", "power_rating": "62.5 mW"}),
    );
    for r in ["c91", "c92", "r91", "r92"] {
        p.ok(&["connect", &format!("mitayi/{r}/1"), "rail:vbus"]);
        p.ok(&["connect", &format!("mitayi/{r}/2"), "rail:gnd"]);
    }
    p.ok(&["layout"]);
    let c = findings_of(&p, "mitayi", "sch_cap_rating");
    assert_eq!(c.len(), 1, "{c:?}");
    assert_eq!(c[0]["refs"][0], "c91", "{c:?}");
    assert_eq!(
        (
            c[0]["details"]["across"].as_str(),
            c[0]["details"]["rating"].as_str()
        ),
        (Some("5 V"), Some("6.3 V"))
    );
    let r = findings_of(&p, "mitayi", "sch_resistor_power");
    assert_eq!(r.len(), 1, "{r:?}");
    assert_eq!(r[0]["refs"][0], "r91", "{r:?}");
    assert_eq!(
        r[0]["details"]["dissipates"].as_str(),
        Some("250 mW"),
        "{r:?}"
    );
}

/// ryueda 18.E Task 16: a regulator's input rail above its
/// max_input_voltage.
#[test]
fn a_regulator_input_above_its_maximum_is_found() {
    let p = Pair::rp2040();
    p.ok(&["layout"]);
    assert!(findings_of(&p, "mitayi", "sch_regulator_input").is_empty());
    let pins = [
        ("1", "VIN", "power_in", "left"),
        ("2", "GND", "power_in", "left"),
        ("3", "VOUT", "power_out", "right"),
    ];
    add_part(
        &p,
        "ldo36",
        "U95",
        &pins,
        "regulator",
        json!({"max_input_voltage": "3.6 V"}),
    );
    add_part(
        &p,
        "ldo6",
        "U96",
        &pins,
        "regulator",
        json!({"max_input_voltage": "6 V"}),
    );
    for u in ["u95", "u96"] {
        p.ok(&["connect", &format!("mitayi/{u}/1"), "rail:vbus"]);
        p.ok(&["connect", &format!("mitayi/{u}/2"), "rail:gnd"]);
    }
    p.ok(&["layout"]);
    let f = findings_of(&p, "mitayi", "sch_regulator_input");
    assert_eq!(f.len(), 1, "{f:?}");
    assert_eq!(f[0]["refs"][0], "u95", "{f:?}");
    assert_eq!(f[0]["severity"], "error");
    assert_eq!(
        (
            f[0]["details"]["level"].as_str(),
            f[0]["details"]["max"].as_str()
        ),
        (Some("5 V"), Some("3.6 V"))
    );
}

/// ryueda 18.E Task 17: a signal net leaving through an external
/// connector (USB, or tagged external) with neither an ESD part (tvs, or
/// a diode to a rail) nor a series element before its first active pin.
/// An untagged header isn't judged.
#[test]
fn a_connector_signal_without_protection_is_found() {
    let p = Pair::rp2040();
    p.ok(&["layout"]);
    add_part(
        &p,
        "hdr2",
        "J91",
        &[
            ("1", "SIG", "passive", "left"),
            ("2", "GND", "passive", "left"),
        ],
        "connector",
        json!({}),
    );
    p.ok(&["connect", "mitayi/j91/2", "rail:gnd"]);
    // Straight into the RP2040's GPIO8 (U3/11): unprotected once external.
    p.ok(&["disconnect", "mitayi/u3/11"]);
    net_of(&p, "J91_SIG", &["u3/11", "j91/1"]);
    p.ok(&["layout"]);
    let ours = |p: &Pair| -> Vec<Value> {
        findings_of(p, "mitayi", "sch_connector_unprotected")
            .into_iter()
            .filter(|x| x["details"]["connector"] == "J91")
            .collect()
    };
    assert!(ours(&p).is_empty(), "a header between boards");
    p.ok(&["tag", "J91", "--block", "mitayi", "--add", "external"]);
    p.ok(&["layout"]);
    let f = ours(&p);
    assert_eq!(f.len(), 1, "{f:?}");
    assert_eq!(f[0]["details"]["pin"], "SIG");
    assert_eq!(f[0]["refs"][1], "j91/1", "{f:?}");
    // A TVS from it to ground protects it.
    add_part(
        &p,
        "tvs1",
        "D91",
        &[
            ("1", "K", "passive", "left"),
            ("2", "A", "passive", "right"),
        ],
        "tvs",
        json!({}),
    );
    p.ok(&["connect", "mitayi/d91/1", "J91_SIG"]);
    p.ok(&["connect", "mitayi/d91/2", "rail:gnd"]);
    p.ok(&["layout"]);
    assert!(ours(&p).is_empty());
}

/// ryueda 18.E Task 18: off by default; on, a rail, reset or SWD net with
/// no test point (category test_point, or a footprint-only part) is
/// found.
#[test]
fn test_points_are_asked_for_when_the_rule_is_on() {
    let p = Pair::rp2040();
    p.ok(&["layout"]);
    assert!(findings_of(&p, "mitayi", "sch_testpoint_missing").is_empty());
    p.ok(&[
        "lint",
        "configure",
        "--severity",
        "sch_testpoint_missing=warning",
    ]);
    p.ok(&["layout"]);
    let f = findings_of(&p, "mitayi", "sch_testpoint_missing");
    let nets: Vec<&str> = f
        .iter()
        .filter_map(|x| x["details"]["net"].as_str())
        .collect();
    assert!(nets.contains(&"+3V3"), "{nets:?}");
    assert!(
        nets.contains(&"SWCLK") && nets.contains(&"SWDIO"),
        "{nets:?}"
    );
    assert!(!nets.contains(&"GND"), "{nets:?}");
    // A test point on +3V3 answers it.
    add_part(
        &p,
        "tp1",
        "TP91",
        &[("1", "1", "passive", "left")],
        "test_point",
        json!({}),
    );
    p.ok(&["connect", "mitayi/tp91/1", "rail:v3v3"]);
    p.ok(&["layout"]);
    let f = findings_of(&p, "mitayi", "sch_testpoint_missing");
    assert!(f.iter().all(|x| x["details"]["net"] != "+3V3"), "{f:?}");
}

/// ryueda 18.E Task 17's scope (the coxswain's review): a connector that
/// is neither USB nor tagged external is never judged, however bare its
/// signal net; review's connector_esd reads the same scope.
#[test]
fn an_untagged_non_usb_connector_is_not_judged() {
    let p = Pair::rp2040();
    p.ok(&["layout"]);
    add_part(
        &p,
        "hdr3",
        "J92",
        &[
            ("1", "SIG", "passive", "left"),
            ("2", "GND", "passive", "left"),
        ],
        "connector",
        json!({}),
    );
    p.ok(&["connect", "mitayi/j92/2", "rail:gnd"]);
    p.ok(&["disconnect", "mitayi/u3/11"]);
    net_of(&p, "J92_SIG", &["u3/11", "j92/1"]);
    p.ok(&["layout"]);
    let f = findings_of(&p, "mitayi", "sch_connector_unprotected");
    assert!(
        f.iter().all(|x| x["details"]["connector"] != "J92"),
        "{f:?}"
    );
    // The RP2040's own headers (J1, J3, J4, J5) aren't either: only J2's
    // CC pins, USB, are found.
    let conns: std::collections::BTreeSet<&str> = f
        .iter()
        .filter_map(|x| x["details"]["connector"].as_str())
        .collect();
    assert_eq!(conns, ["J2"].into_iter().collect(), "{f:?}");
}

/// ryueda 18.E Task 19: naming.rail and naming.prefixes in
/// standards.json, set by `standards set` and refused when they don't
/// read; a file using them is format 2.
#[test]
fn naming_is_part_of_the_standards() {
    let p = Pair::rp2040();
    let s = p.ok(&["standards"]);
    assert_eq!(s["standards"]["naming"]["rail"], r"^\+?\d+V\d*$", "{s}");
    assert_eq!(s["standards"]["naming"]["prefixes"]["resistor"], "R");
    p.ok(&["standards", "set", r#"{"naming":{"rail":"^VCC_.*$"}}"#]);
    let s = p.ok(&["standards"]);
    assert_eq!(s["standards"]["naming"]["rail"], "^VCC_.*$");
    assert_eq!(
        s["standards"]["naming"]["prefixes"]["capacitor"], "C",
        "a field left out keeps its default"
    );
    let file = fs::read_to_string(p.direct.join("board/library/standards.json")).unwrap();
    assert!(file.contains("\"format\": 2"), "{file}");
    p.fails(
        &["standards", "set", r#"{"naming":{"rail":"("}}"#],
        "standards_invalid",
        1,
    );
}

/// ryueda 18.E Task 20: an active-low name not in the standard's form, a
/// rail not matching naming.rail, a designator prefix not its category's.
#[test]
fn names_are_held_to_the_standard() {
    let p = Pair::rp2040();
    p.ok(&["layout"]);
    let base = findings_of(&p, "mitayi", "sch_name_convention");
    // A resistor called X91, and a net written RESET_N where the standard
    // is overline.
    add_part(
        &p,
        "r10k3",
        "X91",
        &[
            ("1", "1", "passive", "left"),
            ("2", "2", "passive", "right"),
        ],
        "resistor",
        json!({"resistance": "10 kOhm"}),
    );
    p.ok(&["connect", "mitayi/x91/1", "rail:v3v3"]);
    net_of(&p, "RESET_N", &["x91/2"]);
    p.ok(&["layout"]);
    let f = findings_of(&p, "mitayi", "sch_name_convention");
    let kinds: Vec<&str> = f
        .iter()
        .filter_map(|x| x["details"]["kind"].as_str())
        .collect();
    assert!(
        f.iter()
            .any(|x| x["details"]["kind"] == "prefix" && x["details"]["want"] == "R"),
        "{f:?}"
    );
    assert!(
        f.iter()
            .any(|x| x["details"]["kind"] == "active_low" && x["details"]["want"] == "~{RESET}"),
        "{f:?}"
    );
    assert_eq!(f.len(), base.len() + 2, "{kinds:?}");
    // The fixture's rails (+3V3, +1V1, VBUS, VSYS, GND): VBUS and VSYS
    // don't match the default naming.rail; a project's standard admits
    // them.
    assert!(
        base.iter()
            .any(|x| x["details"]["kind"] == "rail" && x["details"]["name"] == "VBUS"),
        "{base:?}"
    );
    p.ok(&[
        "standards",
        "set",
        r#"{"naming":{"rail":"^(\\+?\\d+V\\d*|VBUS|VSYS)$"}}"#,
    ]);
    p.ok(&["layout"]);
    let f = findings_of(&p, "mitayi", "sch_name_convention");
    assert!(f.iter().all(|x| x["details"]["kind"] != "rail"), "{f:?}");
}

/// ryueda 18.E Task 21: a part with one maker's part and no alternates is
/// single source; a generic part (no mpn) isn't judged; `check` doesn't
/// carry the code (supply's own findings are in its supply section).
#[test]
fn single_source_parts_are_found_while_designing() {
    let p = Pair::rp2040();
    p.ok(&["layout"]);
    add_part(
        &p,
        "flash2",
        "U97",
        &[
            ("1", "VCC", "power_in", "left"),
            ("2", "GND", "power_in", "left"),
        ],
        "ic",
        json!({}),
    );
    p.ok(&[
        "libcomp",
        "edit",
        "flash2",
        "--manufacturer",
        "Winbond",
        "--mpn",
        "W25Q16JVSSIQ",
    ]);
    p.ok(&["connect", "mitayi/u97/1", "rail:v3v3"]);
    p.ok(&["connect", "mitayi/u97/2", "rail:gnd"]);
    p.ok(&["layout"]);
    let lc = "lib/self/libcomp/flash2";
    let f = findings_of(&p, "mitayi", "sch_part_sourcing");
    let ours: Vec<_> = f.iter().filter(|x| x["details"]["libcomp"] == lc).collect();
    assert_eq!(ours.len(), 1, "{f:?}");
    assert_eq!(ours[0]["details"]["kind"], "single_source");
    let (_, check) = p.both_in("board", &["check"]);
    assert!(
        !check.to_string().contains("sch_part_sourcing"),
        "check doesn't carry sch_part_sourcing"
    );
    p.ok(&[
        "libcomp",
        "edit",
        "flash2",
        "--alternate",
        "GigaDevice:GD25Q16CSIG",
    ]);
    p.ok(&["layout"]);
    let f = findings_of(&p, "mitayi", "sch_part_sourcing");
    assert!(f.iter().all(|x| x["details"]["libcomp"] != lc), "{f:?}");
}

/// ryueda 18.E Task 22: review's four built-in checks answer to the
/// correctness rules; --explain names the review code each answers to.
#[test]
fn the_review_checks_answer_to_the_correctness_rules() {
    let p = Pair::rp2040();
    for (sch, review) in [
        ("sch_decoupling_missing", "review_regulator_caps"),
        ("sch_connector_unprotected", "review_connector_esd"),
        ("sch_input_floating", "review_unused_input"),
        ("sch_pull_missing", "review_bus_pullup"),
    ] {
        let e = p.ok(&["lint", "--explain", sch]);
        assert_eq!(e["rule"]["review"], json!([review]), "{e}");
    }
    let e = p.ok(&["lint", "--explain", "sch_level_mismatch"]);
    assert!(e["rule"].get("review").is_none(), "{e}");
}

/// #1589's case end to end: the RP2040's GPIO into a 5 V WS2812's DIN is
/// a level mismatch; a 74AHCT1G125 between them on 5 V answers it; the
/// same shifter DNP'd doesn't (one DNP: the tag, the parameter alike).
#[test]
fn the_ws2812_case() {
    let p = Pair::rp2040();
    // Laid out first: the engine lays the RP2040 out whole in a minute in
    // a debug build (as a_level_mismatch_is_found_where_both_levels_are_known).
    p.ok(&["layout"]);
    ws2812(&p);
    p.ok(&["layout"]);
    let f = findings_of(&p, "mitayi", "sch_level_mismatch");
    assert_eq!(f.len(), 1, "{f:?}");
    assert_eq!(f[0]["details"]["driver_level"], "3.3 V");
    assert_eq!(f[0]["details"]["input_level"], "5 V");
    // A shifter: A on LED_DATA from GPIO2, Y into DIN, powered from VBUS.
    add_part(
        &p,
        "ahct125",
        "U97",
        &[
            ("1", "A", "input", "left"),
            ("2", "Y", "output", "right"),
            ("3", "VCC", "power_in", "left"),
            ("4", "GND", "power_in", "left"),
            ("5", "~{OE}", "input", "left"),
        ],
        "ic",
        json!({}),
    );
    p.ok(&[
        "libcomp",
        "edit",
        "ahct125",
        "--pin-data",
        "A=tolerant:5.5V,vih:2V",
        "--pin-data",
        "Y=domain:VCC",
    ]);
    p.ok(&["disconnect", "mitayi/d90/4"]);
    p.ok(&["connect", "mitayi/u97/1", "LED_DATA"]);
    net_of(&p, "LED_5V", &["u97/2", "d90/4"]);
    p.ok(&["connect", "mitayi/u97/3", "rail:vbus"]);
    p.ok(&["connect", "mitayi/u97/4", "rail:gnd"]);
    p.ok(&["connect", "mitayi/u97/5", "rail:gnd"]);
    p.ok(&["layout"]);
    let f = findings_of(&p, "mitayi", "sch_level_mismatch");
    assert!(f.is_empty(), "the shifter answers it: {f:?}");
    p.ok(&["tag", "U97", "--block", "mitayi", "--add", "dnp"]);
    p.ok(&["layout"]);
    // The DNP'd shifter is never electrically present: LED_5V has no
    // driver, so DIN is floating, not mismatched.
    let floating = findings_of(&p, "mitayi", "sch_input_floating");
    assert_eq!(
        floating.iter().filter(|f| f["refs"][0] == "d90").count(),
        1,
        "{floating:?}"
    );
    let f = findings_of(&p, "mitayi", "sch_level_mismatch");
    assert!(f.is_empty(), "{f:?}");
}

/// A result without the `resolved` map ryueda 15.D answers beside it.
fn unresolved(mut v: Value) -> Value {
    if let Some(o) = v.as_object_mut() {
        o.remove("resolved");
    }
    v
}

/// The breakout with its board `main`: design `board`, root block
/// `breakout` (J1, U2, C2, C3, R1, R2), the sensor placed as `s1`.
fn breakout_with_main() -> Pair {
    let p = Pair::breakout();
    p.ok(&[
        "board", "create", "Main", "--design", "board", "--rect", "30,20", "--id", "main",
    ]);
    p
}

/// The buck with both datasheets on its 47k resistor (R1), written
/// both ways by `libcomp edit --datasheet` and `--maker-datasheet`.
fn buck_with_datasheets(env: &[(&str, &str)]) -> Pair {
    let p = Pair::buck_board_with_env(env);
    p.ok(&[
        "libcomp",
        "edit",
        "r_47k",
        "--datasheet",
        "https://dist.example/r.pdf",
        "--maker-datasheet",
        "https://maker.example/r.pdf",
    ]);
    p
}

#[test]
fn a_non_canonical_ref_is_answered_as_resolved() {
    let p = breakout_with_main();
    // The form a command reads is answered without `resolved`.
    let canonical = p.ok(&["component", "show", "breakout/r1"]);
    assert!(canonical.get("resolved").is_none(), "{canonical}");
    // Any other is answered with what it was read as.
    let v = p.ok(&["component", "show", "R1"]);
    assert_eq!(v["resolved"], json!({"R1": "breakout/r1"}), "{v}");
    assert_eq!(unresolved(v), canonical);
}

#[test]
fn component_show_takes_every_form() {
    let p = breakout_with_main();
    let want = p.ok(&["component", "show", "breakout/r1"]);
    for given in ["board:r1", "main:R1", "R1", "breakout/R1"] {
        let v = p.ok(&["component", "show", given]);
        assert_eq!(v["resolved"][given], "breakout/r1", "{given}: {v}");
        assert_eq!(unresolved(v), want, "{given}");
    }
    // A component of a placed block, by its occurrence.
    let u1 = p.ok(&["component", "show", "board:s1/u1"]);
    assert_eq!(u1["resolved"]["board:s1/u1"], "sensor/u1", "{u1}");
    // A form of nothing names the forms.
    let e = p.fails(&["component", "show", "R9"], "not_found", 1);
    assert!(
        e["message"]
            .as_str()
            .unwrap()
            .contains("its designator alone"),
        "{e}"
    );
}

#[test]
fn connect_takes_a_refdes_pin_and_a_net_by_name() {
    let p = breakout_with_main();
    p.ok(&["disconnect", "R1/1"]);
    p.ok(&["disconnect", "breakout/r1/2"]);
    let v = p.ok(&["connect", "board:r1/1", "breakout/SDA"]);
    assert_eq!(v["resolved"]["board:r1/1"], "breakout/r1/1", "{v}");
    // A rail by its name alone.
    p.ok(&["connect", "R1/2", "3V3"]);
    let r1 = p.ok(&["component", "show", "breakout/r1"]);
    let text = r1.to_string();
    assert!(text.contains("breakout/sda"), "{r1}");
    assert!(text.contains("v3v3"), "{r1}");
}

#[test]
fn rail_show_takes_rail_by_name() {
    let p = breakout_with_main();
    for given in ["3V3", "v3v3", "rail:3V3", "breakout/rail:3V3"] {
        let v = p.ok(&["rail", "edit", given, "--name", "3V3", "--dry-run"]);
        assert!(v.to_string().contains("v3v3"), "{given}: {v}");
    }
}

#[test]
fn place_instructions_take_a_refdes() {
    let p = breakout_with_main();
    p.ok(&["place", "breakout", "beside board:r1 breakout/J1 right"]);
    let list = p.ok(&["place", "breakout", "--list"]);
    assert_eq!(
        list["instructions"][0]["refs"],
        json!(["breakout/j1", "breakout/r1"]),
        "{list}"
    );
}

#[test]
fn board_route_takes_a_net_by_any_spelling() {
    let p = breakout_with_main();
    p.ok(&["board", "place", "main", "R1", "--at", "10,10"]);
    p.ok(&["board", "place", "main", "R2", "--at", "14,10"]);
    let route = |net: &str| {
        p.ok(&[
            "board",
            "route",
            "main",
            "--net",
            net,
            "--from",
            "R1/2",
            "--to",
            "R2/2",
            "--layer",
            "top",
            "--dry-run",
        ])
    };
    let want = route("rail:v3v3");
    for given in ["rail:3V3", "3V3", "rail/v3v3", "breakout/rail:3V3"] {
        let v = route(given);
        assert_eq!(unresolved(v.clone()), want, "{given}: {v}");
    }
    // An ID in another case is read, with a warning naming its spelling.
    let (code, v) = p.both_in(
        "board",
        &[
            "board",
            "route",
            "main",
            "--net",
            "rail:V3V3",
            "--from",
            "R1/2",
            "--to",
            "R2/2",
            "--layer",
            "top",
            "--dry-run",
        ],
    );
    assert_eq!(code, 0, "{v}");
    let mut r = unresolved(v["result"].clone());
    let w = r.as_object_mut().unwrap().remove("warnings").unwrap();
    assert_eq!(w[0]["code"], "ref_spelling", "{v}");
    assert_eq!(w[0]["details"]["canonical"], "rail:v3v3", "{v}");
    assert_eq!(r, want);
    // A block's net by its block reference.
    let sda = p.ok(&["board", "rules", "explain", "main", "net:sda"]);
    for given in ["breakout/sda", "breakout/SDA", "SDA"] {
        let v = p.ok(&["board", "rules", "explain", "main", given]);
        assert_eq!(v["items"][0]["net"], sda["items"][0]["net"], "{given}: {v}");
    }
}

#[test]
fn board_rules_scope_takes_a_refdes_and_a_net_name() {
    let p = breakout_with_main();
    p.ok(&["board", "place", "main", "R1", "--at", "10,10"]);
    let want = p.ok(&["board", "rules", "explain", "main", "R1/2"]);
    for given in ["board:r1/2", "breakout/r1/2", "breakout/R1/2"] {
        let v = p.ok(&["board", "rules", "explain", "main", given]);
        assert_eq!(v["resolved"][given], "main:R1/2", "{given}: {v}");
        assert_eq!(unresolved(v), want, "{given}");
    }
    let v = p.ok(&["board", "rules", "explain", "main", "board:r1/2", "SDA"]);
    assert_eq!(v["items"][0]["reference"], "main:R1/2", "{v}");
    assert_eq!(v["items"][1]["net"], "sda", "{v}");
    // A part by its occurrence.
    let d = p.ok(&["board", "describe", "main", "--ref", "board:r1"]);
    assert_eq!(d["resolved"]["board:r1"], "main:R1", "{d}");
}

#[test]
fn review_record_ref_unchanged() {
    let p = breakout_with_main();
    p.ok(&["review", "record", "add", "--id", "r1"]);
    let finding = |r: &str| {
        vec![
            "review".to_owned(),
            "record".into(),
            "finding".into(),
            "r1".into(),
            "--code".into(),
            "review_divider_ratio".into(),
            "--severity".into(),
            "error".into(),
            "--ref".into(),
            r.into(),
            "--message".into(),
            "a second look".into(),
            "--dry-run".into(),
        ]
    };
    let run = |r: &str| {
        let a = finding(r);
        let a: Vec<&str> = a.iter().map(String::as_str).collect();
        p.ok(&a)
    };
    // Every printed form is taken; a board's and a block's as before.
    for given in [
        "breakout/r1",
        "main:R1/2",
        "R1",
        "board:r1/2",
        "breakout/SDA",
    ] {
        run(given);
    }
    let a = finding("R99");
    let a: Vec<&str> = a.iter().map(String::as_str).collect();
    p.fails(&a, "ref_unresolved", 1);
}

/// Every string a command printed under a key that names an object
/// (`refs`, `reference`, `pin`, `ref`), with where it was printed.
fn printed_refs(v: &Value, at: &str, out: &mut Vec<(String, String)>) {
    match v {
        Value::Object(o) => {
            for (k, x) in o {
                match (k.as_str(), x) {
                    ("refs", Value::Array(a)) => out.extend(
                        a.iter()
                            .filter_map(Value::as_str)
                            .map(|s| (s.to_owned(), at.to_owned())),
                    ),
                    ("reference" | "pin" | "ref", Value::String(s)) => {
                        out.push((s.clone(), at.to_owned()))
                    }
                    _ => printed_refs(x, at, out),
                }
            }
        }
        Value::Array(a) => a.iter().for_each(|x| printed_refs(x, at, out)),
        _ => {}
    }
}

/// ryueda 15.D: every reference ERC, DRC, lint, the review brief, the
/// netlist, `board show` and `component show` print is read back by
/// `resolve --any` (#1555): what an agent holds from an answer, it can
/// give. Without `--any`, text that isn't an anchor is still refused.
#[test]
fn every_printed_ref_resolves() {
    let breakout = breakout_with_main();
    breakout.ok(&["board", "place", "main", "R1", "--at", "10,10"]);
    for p in [
        breakout,
        Pair::fixture("buck-board"),
        Pair::fixture("rp2040-placed"),
    ] {
        let mut printed = Vec::new();
        let mut run = |args: &[&str]| {
            let (_, v) = p.run_in(&p.direct, "board", args);
            printed_refs(&v["result"], &args.join(" "), &mut printed);
        };
        for args in [&["erc"][..], &["lint"], &["review", "brief"], &["netlist"]] {
            run(args);
        }
        let (_, list) = p.run_in(&p.direct, "board", &["board", "list"]);
        for b in list["result"]["boards"].as_array().unwrap() {
            let id = b["id"].as_str().unwrap();
            run(&["board", "drc", id]);
            run(&["board", "show", id, "--pads"]);
        }
        let (_, nl) = p.run_in(&p.direct, "board", &["netlist"]);
        let first = nl["result"]["components"][0]["reference"]
            .as_str()
            .or_else(|| nl["result"]["occurrences"][0]["reference"].as_str())
            .map(str::to_owned);
        if let Some(c) = first {
            run(&["component", "show", &c]);
        }
        // A board's own file reference (`board/<id>`) names the board,
        // which board commands take by its ID.
        printed.retain(|(r, _)| !r.starts_with("board/"));
        printed.sort();
        printed.dedup_by(|a, b| a.0 == b.0);
        assert!(printed.len() > 10, "{printed:?}");
        let (code, e) = p.run_in(&p.direct, "board", &["resolve", "R1"]);
        assert_eq!(
            (code, &e["error"]["code"]),
            (1, &json!("invalid_param")),
            "{e}"
        );
        // The refusal says where the reading is, and what it reads as.
        let m = e["error"]["message"].as_str().unwrap();
        assert!(
            m.contains("`resolve --any`") && m.contains("it reads as"),
            "{e}"
        );
        let (_, e) = p.run_in(&p.direct, "board", &["resolve", "nothing-at-all"]);
        let m = e["error"]["message"].as_str().unwrap();
        assert!(m.contains("`resolve --any`"), "{e}");
        for chunk in printed.chunks(200) {
            let mut args = vec!["resolve", "--any"];
            args.extend(chunk.iter().map(|(r, _)| r.as_str()));
            let (code, v) = p.run_in(&p.direct, "board", &args);
            if code != 0 {
                let bad = v["error"]["details"]["ref"]
                    .as_str()
                    .or(v["error"]["details"]["reference"].as_str())
                    .unwrap_or_default();
                let from = chunk.iter().find(|(r, _)| r == bad).map(|x| x.1.as_str());
                panic!("{bad} (printed by {from:?}) doesn't resolve: {v}");
            }
            for (x, (r, from)) in v["result"]["refs"].as_array().unwrap().iter().zip(chunk) {
                assert_eq!(x["ref"], r.as_str(), "{x}");
                // A gone anchor is still read: it names what took it away.
                assert!(
                    x["stands"] == true || x.get("removed_in").is_some() || x["gone"] == true,
                    "{r} (printed by {from}): {x}"
                );
                // A reading's kind is never guessed.
                if x.get("canonical").is_some() {
                    assert!(x["kind"].is_string(), "{r} (printed by {from}): {x}");
                }
            }
        }
    }
}

/// ryueda 15.D (#1551): a board request without its board is the
/// project's only board's, over the wire (a batch's ops, in process and
/// through the daemon).
#[test]
fn board_requests_default_to_the_only_board_over_the_wire() {
    let p = breakout_with_main();
    let ops = [
        json!({"method": "board.place", "params": {"ref": "R1", "at": ["10", "10"]}}),
        json!({"method": "board.via.add", "params": {"net": "rail:gnd", "at": ["20", "5"], "id": "v9"}}),
        json!({"method": "board.via.delete", "params": {"vias": ["v9"]}}),
        json!({"method": "board.via.add", "params": {"net": "rail:gnd", "at": ["21", "5"], "id": "v10"}}),
    ];
    let text: String = ops.iter().map(|o| format!("{o}\n")).collect();
    p.write("board/ops.jsonl", &text);
    let v = p.ok(&["batch", "ops.jsonl"]);
    assert_eq!(v["ops"].as_array().unwrap().len(), 4, "{v}");
    let show = p.ok(&["board", "show", "main", "--vias"]);
    let s = show.to_string();
    assert!(s.contains("v10") && !s.contains("\"v9\""), "{show}");
    assert!(
        s.contains("\"placement\":{\"at\":[10000000,10000000]"),
        "{show}"
    );
    // A second board: the request must name one.
    p.ok(&[
        "board", "create", "Two", "--design", "board", "--rect", "30,20", "--id", "two",
    ]);
    p.write(
        "board/one.jsonl",
        &format!(
            "{}\n",
            json!({"method": "board.via.delete", "params": {"vias": ["v10"]}})
        ),
    );
    let e = p.fails(&["batch", "one.jsonl"], "invalid_param", 1);
    assert!(
        e["message"].as_str().unwrap().contains("main (Main)"),
        "{e}"
    );
}

/// The breakout's board `main` with R1 placed and tracks `ids` (`main`
/// a track whose ID is the board's, for the ID rule).
fn breakout_with_tracks(ids: &[&str]) -> Pair {
    let p = breakout_with_main();
    p.ok(&["board", "place", "main", "R1", "--at", "10,10"]);
    for id in ids {
        p.ok(&[
            "board", "track", "add", "main", "--net", "rail:gnd", "--layer", "bottom", "--path",
            "2,2", "4,2", "--id", id,
        ]);
    }
    p
}

/// ryueda 15.D (#1551): with one board, every shape of board command
/// answers the same with its board left out.
#[test]
fn board_commands_default_to_the_only_board() {
    let p = breakout_with_tracks(&["t1"]);
    let same = |with: &[&str], without: &[&str]| {
        let a = p.ok(with);
        let b = p.ok(without);
        assert_eq!(unresolved(a), unresolved(b), "{without:?}");
    };
    same(&["board", "status", "main"], &["board", "status"]);
    same(
        &[
            "board",
            "track",
            "edit",
            "main",
            "t1",
            "--width",
            "0.3mm",
            "--dry-run",
        ],
        &[
            "board",
            "track",
            "edit",
            "t1",
            "--width",
            "0.3mm",
            "--dry-run",
        ],
    );
    same(
        &["board", "track", "delete", "main", "t1", "--dry-run"],
        &["board", "track", "delete", "t1", "--dry-run"],
    );
    same(
        &[
            "board",
            "rules",
            "set",
            "main",
            "clearance=0.2mm",
            "--dry-run",
        ],
        &["board", "rules", "set", "clearance=0.2mm", "--dry-run"],
    );
    same(
        &["board", "measure", "main", "R1/1", "R1/2"],
        &["board", "measure", "R1/1", "R1/2"],
    );
    let scope = r#"{"part":"R1"}"#;
    same(
        &[
            "board",
            "rules",
            "add",
            "main",
            "r1",
            "--scope",
            scope,
            "--priority",
            "10",
            "clearance=0.15mm",
            "--dry-run",
        ],
        &[
            "board",
            "rules",
            "add",
            "r1",
            "--scope",
            scope,
            "--priority",
            "10",
            "clearance=0.15mm",
            "--dry-run",
        ],
    );
    same(
        &["board", "place", "main", "R1", "--at", "12,10", "--dry-run"],
        &["board", "place", "R1", "--at", "12,10", "--dry-run"],
    );
    same(
        &["board", "describe", "main", "R1"],
        &["board", "describe", "R1"],
    );
    // A flag between the board and the list: clap reads `main` as the
    // list's first item, and the ID rule takes it as the board.
    p.ok(&["class", "add", "Power", "--id", "power"]);
    same(
        &[
            "board",
            "rules",
            "set",
            "main",
            "--class",
            "power",
            "clearance=0.3mm",
            "--dry-run",
        ],
        &[
            "board",
            "rules",
            "set",
            "--class",
            "power",
            "clearance=0.3mm",
            "--dry-run",
        ],
    );
    // A lone word is the finding to waive, as it is the part to place.
    let (_, drc) = p.run_in(&p.direct, "board", &["board", "drc"]);
    let report = if drc["ok"] == json!(true) {
        &drc["result"]
    } else {
        &drc["error"]["details"]["report"]
    };
    let f = report["findings"][0]["id"]
        .as_str()
        .expect("a finding")
        .to_owned();
    same(
        &["board", "waive", "main", &f, "--reason", "r", "--dry-run"],
        &["board", "waive", &f, "--reason", "r", "--dry-run"],
    );
    // A wrong count is a usage error naming the form.
    let e = p.fails(&["board", "measure", "a", "b", "c", "d"], "usage", 2);
    assert!(
        e["message"].as_str().unwrap().contains("[BOARD]")
            || e["message"].as_str().unwrap().contains("BOARD"),
        "{e}"
    );
}

#[test]
fn two_boards_refuse_and_name_them() {
    let p = breakout_with_main();
    p.ok(&[
        "board", "create", "Two", "--design", "board", "--rect", "30,20", "--id", "two",
    ]);
    let e = p.fails(&["board", "status"], "invalid_param", 1);
    let m = e["message"].as_str().unwrap();
    assert!(m.contains("main (Main)") && m.contains("two (Two)"), "{e}");
    assert_eq!(e["details"]["boards"], json!(["main", "two"]), "{e}");
    // Named, each is used.
    p.ok(&["board", "status", "two"]);
}

#[test]
fn no_board_says_how_to_make_one() {
    let p = Pair::breakout();
    let e = p.fails(&["board", "status"], "not_found", 1);
    assert!(
        e["message"]
            .as_str()
            .unwrap()
            .contains("`ryueda board create`"),
        "{e}"
    );
}

#[test]
fn a_list_item_that_is_a_board_id_is_ambiguous() {
    let p = breakout_with_tracks(&["t1", "main"]);
    // `main` is the board and a track: which it is can't be told
    // (question 2374).
    let e = p.fails(
        &["board", "track", "delete", "main", "t1", "--dry-run"],
        "ambiguous_ref",
        1,
    );
    assert_eq!(e["details"]["given"], "main", "{e}");
    // Alone too.
    p.fails(
        &["board", "track", "delete", "main", "--dry-run"],
        "ambiguous_ref",
        1,
    );
    // A first value naming no board is the list's first item.
    let v = p.ok(&["board", "track", "delete", "t1", "main", "--dry-run"]);
    assert_eq!(v["dry_run"], true, "{v}");
}

/// A maker's datasheet (ryueda 19.E), alike both ways: written by
/// `libcomp edit --maker-datasheet` at format 6, printed by `libcomp
/// show` beside the distributor's, and taken off again by `""`.
#[test]
fn a_makers_datasheet_is_written_both_ways() {
    let p = buck_with_datasheets(&[]);
    for top in [&p.direct, &p.daemon] {
        let file: Value = serde_json::from_str(
            &fs::read_to_string(top.join("board/library/components/r_47k.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(file["format"], 6, "{file}");
        assert_eq!(file["maker_datasheet"], "https://maker.example/r.pdf");
    }
    let show = p.ok(&["libcomp", "show", "r_47k"]);
    assert_eq!(
        show["libcomp"]["maker_datasheet"], "https://maker.example/r.pdf",
        "{show}"
    );
    assert_eq!(show["libcomp"]["datasheet"], "https://dist.example/r.pdf");
    p.ok(&["libcomp", "edit", "r_47k", "--maker-datasheet", ""]);
    let show = p.ok(&["libcomp", "show", "r_47k"]);
    assert_eq!(show["libcomp"].get("maker_datasheet"), None, "{show}");
}

/// `libcomp datasheet` (ryueda 19.E), alike both ways: nothing for a
/// component with neither, the distributor's when it is the only one,
/// the maker's when given, for a library component and for a placed one;
/// `--open` hands the URL to `RYUEDA_BROWSER` (here this test's own
/// binary, which ignores it).
#[test]
fn a_makers_datasheet_is_preferred_both_ways() {
    let p = Pair::buck_board_with_env(&[("RYUEDA_BROWSER", env!("CARGO_BIN_EXE_ryueda"))]);
    let none = p.ok(&["libcomp", "datasheet", "r_47k"]);
    assert_eq!(
        (&none["url"], &none["source"]),
        (&Value::Null, &Value::Null)
    );
    p.ok(&[
        "libcomp",
        "edit",
        "r_47k",
        "--datasheet",
        "https://dist.example/r.pdf",
    ]);
    let dist = p.ok(&["libcomp", "datasheet", "r_47k"]);
    assert_eq!(
        (&dist["url"], &dist["source"]),
        (&json!("https://dist.example/r.pdf"), &json!("distributor")),
        "{dist}"
    );
    p.ok(&[
        "libcomp",
        "edit",
        "r_47k",
        "--maker-datasheet",
        "https://maker.example/r.pdf",
    ]);
    for target in ["r_47k", "lib/self/libcomp/r_47k", "buck/r1"] {
        let d = p.ok(&["libcomp", "datasheet", target]);
        assert_eq!(d["libcomp"], "lib/self/libcomp/r_47k", "{target}: {d}");
        assert_eq!(d["url"], "https://maker.example/r.pdf", "{target}: {d}");
        assert_eq!(d["source"], "maker");
        assert_eq!(d["datasheet"], "https://dist.example/r.pdf");
    }
    let opened = p.ok(&["libcomp", "datasheet", "r_47k", "--open"]);
    assert_eq!(opened["opened"], true, "{opened}");
    p.fails(&["libcomp", "datasheet", "nope"], "not_found", 1);
}

/// `--open` opens only an http or https URL, and no shell reads it
/// (#1953 review round 1): a datasheet of another scheme or holding a
/// shell's characters is refused before the browser runs, both ways.
/// `RYUEDA_BROWSER` names no program, so a URL that got past the check
/// would fail as `io`, not `invalid_param`.
#[test]
fn only_web_datasheets_are_opened() {
    let p = Pair::buck_board_with_env(&[("RYUEDA_BROWSER", "/no/such/browser")]);
    for bad in [
        "file:///etc/passwd",
        "javascript:alert(1)",
        "https://x.example/a.pdf\"&calc.exe",
        "https://x.example/a.pdf|calc.exe",
        "https://x.example/a.pdf calc.exe",
    ] {
        p.ok(&["libcomp", "edit", "r_47k", "--maker-datasheet", bad]);
        let e = p.fails(
            &["libcomp", "datasheet", "r_47k", "--open"],
            "invalid_param",
            1,
        );
        assert_eq!(e["details"]["datasheet"], bad, "{e}");
    }
    // `&` belongs to a URL's query: past the check, to the (missing)
    // browser as one argument, never to `cmd /C start`.
    p.ok(&[
        "libcomp",
        "edit",
        "r_47k",
        "--maker-datasheet",
        "https://x.example/get?id=1&calc.exe",
    ]);
    p.fails(&["libcomp", "datasheet", "r_47k", "--open"], "io", 4);
}

/// `component show` prints both datasheets of its library component
/// (ryueda 19.E), and the one `libcomp datasheet` prefers.
#[test]
fn component_show_gives_both_datasheets() {
    let p = buck_with_datasheets(&[]);
    let c = p.ok(&["component", "show", "buck/r1"]);
    assert_eq!(
        c["datasheets"],
        json!({"maker": "https://maker.example/r.pdf",
               "distributor": "https://dist.example/r.pdf",
               "url": "https://maker.example/r.pdf", "source": "maker"}),
        "{c}"
    );
}

/// `--open` with no datasheet to open is refused (ryueda 19.E).
#[test]
fn opening_no_datasheet_is_not_found() {
    let p = Pair::buck_board();
    let e = p.fails(&["libcomp", "datasheet", "r_47k", "--open"], "not_found", 1);
    assert_eq!(e["details"]["reference"], "lib/self/libcomp/r_47k", "{e}");
}

/// `footprint scene` (ryueda 19.E), alike both ways: a footprint alone
/// in `board scene`'s shapes with its facts; one whose model file has
/// gone still drawn, the model said to be missing.
#[test]
fn a_footprint_scene_both_ways() {
    let p = Pair::buck_board();
    let fp = p.ok(&["footprint", "scene", "r_0603"]);
    assert_eq!(fp["footprint"], "lib/self/footprint/r_0603", "{fp}");
    assert_eq!(fp["schema"], ryueda::OUTPUT_SCHEMA, "{fp}");
    assert!(!fp["owners"].as_array().unwrap().is_empty(), "{fp}");
    assert_eq!(
        fp["facts"],
        json!({"pads": 2, "courtyard": true, "height_nm": null, "models": []}),
        "{fp}"
    );
    p.write("board/library/models/gone.step", STEP);
    p.ok(&[
        "footprint",
        "edit",
        "r_0603",
        "--ops",
        r#"[{"op":"add","model":null,"path":"library/models/gone.step"}]"#,
    ]);
    for top in [&p.direct, &p.daemon] {
        fs::remove_file(top.join("board/library/models/gone.step")).unwrap();
    }
    let gone = p.ok(&["footprint", "scene", "r_0603"]);
    assert_eq!(
        gone["facts"]["models"],
        json!([{"kind": "step", "path": "library/models/gone.step",
                "present": false, "fault": "model_file_missing"}]),
        "{gone}"
    );
    p.fails(&["footprint", "scene", "nope"], "not_found", 1);
}

/// `symbol scene` (ryueda 19.E), alike both ways: a symbol's units laid
/// out alone in `scene`'s items and owners, in either theme.
#[test]
fn a_symbol_scene_both_ways() {
    let p = Pair::buck_board();
    let sym = p.ok(&["symbol", "scene", "tps54331"]);
    assert_eq!(sym["symbol"], "lib/self/symbol/tps54331", "{sym}");
    assert_eq!(sym["units"], 1, "{sym}");
    assert!(!sym["items"].as_array().unwrap().is_empty(), "{sym}");
    assert!(
        sym["owners"]
            .as_array()
            .unwrap()
            .iter()
            .any(|o| o["ref"] == "tps54331/u1"),
        "{sym}"
    );
    let dark = p.ok(&["symbol", "scene", "tps54331", "--theme", "dark"]);
    assert_ne!(dark["paper"]["colour"], sym["paper"]["colour"]);
    p.fails(&["symbol", "scene", "nope"], "not_found", 1);
}

/// `symbol render` (ryueda 19.E), alike both ways: SVG with its pins'
/// names, and PNG, the same bytes in process and through the daemon.
#[test]
fn a_symbol_render_both_ways() {
    let p = Pair::buck_board();
    p.ok(&["symbol", "render", "tps54331", "--out", "u.svg"]);
    p.ok(&[
        "symbol", "render", "tps54331", "--out", "u.png", "--scale", "8",
    ]);
    for top in [&p.direct, &p.daemon] {
        let svg = fs::read_to_string(top.join("board/u.svg")).unwrap();
        assert!(svg.starts_with("<svg") || svg.starts_with("<?xml"), "{svg}");
        assert!(svg.contains(">VIN<"), "the symbol's pin names aren't drawn");
        let png = fs::read(top.join("board/u.png")).unwrap();
        assert_eq!(&png[1..4], b"PNG");
    }
    assert_eq!(
        fs::read(p.direct.join("board/u.png")).unwrap(),
        fs::read(p.daemon.join("board/u.png")).unwrap()
    );
}

/// A request pinned to a library object (ryueda 19.E: the Library
/// tile's Request…), alike both ways: it stands while its library holds
/// the object, says which library, and a pin to an object the library
/// hasn't is refused.
#[test]
fn a_request_pins_a_library_object_both_ways() {
    let p = Pair::buck_board_with_env(&[("RYUEDA_NOW", "1765800000"), ("RYUEDA_ID_SEED", "19e")]);
    p.ok(&[
        "comment",
        "add",
        "lib/self/libcomp/r_47k",
        "--request",
        "--text",
        "is this the 1% part?",
        "--id",
        "q1",
    ]);
    let l = p.ok(&["comments"]);
    let first = &l["comments"][0];
    assert_eq!(first["pins"][0]["ref"], "lib/self/libcomp/r_47k", "{l}");
    assert_eq!(
        first["at_now"][0],
        json!({"ref": "lib/self/libcomp/r_47k", "stands": true, "kind": "libcomp",
               "library": "self", "block": null, "sheet": null, "box": null}),
        "{l}"
    );
    let e = p.fails(
        &[
            "comment",
            "add",
            "lib/self/libcomp/nope",
            "--request",
            "--text",
            "x",
        ],
        "ref_unresolved",
        1,
    );
    assert!(e["message"].as_str().unwrap().contains("nope"), "{e}");
}
