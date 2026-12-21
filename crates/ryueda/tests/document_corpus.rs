//! The board document corpus (design 1357 phase 9, ryueda 20.E): the
//! buck's and the RP2040's fabrication and assembly documents made
//! through the CLI, held to `document_corpus/manifest.json`
//! (`UPDATE_MANIFEST=1` writes it; review the diff).

#[path = "support/breakout.rs"]
mod breakout;
#[path = "support/buck.rs"]
mod buck;
#[path = "support/buck_board.rs"]
mod buck_board;
#[path = "support/buck_parts.rs"]
mod buck_parts;
#[path = "support/draw.rs"]
mod draw;
#[path = "../../ryu-draw/tests/common/pdf.rs"]
mod pdf;
#[path = "support/projects.rs"]
mod projects;
#[path = "support/rp2040.rs"]
mod rp2040;
#[path = "support/rp2040_board.rs"]
mod rp2040_board;
#[path = "support/rp2040_parts.rs"]
mod rp2040_parts;

use assert_cmd::Command;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;

fn ryueda(dir: &Path, args: &[&str]) -> Value {
    let mut cmd = Command::cargo_bin("ryueda").unwrap();
    cmd.env("GIT_CEILING_DIRECTORIES", std::env::temp_dir());
    cmd.current_dir(dir)
        .env("RYUEDA_NO_DAEMON", "1")
        .env("RYUEDA_ID_SEED", "corpus")
        .env("RYUEDA_CONFIG_DIR", dir.join("..").join("config"))
        .env("RYUEDA_CACHE_DIR", dir.join("..").join("cache"));
    for v in ryueda_parts::distributor::env_vars() {
        cmd.env_remove(v);
    }
    for v in ryueda_parts::kicad::env_vars() {
        cmd.env_remove(v);
    }
    cmd.env(ryueda_parts::kicad::INSTALLS_VAR, "");
    let out = cmd.args(args).output().unwrap();
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["ok"], true, "{args:?}: {v}");
    v["result"].clone()
}

/// Each default document of `board`: its counts, its lint, its PDF's
/// hash and what a reader finds in it.
fn record(dir: &Path, board: &str) -> Value {
    let mut out = serde_json::Map::new();
    for kind in ["fabrication", "assembly"] {
        let made = ryueda(dir, &["board", "document", "create", board, "--type", kind]);
        let id = made["document"].as_str().unwrap().to_owned();
        let shown = ryueda(dir, &["board", "document", "show", board, &id]);
        let file = &shown["file"];
        let lint = ryueda(dir, &["board", "document", "lint", board, &id]);
        let linted = &lint["documents"][0];
        let mut findings: BTreeMap<String, u64> = BTreeMap::new();
        let mut points = 0;
        for f in linted["findings"].as_array().unwrap() {
            *findings
                .entry(f["code"].as_str().unwrap().to_owned())
                .or_default() += 1;
            points += f["details"]["points"].as_u64().unwrap_or(0);
        }
        let out_file = format!("{id}.pdf");
        ryueda(
            dir,
            &[
                "board", "document", "export", board, &id, "--out", &out_file,
            ],
        );
        let bytes = std::fs::read(dir.join(&out_file)).unwrap();
        let read = pdf::read(&bytes).unwrap();
        let sheets = file["sheets"].as_object().unwrap().len();
        assert_eq!(read.pages.len(), sheets, "{id}: a page a sheet");
        assert_eq!(read.title.as_deref(), file["name"].as_str(), "{id}");
        let text = read
            .pages
            .iter()
            .flat_map(|(_, t)| t.iter().cloned())
            .collect::<Vec<_>>()
            .join(" ");
        for (title, wanted) in [
            ("BILL OF MATERIALS", kind == "assembly"),
            ("DRILL TABLE", kind == "fabrication"),
        ] {
            assert_eq!(text.contains(title), wanted, "{id}: {title}");
        }
        out.insert(
            id,
            json!({
                "views": file["views"].as_object().unwrap().len(),
                "annotations": file["annotations"].as_object().unwrap().len(),
                "findings": findings,
                "points": points,
                "scores": linted["scores"],
                "pages": read.pages.len(),
                "bookmarks": read.bookmarks,
                "pdf": blake3::hash(&bytes).to_hex().to_string(),
            }),
        );
    }
    Value::Object(out)
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test document_corpus"
)]
fn the_corpus_boards_documents_are_their_manifest() {
    let dir = tempfile::tempdir().unwrap();
    let buck = dir.path().join("buck");
    projects::make_buck(&buck, &|d, a| {
        ryueda(d, a);
    });
    let rp = projects::make_rp2040(
        dir.path(),
        &|d, a| {
            ryueda(d, a);
        },
        Vec::new(),
        Vec::new(),
    );
    let got = json!({
        "buck": record(&buck, projects::BUCK_BOARD),
        "rp2040": record(&rp, projects::RP2040_BOARD),
    });
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/document_corpus/manifest.json");
    let text = ryueda::canonical::to_string(&got);
    if std::env::var_os("UPDATE_MANIFEST").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &text).unwrap();
        return;
    }
    let want = std::fs::read_to_string(&path).expect("UPDATE_MANIFEST=1 writes the manifest");
    assert_eq!(
        text, want,
        "the corpus moved: review it and run with UPDATE_MANIFEST=1"
    );
}
