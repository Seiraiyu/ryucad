//! ryueda 15.F: the skills against this build. Error codes named in
//! errors tables exist; ```json op=<method> blocks are requests the
//! protocol reads; ```sh run=<fixture> blocks run, each line answering
//! ok, in a project of that fixture. `skills_match_the_cli` (in the
//! binary's own tests, where the parser is) parses every other `sh` line.

use ryu_doc::skills::testing;
use ryueda::error::Code;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

fn files() -> &'static [(&'static str, &'static str)] {
    ryueda::skills::shipped().files
}

fn code_names() -> Vec<String> {
    Code::ALL
        .iter()
        .map(|c| ryu_doc::error::details::name(*c))
        .collect()
}

#[test]
fn every_code_a_skill_names_exists() {
    let known = code_names();
    let mut bad = Vec::new();
    let mut seen = 0;
    for (path, text) in files() {
        for code in testing::codes(text) {
            seen += 1;
            if !known.contains(&code) {
                bad.push(format!("{path}: {code}"));
            }
        }
        for b in testing::blocks(text) {
            if let Some(code) = b.attrs.get("expect-error")
                && !known.contains(code)
            {
                bad.push(format!("{path}:{}: expect-error={code}", b.line));
            }
        }
    }
    assert!(seen >= 40, "only {seen} codes in errors tables");
    assert!(bad.is_empty(), "{bad:#?}");
}

