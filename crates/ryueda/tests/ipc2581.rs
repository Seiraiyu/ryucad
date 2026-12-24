//! ryueda's IPC-2581 files against the IPC-2581 Consortium's revision C
//! schema (ryueda 9.A, design 1037): every board here exported with
//! `--format ipc2581` and checked by `xmllint --schema`, the schema
//! `scripts/fetch-ipc2581.sh` fetched (pinned, never committed). Needs
//! xmllint and the fetched schema: the devcontainer has xmllint, and
//! full.yml fetches the schema first. Elsewhere each test skips, unless
//! `RYUEDA_REQUIRE_XMLLINT=1`, which makes a missing tool or schema fail.

#[path = "support/board_gen.rs"]
mod board_gen;
#[path = "support/breakout.rs"]
mod breakout;
#[path = "support/breakout_board.rs"]
mod breakout_board;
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

use assert_cmd::Command as Cli;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The fetched schema: `RYUEDA_IPC2581_SCHEMA`'s folder, else the
/// workspace's `target/ipc2581`.
fn schema() -> PathBuf {
    let dir = std::env::var("RYUEDA_IPC2581_SCHEMA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/ipc2581"));
    dir.join("IPC-2581C.xsd")
}

/// Whether xmllint and the schema are here; when not, the test skips,
/// or fails under `RYUEDA_REQUIRE_XMLLINT=1`.
fn ready() -> bool {
    let tool = Command::new("xmllint")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    let xsd = schema().is_file();
    if !(tool && xsd) {
        assert!(
            std::env::var("RYUEDA_REQUIRE_XMLLINT").as_deref() != Ok("1"),
            "RYUEDA_REQUIRE_XMLLINT=1 but xmllint ({tool}) or the schema at {} ({xsd}) is missing: \
             the devcontainer has xmllint, and scripts/fetch-ipc2581.sh fetches the schema",
            schema().display()
        );
        eprintln!("xmllint or the IPC-2581 schema isn't here: skipped");
    }
    tool && xsd
}

fn ryueda(dir: &Path, args: &[&str]) -> serde_json::Value {
    let o = Cli::cargo_bin("ryueda")
        .unwrap()
        .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
        .current_dir(dir)
        .env("RYUEDA_NO_DAEMON", "1")
        .env("RYUEDA_ID_SEED", "1")
        .args(args)
        .output()
        .unwrap();
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["ok"], true, "{args:?}: {v}");
    v["result"].clone()
}

/// Exports `board` from `root` as IPC-2581 and validates it.
fn validate(root: &Path, board: &str, allow_errors: bool) {
    let mut args = vec![
        "board",
        "export",
        board,
        "--out",
        "ipc",
        "--format",
        "ipc2581",
        "--time-stamp",
        "2026-01-01T00:00:00Z",
    ];
    if allow_errors {
        args.push("--allow-errors");
    }
    ryueda(root, &args);
    let file = std::fs::read_dir(root.join("ipc"))
        .unwrap()
        .flatten()
        .find(|e| e.file_name().to_string_lossy().ends_with(".ipc2581.xml"))
        .unwrap()
        .path();
    let out = Command::new("xmllint")
        .arg("--noout")
        .arg("--schema")
        .arg(schema())
        .arg(&file)
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success() && said.contains("validates"),
        "{}: {said}",
        file.display()
    );
}

/// A project of `footprints` and the scripts' commands, in order.
fn replay(root: &Path, footprints: Vec<(String, String)>, scripts: Vec<Vec<String>>) {
    ryueda(root, &["init"]);
    for (path, text) in footprints {
        let at = root.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
    for args in scripts {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        ryueda(root, &args);
    }
}

fn root() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("board");
    std::fs::create_dir_all(&root).unwrap();
    (dir, root)
}

/// The breakout as agent round 5.D laid it out: two layers, clean.
#[test]
#[ignore = "needs xmllint and the fetched schema: the devcontainer, full.yml"]
fn the_breakouts_ipc2581_validates() {
    if !ready() {
        return;
    }
    let (_d, root) = root();
    replay(
        &root,
        breakout::footprints(),
        breakout::script()
            .into_iter()
            .chain(breakout_board::script())
            .collect(),
    );
    validate(&root, breakout_board::BOARD, false);
}

/// The buck as agent round 7.G laid it out: four layers, a plane and
/// pours, a stackup with dielectrics.
#[test]
#[ignore = "needs xmllint and the fetched schema: the devcontainer, full.yml"]
fn the_bucks_ipc2581_validates() {
    if !ready() {
        return;
    }
    let (_d, root) = root();
    replay(
        &root,
        buck_parts::footprints(),
        buck::script()
            .into_iter()
            .chain(buck_parts::script())
            .chain(buck_board::script())
            .collect(),
    );
    validate(&root, buck_board::BOARD, false);
}

/// The buck fitted to its enclosure (ryueda 9.D): the enclosure's
/// outline, notch and holes, the lid keepout, the round's moves.
#[test]
#[ignore = "needs xmllint and the fetched schema: the devcontainer, full.yml"]
fn the_enclosure_boards_ipc2581_validates() {
    if !ready() {
        return;
    }
    let (_d, root) = root();
    let envelope = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/envelope/enclosure.envelope.json")
        .to_string_lossy()
        .into_owned();
    for (path, bytes) in buck_bodies::models() {
        let at = root.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, bytes).unwrap();
    }
    replay(
        &root,
        buck_bodies::footprints(),
        buck::script()
            .into_iter()
            .chain(buck_parts::script())
            .chain(buck_board::script())
            .chain(enclosure_board::script())
            .map(|a| {
                a.into_iter()
                    .map(|s| s.replace("{envelope}", &envelope))
                    .collect()
            })
            .collect(),
    );
    validate(&root, enclosure_board::BOARD, false);
}

/// The notch board: an outline a part's edge cut notched.
#[test]
#[ignore = "needs xmllint and the fetched schema: the devcontainer, full.yml"]
fn the_notch_boards_ipc2581_validates() {
    if !ready() {
        return;
    }
    let (_d, root) = root();
    replay(
        &root,
        notch_board::footprints(),
        breakout::script()
            .into_iter()
            .chain(breakout_board::script())
            .collect(),
    );
    validate(&root, notch_board::BOARD, false);
}

/// A generated 500-part board, with its one seeded fault.
#[test]
#[ignore = "needs xmllint and the fetched schema: the devcontainer, full.yml"]
fn a_generated_boards_ipc2581_validates() {
    if !ready() {
        return;
    }
    let (_d, root) = root();
    board_gen::write(&root, &board_gen::seeded(5));
    // ryueda 16.F: a back-drilled via in the outline's margin, its DRILL
    // layer spanning from the bottom.
    let pads = ryueda(&root, &["board", "show", "main", "--pads"])["pads"].clone();
    let net = pads
        .as_array()
        .unwrap()
        .iter()
        .find_map(|p| p["net"].as_str())
        .unwrap()
        .to_owned();
    ryueda(
        &root,
        &[
            "board",
            "via",
            "add",
            "main",
            "--net",
            &net,
            "--at",
            "0.6,0.6",
            "--id",
            "bd",
            "--backdrill",
            "top",
            "--allow-errors",
        ],
    );
    validate(&root, "main", true);
}
