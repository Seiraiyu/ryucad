//! The enclosure as the round left it (ryueda 9.D): ryucad's corpus
//! project `enclosure` copied out of the repository, the round's PCBA
//! folder (`tests/data/pcba/enclosure`, which ryueda's golden writes)
//! beside it, and the round's ryucad writes (`enclosure_round.rs`)
//! replayed through the ryucad binary `exe`, in process (no daemon).
//! Included by ryucad's `tests/enclosure.rs` and ryukei-bench's
//! `tests/step.rs`, both of which sit in `crates/`.

#![allow(dead_code)]

use std::path::{Path, PathBuf};

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let target = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy(&e.path(), &target);
        } else {
            std::fs::copy(e.path(), target).unwrap();
        }
    }
}

/// `ryucad ARGS` in `root`, in process, with its folders under `dir`:
/// its whole envelope, whatever it answered.
pub fn ryucad(exe: &Path, root: &Path, dir: &Path, args: &[&str]) -> serde_json::Value {
    let out = std::process::Command::new(exe)
        .args(args)
        .current_dir(root)
        .env("RYUCAD_NO_DAEMON", "1")
        .env("RYUCAD_RUNTIME_DIR", dir.join("run"))
        .env("RYUCAD_CONFIG_DIR", dir.join("config"))
        .env("RYUCAD_CACHE_DIR", dir.join("cache"))
        .env("GIT_CEILING_DIRECTORIES", dir)
        .output()
        .unwrap();
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "ryucad {}: {e}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr)
        )
    })
}

/// `<dir>/enclosure`, the project, after the round's writes.
pub fn replay(exe: &Path, dir: &Path, script: Vec<Vec<String>>) -> PathBuf {
    let ryucad_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../ryucad");
    let root = dir.join("enclosure");
    copy(&ryucad_dir.join("tests/corpus/enclosure"), &root);
    let pcba = dir.join("pcba");
    copy(&ryucad_dir.join("tests/data/pcba/enclosure"), &pcba);
    let pcba = pcba.to_string_lossy().into_owned();
    for args in script {
        let args: Vec<String> = args
            .into_iter()
            .map(|a| a.replace("{pcba}", &pcba))
            .collect();
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let v = ryucad(exe, &root, dir, &args);
        assert_eq!(v["ok"], true, "ryucad {}: {v}", args.join(" "));
    }
    root
}