#[test]
fn every_json_op_block_is_a_request() {
    let mut bad = Vec::new();
    for (path, text) in files() {
        for b in testing::blocks(text)
            .into_iter()
            .filter(|b| b.lang == "json")
        {
            let Some(method) = b.attrs.get("op") else {
                continue;
            };
            let params: Value = match serde_json::from_str(&b.body) {
                Ok(v) => v,
                Err(e) => {
                    bad.push(format!("{path}:{}: {e}", b.line));
                    continue;
                }
            };
            if let Err(e) = ryueda::proto::Request::from_rpc(method, Some(params)) {
                bad.push(format!("{path}:{}: {method}: {}", b.line, e.message));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// #1901: the guide's pin table is one `--pins` reads.
#[test]
fn every_pin_table_reads() {
    let mut seen = 0;
    for (path, text) in files() {
        for b in testing::blocks(text)
            .into_iter()
            .filter(|b| b.lang == "csv")
        {
            seen += 1;
            let pins = ryueda::pintable::read(&b.body)
                .unwrap_or_else(|e| panic!("{path}:{}: {}", b.line, e.message));
            assert_eq!(pins.len() + 1, b.body.trim().lines().count(), "{path}");
        }
    }
    assert!(seen >= 1, "the guide shows a pin table");
}

/// The fixtures `run=` blocks name.
const FIXTURES: [&str; 2] = ["kicad-files", "divider"];

fn data() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/kicad")
}

/// `from`'s files into `to`, each file's text with `Ryu_Test` read as
/// `MyParts` (the symbols' footprint links and the models' paths).
fn copy_renamed(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let name = e
            .file_name()
            .to_string_lossy()
            .replace("Ryu_Test", "MyParts");
        let t = to.join(name);
        if e.path().is_dir() {
            copy_renamed(&e.path(), &t);
        } else {
            let bytes = std::fs::read(e.path()).unwrap();
            let out = match String::from_utf8(bytes.clone()) {
                Ok(text) => text.replace("Ryu_Test", "MyParts").into_bytes(),
                Err(_) => bytes,
            };
            std::fs::write(t, out).unwrap();
        }
    }
}

/// A project a skill's blocks run in.
struct Project {
    _dir: tempfile::TempDir,
    root: PathBuf,
    run: PathBuf,
}

impl Project {
    /// Runs one command line (its first word `ryueda`): whether it
    /// answered ok, its answer, and its stdout.
    fn ryueda(&self, argv: &[String]) -> (bool, Value, String) {
        let out = Command::new(env!("CARGO_BIN_EXE_ryueda"))
            .args(&argv[1..])
            .current_dir(&self.root)
            // No repository above the test's folder is found (#1004).
            .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
            .env("RYUEDA_RUNTIME_DIR", &self.run)
            .env("RYUEDA_CONFIG_DIR", self.run.with_file_name("config"))
            .env("RYUEDA_CACHE_DIR", self.run.with_file_name("cache"))
            .env("RYUEDA_ID_SEED", "skills")
            .env("RYUEDA_NO_DAEMON", "1")
            .env_remove("RYUEDA_PARTICIPANT")
            .env_remove("CLAUDE_CONFIG_DIR")
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        (out.status.success() && v["ok"] == true, v, text)
    }

    /// `kicad-files`: a KiCad library in `kicad/` (MyParts.kicad_sym,
    /// .pretty and .3dshapes, made from the test library) and no project.
    /// `divider`: that, then ryueda-start's first block run whole.
    fn new(fixture: &str) -> Project {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        std::fs::create_dir_all(root.join(".git")).unwrap();
        let k = root.join("kicad");
        std::fs::create_dir_all(&k).unwrap();
        copy_renamed_file(
            &data().join("symbols/Ryu_Test.kicad_sym"),
            &k.join("MyParts.kicad_sym"),
        );
        copy_renamed(
            &data().join("footprints/Ryu_Test.pretty"),
            &k.join("MyParts.pretty"),
        );
        copy_renamed(
            &data().join("3dmodels/Ryu_Test.3dshapes"),
            &k.join("MyParts.3dshapes"),
        );
        let p = Project {
            run: dir.path().join("run"),
            root,
            _dir: dir,
        };
        if fixture == "divider" {
            let start = files()
                .iter()
                .find(|(f, _)| *f == "ryueda-start/SKILL.md")
                .unwrap()
                .1;
            let first = testing::blocks(start)
                .into_iter()
                .find(|b| b.attrs.get("run").map(String::as_str) == Some("kicad-files"))
                .unwrap();
            for argv in testing::commands(&first.body, "ryueda").unwrap() {
                let (ok, _, text) = p.ryueda(&argv);
                assert!(ok, "fixture {fixture}: {}: {text}", argv.join(" "));
            }
        }
        p
    }
}

/// `copy_renamed` on a single file (the symbol file).
fn copy_renamed_file(from: &Path, to: &Path) {
    let text = std::fs::read_to_string(from).unwrap();
    std::fs::write(to, text.replace("Ryu_Test", "MyParts")).unwrap();
}

/// Every ```sh run=<fixture> block runs, each line answering ok, in a
/// project of that fixture shared by the file's blocks in order; a block
/// with expect-error=<code> must end in that code.
#[test]
fn skills_run() {
    let mut bad = Vec::new();
    let mut ran = 0;
    for (path, text) in files() {
        let mut projects: BTreeMap<String, Project> = BTreeMap::new();
        for b in testing::blocks(text).into_iter().filter(|b| b.lang == "sh") {
            let Some(fixture) = b.attrs.get("run") else {
                continue;
            };
            if !FIXTURES.contains(&fixture.as_str()) {
                bad.push(format!("{path}:{}: no fixture {fixture}", b.line));
                continue;
            }
            let p = projects
                .entry(fixture.clone())
                .or_insert_with(|| Project::new(fixture));
            let lines = testing::commands(&b.body, "ryueda").unwrap();
            let last = lines.len().saturating_sub(1);
            for (i, argv) in lines.iter().enumerate() {
                ran += 1;
                let (ok, v, text) = p.ryueda(argv);
                match b.attrs.get("expect-error") {
                    Some(code) if i == last => {
                        if v["error"]["code"] != code.as_str() {
                            bad.push(format!(
                                "{path}:{}: {}: wanted {code}, got {text}",
                                b.line,
                                argv.join(" ")
                            ));
                        }
                    }
                    _ if !ok => bad.push(format!("{path}:{}: {}: {text}", b.line, argv.join(" "))),
                    // An import that names 3D models brings them in (#2212).
                    _ if argv.iter().any(|x| x.ends_with(".3dshapes")) => {
                        let m = &v["result"]["models"];
                        let some = m["added"].as_array().is_some_and(|a| !a.is_empty())
                            || m["reused"].as_u64() > Some(0);
                        if !some {
                            bad.push(format!("{path}:{}: no model came in: {m}", b.line));
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    assert!(ran >= 100, "only {ran} recipe lines ran");
    assert!(bad.is_empty(), "{bad:#?}");
}
