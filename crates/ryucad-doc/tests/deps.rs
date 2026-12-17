//! ryucad-doc is a file format. Readers of projects (ryupdm, and ryuplm
//! through ryupdm's `cad`) build it without the kernel (ryucad 48, #978).
//! No crate it depends on, at any depth, is the kernel, the sketch or mate
//! solver, STEP or ryucad. The walk follows each workspace crate's
//! `[dependencies]` (plain and per target) by path. External crates can't
//! be the kernel. Dev-dependencies are not followed: tests may use what
//! they like, and Cargo.lock lists them with the rest, which is why the
//! walk reads manifests rather than the lock.

use std::collections::BTreeSet;
use std::path::Path;

const NEVER: [&str; 6] = [
    "ryukei",
    "ryusketch",
    "ryumate",
    "ryukei-testkit",
    "ryustep",
    "ryucad",
];

/// The path dependencies a manifest's `[dependencies]` sections name, as
/// (package name, folder under crates/).
fn path_deps(toml: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut inside = false;
    for line in toml.lines().map(str::trim) {
        if line.starts_with('[') {
            inside = line == "[dependencies]"
                || (line.starts_with("[target.") && line.ends_with(".dependencies]"));
            continue;
        }
        if !inside || line.starts_with('#') {
            continue;
        }
        if let Some((name, rest)) = line.split_once('=')
            && let Some(p) = rest.split("path = \"").nth(1)
        {
            let dir = p.split('"').next().unwrap().trim_start_matches("../");
            out.push((name.trim().to_owned(), dir.to_owned()));
        }
    }
    out
}

#[test]
fn no_kernel_at_any_depth() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut seen = BTreeSet::new();
    let mut todo = vec![("ryucad-doc".to_owned(), "ryucad-doc".to_owned())];
    while let Some((name, dir)) = todo.pop() {
        assert!(!NEVER.contains(&name.as_str()), "ryucad-doc reaches {name}");
        if !seen.insert(dir.clone()) {
            continue;
        }
        let toml = std::fs::read_to_string(crates.join(&dir).join("Cargo.toml")).unwrap();
        todo.extend(path_deps(&toml));
    }
    for want in ["ryu-doc", "ryu-math", "ryu-name", "ryu-standards"] {
        assert!(seen.contains(want), "the walk missed {want}: {seen:?}");
    }
}
