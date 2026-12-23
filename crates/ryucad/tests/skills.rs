//! The skills can't drift from the binary (design 1436): their format,
//! the topics and error codes they name, one issue per pitfall, and
//! (`skills_run`) every example run against the binary. The commands'
//! parse is cli.rs's `skills_parse_against_the_cli`, where the parser is.

use ryu_doc::skills::{self, testing};
use ryucad::skills::{FILES, PRODUCT, shipped};

#[test]
fn the_skills_keep_the_format() {
    let faults = skills::check(FILES, PRODUCT);
    assert!(faults.is_empty(), "{faults:#?}");
    assert_eq!(
        shipped().skills(),
        [
            "ryucad-assemblies",
            "ryucad-deliver",
            "ryucad-fields",
            "ryucad-parts",
            "ryucad-python",
            "ryucad-start"
        ]
    );
}

#[test]
fn every_docs_topic_they_name_exists() {
    let s = shipped();
    for (path, text) in FILES {
        for (i, _) in text.match_indices("`ryucad docs ") {
            let rest = &text[i + "`ryucad docs ".len()..];
            let name = &rest[..rest.find('`').unwrap()];
            if name.starts_with('<') {
                continue;
            }
            assert!(
                matches!(skills::topic(&s, name), Ok(Some(_))),
                "{path}: `ryucad docs {name}` names no topic"
            );
        }
    }
}

