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
/// A test target, as `cargo test` selects one.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Target {
    Lib,
    Test(String),
}

/// A release-only test: its file, its package, its target (`None` when
/// its path doesn't tell, a module shared by several), the path libtest
/// names it by, and whether only `--ignored` runs it.
#[derive(Debug)]
struct ReleaseOnly {
    at: String,
    package: String,
    target: Option<Target>,
    path: String,
    always_ignored: bool,
}

/// One `cargo test … --release` command of a workflow.
#[derive(Debug, Default)]
struct Run {
    packages: Vec<String>,
    targets: Vec<Target>,
    filters: Vec<String>,
    skips: Vec<String>,
    ignored: bool,
    no_fail_fast: bool,
    /// The command as written, for messages.
    line: String,
}

impl Run {
    /// Whether this command runs `t`.
    fn runs(&self, t: &ReleaseOnly) -> bool {
        let Some(target) = &t.target else {
            return false;
        };
        self.packages.contains(&t.package)
            && (self.targets.is_empty() || self.targets.contains(target))
            && (self.filters.is_empty() || self.filters.iter().any(|f| t.path.contains(f.as_str())))
            && !self.skips.iter().any(|s| t.path.contains(s.as_str()))
            && (!t.always_ignored || self.ignored)
    }
}

/// Every `cargo test … --release` command in `workflow`, comments left
/// out, each cut at the shell's `||`, `&&` or `;`.
fn runs(workflow: &str) -> Vec<Run> {
    workflow
        .lines()
        .filter(|l| !l.trim_start().starts_with('#'))
        .filter_map(|line| {
            let (_, rest) = line.split_once("cargo test ")?;
            let rest = rest.split(['|', '&', ';']).next().unwrap_or_default();
            let words: Vec<&str> = rest.split_whitespace().collect();
            if !words.contains(&"--release") {
                return None;
            }
            let mut run = Run {
                line: format!("cargo test {}", rest.trim()),
                ..Run::default()
            };
            let mut after = false;
            let mut i = 0;
            while i < words.len() {
                let next = words.get(i + 1).map(|w| w.to_string());
                match (after, words[i]) {
                    (false, "--") => after = true,
                    (false, "-p" | "--package") => {
                        run.packages.extend(next);
                        i += 1;
                    }
                    (false, "--test") => {
                        run.targets.extend(next.map(Target::Test));
                        i += 1;
                    }
                    (false, "--lib") => run.targets.push(Target::Lib),
                    (false, "--no-fail-fast") => run.no_fail_fast = true,
                    (false, "--features" | "--target" | "--profile") => i += 1,
                    (true, "--skip") => {
                        run.skips.extend(next);
                        i += 1;
                    }
                    (true, "--test-threads") => i += 1,
                    (true, "--ignored" | "--include-ignored") => run.ignored = true,
                    (_, w) if w.starts_with('-') => {}
                    (_, w) => run.filters.push(w.to_string()),
                }
                i += 1;
            }
            Some(run)
        })
        .collect()
}

/// Every `.rs` file under `dir`, in order.
fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.map(|e| e.unwrap().path()).collect();
    paths.sort();
    for p in paths {
        if p.is_dir() {
            rust_files(&p, out);
        } else if p.extension().is_some_and(|e| e == "rs") {
            out.push(p);
        }
    }
}

/// The target `file` (relative to its crate) is built in, and its
/// module's path within it.
fn target_of(rel: &Path) -> (Option<Target>, String) {
    let parts: Vec<String> = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    let stem = |s: &str| s.strip_suffix(".rs").unwrap_or(s).to_string();
    match parts.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["tests", file] => (Some(Target::Test(stem(file))), String::new()),
        ["tests", dir, "main.rs"] => (Some(Target::Test(dir.to_string())), String::new()),
        ["src", "main.rs"] | ["src", "bin", ..] | ["tests", ..] => (None, String::new()),
        ["src", ref rest @ ..] => {
            let module: Vec<String> = rest
                .iter()
                .filter(|p| !matches!(**p, "lib.rs" | "mod.rs"))
                .map(|p| stem(p))
                .collect();
            (Some(Target::Lib), module.join("::"))
        }
        _ => (None, String::new()),
    }
}

