//! What full.yml runs in release (ryucad 51.D, design 1504). A test
//! ignored in debug builds (`#[cfg_attr(debug_assertions, ignore …)]`)
//! never runs in ci.yml, whose builds keep debug assertions, so only a
//! release command of full.yml runs it: before 51.D, 84 of them ran in no
//! workflow (#1774). This reads every crate's sources for such tests and
//! full.yml for its `cargo test … --release` commands, and fails naming
//! each test no command runs, by its name (a filter), its whole target
//! (`--test <name>`, `--lib`) or its whole package. A test always ignored
//! with a release-only reason (`#[ignore = "release only…"]`) counts only
//! under `--ignored`. ryu-doc builds in seconds and its tests run in every
//! partition, so a test that drops out is seen on its pull request.

use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn workflow(name: &str) -> String {
    std::fs::read_to_string(root().join(".github/workflows").join(name)).unwrap()
}

/// Each crate's directory under `crates/` and its package's name.
fn packages() -> Vec<(PathBuf, String)> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(root().join("crates")).unwrap() {
        let dir = entry.unwrap().path();
        let Ok(manifest) = std::fs::read_to_string(dir.join("Cargo.toml")) else {
            continue;
        };
        let name = manifest
            .lines()
            .find_map(|l| l.strip_prefix("name = "))
            .unwrap_or_else(|| panic!("{} names no package", dir.display()))
            .trim_matches('"')
            .to_string();
        out.push((dir, name));
    }
    out.sort();
    out
}

/// Every crate with golden hashes is tested under a stamped version, as
/// a release builds it (#1669): a golden that holds the version fails
/// there, in the release gate, before a release build does.
#[test]
fn every_golden_is_tested_under_a_stamped_version() {
    let full = workflow("full.yml");
    let step = full
        .split("name: a stamped version")
        .nth(1)
        .expect("full.yml's golden hashes job has its stamped-version step");
    let line = step
        .lines()
        .find(|l| l.contains("cargo test"))
        .expect("the stamped-version step runs cargo test");
    let words: Vec<&str> = line.split_whitespace().collect();
    let stamped: Vec<&str> = words
        .windows(2)
        .filter(|w| w[0] == "-p")
        .map(|w| w[1])
        .collect();
    let missing: Vec<String> = packages()
        .into_iter()
        .filter(|(dir, _)| dir.join("tests/determinism.rs").is_file())
        .map(|(_, name)| name)
        .filter(|name| !stamped.contains(&name.as_str()))
        .collect();
    assert!(
        missing.is_empty(),
        "full.yml's stamped-version step runs no determinism test of {missing:?}"
    );
}
