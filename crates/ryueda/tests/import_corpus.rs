//! ryueda's pinned KiCad projects (`crates/ryueda/tests/import/pinned.txt`,
//! fetched by `scripts/fetch-import-corpus.sh` into `target/import-corpus`
//! or `$RYUEDA_IMPORT_CORPUS`): each imports into a new project, its counts
//! match its block of `tests/import/manifest.txt`, `import check` passes,
//! and `import update` of the unchanged source writes nothing. Release
//! builds, once fetched:
//!
//! ```sh
//! sh scripts/fetch-import-corpus.sh --no-kicad
//! cargo test -p ryueda --release --test import_corpus -- --ignored
//! UPDATE_MANIFEST=1 cargo test -p ryueda --release --test import_corpus -- --ignored   # after a deliberate change (review it)
//! ```

use assert_cmd::Command;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Projects whose `import check` failure is printed rather than asserted,
/// each with the issue that holds it.
const KNOWN_CHECK: &[(&str, &str)] = &[];

fn here() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn corpus() -> PathBuf {
    std::env::var_os("RYUEDA_IMPORT_CORPUS")
        .map(PathBuf::from)
        .unwrap_or_else(|| here().join("../../target/import-corpus"))
}

/// Every `kicad` line's name.
fn pinned() -> Vec<String> {
    std::fs::read_to_string(here().join("tests/import/pinned.txt"))
        .unwrap()
        .lines()
        .filter_map(|l| l.strip_prefix("kicad "))
        .map(|l| l.split_whitespace().next().unwrap().to_owned())
        .collect()
}

/// `ryueda` in `dir` (no daemon), its exit code and JSON answer.
fn ryueda(dir: &Path, args: &[&str]) -> (i32, Value) {
    let out = Command::cargo_bin("ryueda")
        .unwrap()
        .current_dir(dir)
        .env("RYUEDA_NO_DAEMON", "1")
        .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
        .args(args)
        .output()
        .unwrap();
    let v: Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|_| {
        panic!(
            "{args:?}: {}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    });
    (out.status.code().unwrap_or(-1), v)
}

fn ok(dir: &Path, args: &[&str]) -> Value {
    let (code, v) = ryueda(dir, args);
    assert_eq!((code, &v["ok"]), (0, &json!(true)), "{args:?}: {v}");
    v["result"].clone()
}

/// A written path's kind: its folders, the block's or board's ID as `*`
/// (`boards/*/tracks`, `blocks/*/components`).
fn kind_of(path: &str) -> String {
    let mut parts: Vec<&str> = path.split('/').collect();
    parts.pop();
    if matches!(parts.first(), Some(&("blocks" | "boards"))) && parts.len() > 1 {
        parts[1] = "*";
    }
    parts.join("/")
}

/// One project's manifest block.
fn block_of(name: &str, import: &Value, check: (i64, i64)) -> String {
    let mut written: BTreeMap<String, usize> = BTreeMap::new();
    for p in import["written"].as_array().unwrap() {
        *written.entry(kind_of(p.as_str().unwrap())).or_default() += 1;
    }
    let notes: BTreeMap<String, i64> = import["notes"]["counts"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, v)| (k.clone(), v.as_i64().unwrap()))
        .collect();
    let line = |m: Vec<String>| m.join(" ");
    format!(
        "project {name}\n  written {}\n  notes {}\n  board-check errors {} warnings {}\n",
        line(written.iter().map(|(k, v)| format!("{k}={v}")).collect()),
        line(notes.iter().map(|(k, v)| format!("{k}={v}")).collect()),
        check.0,
        check.1
    )
}

/// `board drc`'s error and warning counts (it fails `check_failed` with
/// errors; the report is the same either way).
fn drc_counts(dir: &Path, board: &str) -> (i64, i64) {
    let (_, v) = ryueda(dir, &["board", "drc", board]);
    let r = if v["ok"] == json!(true) {
        v["result"].clone()
    } else {
        v["error"]["details"]["report"].clone()
    };
    (
        r["errors"].as_i64().unwrap_or(-1),
        r["warnings"].as_i64().unwrap_or(-1),
    )
}

#[test]
#[ignore = "needs scripts/fetch-import-corpus.sh: run in release once fetched"]
fn pinned_projects_import_check_and_update_clean() {
    let dir = corpus();
    let mut got = String::new();
    let mut failed = Vec::new();
    for name in pinned() {
        let project = dir.join(&name).join("PROJECT");
        let project = std::fs::read_to_string(&project).unwrap_or_else(|_| {
            panic!(
                "no {}: run scripts/fetch-import-corpus.sh",
                project.display()
            )
        });
        let project = project.trim();
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("p");
        std::fs::create_dir_all(&root).unwrap();
        ok(&root, &["init"]);
        let t = std::time::Instant::now();
        let a = ok(&root, &["import", "design", project]);
        println!("{name}: imported in {:?}", t.elapsed());
        let iname = a["name"].as_str().unwrap().to_owned();
        let check = a["boards"]
            .as_array()
            .unwrap()
            .first()
            .map_or((0, 0), |b| drc_counts(&root, b.as_str().unwrap()));
        got.push_str(&block_of(&name, &a, check));
        let t = std::time::Instant::now();
        let (code, c) = ryueda(&root, &["import", "check", &iname]);
        println!("{name}: checked in {:?}", t.elapsed());
        if code != 0 {
            match KNOWN_CHECK.iter().find(|(n, _)| *n == name) {
                Some((_, issue)) => println!("{name}: import check fails ({issue}): {c}"),
                None => failed.push(format!("{name}: import check: {c}")),
            }
        }
        let t = std::time::Instant::now();
        let u = ok(&root, &["import", "update", &iname]);
        println!("{name}: updated in {:?}", t.elapsed());
        if u["revision"] != a["revision"] {
            failed.push(format!(
                "{name}: an update of the unchanged source wrote: {u}"
            ));
        }
    }
    let path = here().join("tests/import/manifest.txt");
    let head = "# ryueda's import corpus (tests/import_corpus.rs): a block per pinned\n\
                # project, written by `UPDATE_MANIFEST=1`: the files the import wrote\n\
                # by kind, its notes by code, and its board's DRC counts.\n\n";
    if std::env::var_os("UPDATE_MANIFEST").is_some() {
        std::fs::write(&path, format!("{head}{got}")).unwrap();
    } else {
        let want = std::fs::read_to_string(&path).unwrap();
        let want = want.strip_prefix(head).unwrap_or(&want);
        assert_eq!(
            got, want,
            "tests/import/manifest.txt is out of step: UPDATE_MANIFEST=1 and review"
        );
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

#[test]
fn kinds_are_folders_with_ids_starred() {
    assert_eq!(
        kind_of("boards/hsrwhs2wz3/tracks/47zgr34g32.json"),
        "boards/*/tracks"
    );
    assert_eq!(kind_of("library/symbols/device_r.json"), "library/symbols");
    assert_eq!(kind_of("presets/ryu_demo.json"), "presets");
    assert_eq!(
        kind_of("blocks/7bnnhb757y/components/27uz4qufso.json"),
        "blocks/*/components"
    );
    assert_eq!(kind_of("blocks/7bnnhb757y/layout.json"), "blocks/*");
}