/// Every release-only test in the workspace's crates.
fn release_only() -> Vec<ReleaseOnly> {
    let mut found = Vec::new();
    for (dir, package) in packages() {
        let mut files = Vec::new();
        rust_files(&dir.join("src"), &mut files);
        rust_files(&dir.join("tests"), &mut files);
        for file in files {
            let rel = file.strip_prefix(&dir).unwrap();
            let (target, module) = target_of(rel);
            let text = std::fs::read_to_string(&file).unwrap();
            // Line comments out and whitespace squeezed, so an attribute
            // reads the same however rustfmt wrapped it.
            let flat = text
                .lines()
                .filter(|l| !l.trim_start().starts_with("//"))
                .collect::<Vec<_>>()
                .join(" ");
            let flat = flat
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .replace("( ", "(")
                .replace(" )", ")")
                .replace(" ,", ",")
                .replace(", ", ",");
            // Split, so this file's own source holds neither.
            for (marker, close, always_ignored) in [
                (
                    concat!("#[cfg_attr(", "debug_assertions,ignore"),
                    ")]",
                    false,
                ),
                ("#[ignore = \"release only", "\"]", true),
            ] {
                let mut from = 0;
                while let Some(at) = flat[from..].find(marker) {
                    let start = from + at + marker.len();
                    let end = start + flat[start..].find(close).unwrap_or(0);
                    let f = end
                        + flat[end..]
                            .find(" fn ")
                            .expect("a test after its attribute")
                        + 4;
                    let name: String = flat[f..]
                        .chars()
                        .take_while(|c| c.is_alphanumeric() || *c == '_')
                        .collect();
                    let path = if module.is_empty() {
                        name
                    } else {
                        format!("{module}::{name}")
                    };
                    found.push(ReleaseOnly {
                        at: format!(
                            "crates/{}/{}",
                            dir.file_name().unwrap().to_string_lossy(),
                            rel.display()
                        ),
                        package: package.clone(),
                        target: target.clone(),
                        path,
                        always_ignored,
                    });
                    from = f;
                }
            }
        }
    }
    found
}

/// Every release-only test is run by some release command of full.yml
/// (#1774): a test no command names, by itself, its target or its
/// package, ran nowhere.
#[test]
fn every_release_only_test_runs_in_full_yml() {
    let runs = runs(&workflow("full.yml"));
    let tests = release_only();
    assert!(
        tests.len() >= 300,
        "only {} release-only tests found: is the scan broken?",
        tests.len()
    );
    let missing: Vec<String> = tests
        .iter()
        .filter(|t| !runs.iter().any(|r| r.runs(t)))
        .map(|t| match &t.target {
            Some(target) => format!("  {} ({}, {target:?}) in {}", t.path, t.package, t.at),
            None => format!(
                "  {} in {}: its target can't be told from its path",
                t.path, t.at
            ),
        })
        .collect();
    assert!(
        missing.is_empty(),
        "full.yml runs {} of {} release-only tests nowhere; name each in a release \
         command of full.yml, or its whole target:\n{}",
        missing.len(),
        tests.len(),
        missing.join("\n")
    );
}
/// The nightly runs the release gate itself on main, files its reds, and
/// never cancels a slow night for the next (design 1504).
#[test]
fn the_nightly_runs_the_release_gate() {
    let nightly = workflow("nightly.yml");
    for want in [
        "cron: \"7 1 * * *\"",
        "workflow_dispatch:",
        "uses: ./.github/workflows/full.yml",
        "group: nightly",
        "sh scripts/nightly-issues.sh",
        "issues: write",
    ] {
        assert!(nightly.contains(want), "nightly.yml lacks {want}");
    }
    assert!(
        !nightly.contains("cancel-in-progress: true"),
        "a slow night would be cancelled by the next"
    );
    assert!(
        workflow("full.yml").contains("nightly on main"),
        "full.yml's header still says it runs only before a release"
    );
}

/// A release command of full.yml naming more than one package or target
/// runs every one of them however the first ends (`--no-fail-fast`): on
/// the nightly's first run a red ryucad `--lib` left five targets and
/// six release-only tests unrun (ryucad 51.D review).
#[test]
fn every_release_command_of_several_targets_runs_them_all() {
    let short: Vec<String> = runs(&workflow("full.yml"))
        .into_iter()
        .filter(|r| r.packages.len() * r.targets.len().max(1) > 1 && !r.no_fail_fast)
        .map(|r| r.line)
        .collect();
    assert!(
        short.is_empty(),
        "full.yml's release commands of several targets stop at the first red; give each --no-fail-fast:\n  {}",
        short.join("\n  ")
    );
}