#[test]
fn the_codes_they_name_exist() {
    let known: Vec<String> = ryucad::error::Code::ALL
        .iter()
        .map(|c| {
            serde_json::to_value(c)
                .unwrap()
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect();
    let mut seen = 0;
    for (path, text) in FILES {
        let mut named = Vec::new();
        if path.ends_with("/errors.md") {
            named.extend(testing::codes(text));
        }
        for b in testing::blocks(text) {
            if let Some(c) = b.attrs.get("expect-error") {
                named.push(c.clone());
            }
        }
        for c in named {
            seen += 1;
            assert!(known.contains(&c), "{path}: no error code {c}");
        }
    }
    assert!(seen >= 8, "only {seen} codes named");
}

#[test]
fn every_pitfall_names_its_issue() {
    let text = FILES
        .iter()
        .find(|(p, _)| *p == "ryucad-start/references/pitfalls.md")
        .unwrap()
        .1;
    let lines: Vec<&str> = text.lines().filter(|l| l.starts_with("- ")).collect();
    // Read, and every issue it names is an entry's (none written in a form
    // the release script's grep would miss); none left says so.
    assert!(
        !lines.is_empty() || text.contains("No known pitfalls"),
        "{text}"
    );
    assert_eq!(testing::issues(text).len(), lines.len(), "{text}");
    for line in lines {
        assert!(line.starts_with("- **"), "{line}");
        assert_eq!(
            testing::issues(line).len(),
            1,
            "one (#NNNN) per pitfall: {line}"
        );
    }
}

#[test]
fn the_recipes_have_blocks_that_run() {
    for (path, text) in FILES.iter().filter(|(p, _)| {
        p.starts_with("ryucad-parts/references/")
            || p.starts_with("ryucad-fields/references/")
            || *p == "ryucad-python/SKILL.md"
    }) {
        assert!(
            testing::blocks(text)
                .iter()
                .any(|b| b.attrs.contains_key("run")),
            "{path} has no run= block"
        );
    }
}

#[test]
fn the_fields_skill_names_every_node() {
    let text = FILES
        .iter()
        .find(|(p, _)| *p == "ryucad-fields/references/nodes.md")
        .unwrap()
        .1;
    for n in ryucad::doc::field::NODES {
        assert!(text.contains(&format!("`{n}`")), "nodes.md lacks {n}");
        for f in ryucad::doc::field::node_fields(n) {
            assert!(text.contains(&format!("`{f}`")), "nodes.md lacks {n}'s {f}");
        }
    }
}

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The interpreter, as tests/python.rs finds it: python3, else python,
/// 3.10 or newer.
fn python() -> Option<&'static str> {
    ["python3", "python"].into_iter().find(|p| {
        Command::new(p)
            .args(["-c", "import sys; assert sys.version_info >= (3, 10)"])
            .status()
            .is_ok_and(|s| s.success())
    })
}

/// A recipe's folder: empty at first, with its own daemon, runtime,
/// config, cache and Claude folders, stopped when the file is done.
struct Fixture {
    _dir: tempfile::TempDir,
    root: PathBuf,
    run: PathBuf,
}

impl Fixture {
    fn new() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("p");
        std::fs::create_dir(&root).unwrap();
        Fixture {
            root: root.canonicalize().unwrap(),
            run: dir.path().join("run"),
            _dir: dir,
        }
    }

    fn env(&self, c: &mut Command) {
        c.current_dir(&self.root)
            // No repository above the test's folder is found (#1004).
            .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
            .env("RYUCAD_RUNTIME_DIR", &self.run)
            .env("RYUCAD_IDLE_TIMEOUT", "60")
            .env("RYUCAD_CONFIG_DIR", self.run.with_file_name("config"))
            .env("RYUCAD_CACHE_DIR", self.run.with_file_name("cache"))
            .env("CLAUDE_CONFIG_DIR", self.run.with_file_name("claude"))
            // Through the daemon, as an agent runs it: `undo` needs one.
            .env_remove("RYUCAD_NO_DAEMON");
    }

    fn ryucad(&self, args: &[String]) -> (i32, serde_json::Value) {
        let mut c = Command::new(env!("CARGO_BIN_EXE_ryucad"));
        self.env(&mut c);
        let out = c.args(&args[1..]).output().unwrap();
        let v = serde_json::from_slice(&out.stdout).unwrap_or(serde_json::Value::Null);
        (out.status.code().unwrap_or(-1), v)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let mut c = Command::new(env!("CARGO_BIN_EXE_ryucad"));
        self.env(&mut c);
        let _ = c.args(["daemon", "stop", "--all"]).output();
    }
}

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Every example runs as an agent would paste it: each file's
/// ```` ```sh run=<fixture> ```` blocks in order in that fixture's folder
/// (the last command failing with `expect-error`'s code where one is
/// given), its ```` ```python run=<fixture> ```` blocks in the same folder
/// against `python/src`, and every ```` ```json op=<method> ```` block
/// read as that request's params.
#[test]
fn skills_run() {
    let py = python();
    if py.is_none() {
        assert!(
            std::env::var_os("RYUCAD_REQUIRE_PYTHON").is_none(),
            "no python3 (3.10 or newer)"
        );
        eprintln!("python blocks skipped: no python3 (3.10 or newer)");
    }
    let s = shipped();
    let mut ran = 0;
    for (path, raw) in FILES {
        let text = skills::render(raw, &s);
        let mut fixtures: BTreeMap<String, Fixture> = BTreeMap::new();
        for b in testing::blocks(&text) {
            let at = format!("{path}:{}", b.line);
            if b.lang == "json"
                && let Some(method) = b.attrs.get("op")
            {
                let params: serde_json::Value =
                    serde_json::from_str(&b.body).unwrap_or_else(|e| panic!("{at}: {e}"));
                if let Err(e) = ryucad::proto::Request::from_rpc(method, Some(params)) {
                    panic!("{at}: {method}: {}", e.message);
                }
                continue;
            }
            let Some(name) = b.attrs.get("run") else {
                continue;
            };
            let f = fixtures.entry(name.clone()).or_insert_with(Fixture::new);
            match b.lang.as_str() {
                "sh" => {
                    let cmds = testing::commands(&b.body, "ryucad")
                        .unwrap_or_else(|e| panic!("{at}: {e}"));
                    let want = b.attrs.get("expect-error");
                    for (i, args) in cmds.iter().enumerate() {
                        let (code, v) = f.ryucad(args);
                        ran += 1;
                        match want {
                            Some(c) if i + 1 == cmds.len() => {
                                assert_eq!(v["error"]["code"], c.as_str(), "{at}: {args:?}: {v}")
                            }
                            _ => assert_eq!(code, 0, "{at}: {args:?}: {v}"),
                        }
                    }
                }
                "python" => {
                    let Some(py) = py else { continue };
                    let script = f.root.join("_block.py");
                    std::fs::write(&script, &b.body).unwrap();
                    let mut c = Command::new(py);
                    f.env(&mut c);
                    let out = c
                        .arg(&script)
                        .env("PYTHONPATH", repo().join("python/src"))
                        .env("RYUCAD_EXE", env!("CARGO_BIN_EXE_ryucad"))
                        .output()
                        .unwrap();
                    ran += 1;
                    assert!(
                        out.status.success(),
                        "{at}: {}\n{}",
                        String::from_utf8_lossy(&out.stdout),
                        String::from_utf8_lossy(&out.stderr)
                    );
                    std::fs::remove_file(&script).unwrap();
                }
                other => panic!("{at}: run= on a {other} block"),
            }
        }
    }
    assert!(ran > 40, "only {ran} commands ran");
}
