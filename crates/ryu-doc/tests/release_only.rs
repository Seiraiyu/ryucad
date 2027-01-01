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

/// Timing bars skipped by name in full.yml (`--exact --skip`) and strict
/// on bars.yml instead, by the owner's ruling A for v0.13.0's gate
/// (release 13): on GitHub's shared runners they went red on time alone.
/// Each is its package, its test target, its name and the variable
/// bars.yml's dispatch sets (`bars`) to make it strict. A release-only
/// test skipped in full.yml and listed nowhere here still fails below.
const TIMING_BARS: &[(&str, &str, &str, &str)] = &[
    (
        "ryucad-app",
        "script_burst",
        "a_window_costs_a_script_little",
        "RYUCAD_BARS",
    ),
    ("ryueda", "bar", "scoped_rules_cost_little", "RYUEDA_BARS"),
    (
        "ryueda",
        "bar",
        "ten_thousand_occurrences_flatten_and_check_within_the_bars",
        "RYUEDA_BARS",
    ),
    (
        "ryueda",
        "bar",
        "a_scale_board_is_checked_and_edited_within_its_bars",
        "RYUEDA_BARS",
    ),
    (
        "ryueda",
        "bar",
        "a_buck_write_answers_its_delta_within_its_bar",
        "RYUEDA_BARS",
    ),
    (
        "ryueda",
        "bar",
        "the_rp2040s_pair_and_route_are_within_their_bars",
        "RYUEDA_BARS",
    ),
    (
        "ryueda",
        "bar",
        "the_bucks_queries_and_swap_are_within_their_bars",
        "RYUEDA_BARS",
    ),
    (
        "ryueda",
        "bar",
        "the_round_2_band_is_within_its_bar",
        "RYUEDA_BARS",
    ),
    (
        "ryueda",
        "bar",
        "testpoints_at_scale_under_their_bar",
        "RYUEDA_BARS",
    ),
    (
        "ryukei",
        "fuzz_regressions",
        "offset_past_curvature_stops_soon_after_its_cancel",
        "RYUKEI_BARS",
    ),
];

/// Whether `t` is one of [`TIMING_BARS`].
fn a_timing_bar(t: &ReleaseOnly) -> bool {
    TIMING_BARS.iter().any(|(package, target, name, _)| {
        t.package == *package
            && t.target == Some(Target::Test(target.to_string()))
            && t.path == *name
    })
}

/// The release-only tests no command of `runs` runs, past the timing
/// bars strict on bars.yml.
fn unrun<'a>(tests: &'a [ReleaseOnly], runs: &[Run]) -> Vec<&'a ReleaseOnly> {
    tests
        .iter()
        .filter(|t| !runs.iter().any(|r| r.runs(t)) && !a_timing_bar(t))
        .collect()
}

/// Every release-only test is run by some release command of full.yml
/// (#1774): a test no command names, by itself, its target or its
/// package, ran nowhere. The timing bars of [`TIMING_BARS`] alone may be
/// skipped, and run strict on bars.yml.
#[test]
fn every_release_only_test_runs_in_full_yml() {
    let runs = runs(&workflow("full.yml"));
    let tests = release_only();
    assert!(
        tests.len() >= 300,
        "only {} release-only tests found: is the scan broken?",
        tests.len()
    );
    let missing: Vec<String> = unrun(&tests, &runs)
        .into_iter()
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

/// Each timing bar left out of full.yml is a release-only test that
/// full.yml really skips (else its line is stale), and bars.yml can run
/// it strict: its file reads the variable bars.yml's dispatch sets, and
/// bars.yml takes the crate, the target, the variable and a filter.
#[test]
fn every_timing_bar_skipped_in_full_yml_is_strict_on_bars_yml() {
    let runs = runs(&workflow("full.yml"));
    let tests = release_only();
    let bars = workflow("bars.yml");
    for input in [
        "crate:",
        "test:",
        "bars:",
        "args:",
        "features:",
        "product:",
        "workflow_dispatch:",
    ] {
        assert!(bars.contains(input), "bars.yml takes no {input}");
    }
    for (package, target, name, var) in TIMING_BARS {
        let t = tests
            .iter()
            .find(|t| {
                t.package == *package
                    && t.target == Some(Target::Test(target.to_string()))
                    && t.path == *name
            })
            .unwrap_or_else(|| panic!("{name} ({package}, {target}) is no release-only test"));
        assert!(
            !runs.iter().any(|r| r.runs(t)),
            "full.yml runs {name}: take it off TIMING_BARS"
        );
        let text = std::fs::read_to_string(root().join(&t.at)).unwrap();
        assert!(text.contains(var), "{} never reads {var}", t.at);
    }
}

/// A release-only test full.yml skips by name, and that isn't a timing
/// bar strict on bars.yml, still counts as run nowhere.
#[test]
fn a_skipped_test_listed_nowhere_still_fails() {
    let runs = runs(
        "        run: cargo test -p ryueda --release --test bar -- --exact \
         --skip a_correctness_test --skip scoped_rules_cost_little\n",
    );
    let test = |path: &str| ReleaseOnly {
        at: "crates/ryueda/tests/bar.rs".into(),
        package: "ryueda".into(),
        target: Some(Target::Test("bar".into())),
        path: path.into(),
        always_ignored: false,
    };
    let tests = [
        test("a_correctness_test"),
        test("scoped_rules_cost_little"),
        test("another_test"),
    ];
    let unrun: Vec<&str> = unrun(&tests, &runs)
        .iter()
        .map(|t| t.path.as_str())
        .collect();
    assert_eq!(unrun, ["a_correctness_test"]);
}

/// nightly.yml runs the release gate itself, by hand and on no schedule
/// (the owner's choice, 2026-12-28), files its reds, and never cancels a
/// run for the next (design 1504).
#[test]
fn the_release_gate_runs_by_hand_and_on_no_schedule() {
    let nightly = workflow("nightly.yml");
    for want in [
        "workflow_dispatch:",
        "uses: ./.github/workflows/full.yml",
        "group: nightly-${{ github.ref }}",
        "sh scripts/nightly-issues.sh",
        "issues: write",
    ] {
        assert!(nightly.contains(want), "nightly.yml lacks {want}");
    }
    assert!(
        !nightly.contains("cancel-in-progress: true"),
        "a slow run would be cancelled by the next"
    );
    for name in ["nightly.yml", "full.yml"] {
        assert!(
            !workflow(name)
                .lines()
                .any(|l| l.trim_start().starts_with("schedule:")),
            "{name} runs on a schedule"
        );
    }
    assert!(
        workflow("fuzz.yml").contains("cron: \"17 3 * * *\""),
        "fuzz.yml lost its nightly run"
    );
}

/// A release command of full.yml naming more than one package or target
/// runs every one of them however the first ends (`--no-fail-fast`): on
/// nightly.yml's first run a red ryucad `--lib` left five targets and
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

/// One part of a debug-test job of full.yml: a line of its matrix,
/// `- { os: …, part: 1, of: 2, tests: "<cargo selection>" }`.
#[derive(Debug)]
struct Part {
    os: String,
    part: usize,
    of: usize,
    tests: String,
}

impl Part {
    /// The words after each `flag` of the selection.
    fn after(&self, flag: &str) -> Vec<&str> {
        let words: Vec<&str> = self.tests.split_whitespace().collect();
        words
            .windows(2)
            .filter(|w| w[0] == flag)
            .map(|w| w[1])
            .collect()
    }

    /// Whether this part tests `package`: named by `-p`, or left in by
    /// `--workspace`.
    fn tests(&self, package: &str) -> bool {
        let named = self.after("-p");
        if named.is_empty() {
            self.tests.contains("--workspace") && !self.after("--exclude").contains(&package)
        } else {
            named.contains(&package)
        }
    }
}

/// `job`'s lines in `workflow`, comments left out.
fn job<'a>(workflow: &'a str, job: &str) -> Vec<&'a str> {
    let head = format!("  {job}:");
    workflow
        .lines()
        .skip_while(|l| *l != head)
        .skip(1)
        .take_while(|l| !l.starts_with("  ") || l.starts_with("   ") || l.trim().is_empty())
        .filter(|l| !l.trim_start().starts_with('#'))
        .collect()
}

/// The entries of `name`'s `include:` list, one a line.
fn entries<'a>(workflow: &'a str, name: &str) -> Vec<&'a str> {
    let depth = |l: &str| l.len() - l.trim_start().len();
    let mut lines = job(workflow, name)
        .into_iter()
        .skip_while(|l| l.trim() != "include:");
    let Some(list) = lines.next() else {
        return Vec::new();
    };
    lines
        .take_while(|l| depth(l) > depth(list))
        .map(str::trim)
        .filter(|l| l.starts_with("- "))
        .collect()
}

/// One entry, `- { os: …, part: …, of: …, tests: "…" }`, or `None` for
/// any other shape.
fn part(entry: &str) -> Option<Part> {
    let mut fields = entry
        .strip_prefix("- { os: ")?
        .strip_suffix(" }")?
        .splitn(4, ", ");
    Some(Part {
        os: fields.next()?.to_string(),
        part: fields.next()?.strip_prefix("part: ")?.parse().ok()?,
        of: fields.next()?.strip_prefix("of: ")?.parse().ok()?,
        tests: fields
            .next()?
            .strip_prefix("tests: \"")?
            .strip_suffix('"')
            .filter(|t| !t.contains('"'))?
            .to_string(),
    })
}

/// The parts `name`'s matrix lists.
fn parts(workflow: &str, name: &str) -> Vec<Part> {
    entries(workflow, name)
        .into_iter()
        .filter_map(part)
        .collect()
}

/// Each step of `name`: its `if:` and its other lines.
fn steps(workflow: &str, name: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut inside = false;
    for line in job(workflow, name) {
        if line == "    steps:" {
            inside = true;
        } else if inside {
            if line.starts_with("      - ") {
                out.push(Default::default());
            }
            let Some(step) = out.last_mut() else { continue };
            let text = line.trim_start().trim_start_matches("- ");
            match text.strip_prefix("if: ") {
                Some(when) => step.0 = when.to_string(),
                None => step.1 += &format!("{text}\n"),
            }
        }
    }
    out
}

/// What is wrong with the debug tests' split: on each platform, and in
/// the devcontainer, every crate must be in exactly one part, with the
/// parts numbered 1 to `of`.
fn split_faults(workflow: &str, crates: &[String]) -> Vec<String> {
    let mut faults = Vec::new();
    for (name, platforms) in [
        (
            "native",
            &[
                "ubuntu-latest",
                "ubuntu-24.04-arm",
                "macos-latest",
                "windows-latest",
            ][..],
        ),
        ("devcontainer", &["ubuntu-latest"][..]),
    ] {
        faults.extend(
            entries(workflow, name)
                .into_iter()
                .filter(|e| part(e).is_none())
                .map(|e| format!("{name}: can't read the part {e}")),
        );
        let all = parts(workflow, name);
        for os in platforms {
            let here: Vec<&Part> = all.iter().filter(|p| p.os == *os).collect();
            let numbers: Vec<usize> = here.iter().map(|p| p.part).collect();
            if here.is_empty()
                || numbers != (1..=here.len()).collect::<Vec<_>>()
                || here.iter().any(|p| p.of != here.len())
            {
                faults.push(format!(
                    "{name} on {os}: its parts are {numbers:?}, not 1 to `of`"
                ));
            }
            for package in crates {
                let n = here.iter().filter(|p| p.tests(package)).count();
                if n != 1 {
                    faults.push(format!("{name} on {os}: {package} is in {n} parts"));
                }
            }
        }
        faults.extend(
            all.iter()
                .filter(|p| !platforms.contains(&p.os.as_str()))
                .map(|p| format!("{name}: {} isn't a platform this test knows", p.os)),
        );
    }
    faults
}

/// Whether a release suite step whose `if:` is `when` runs in part
/// `part` of `of` on `os`; `None` where it doesn't say which part it is
/// in, in a form this knows.
fn suite_runs(when: &str, os: &str, part: usize, of: usize) -> Option<bool> {
    let (platform, own) = when.split_at(when.find("matrix.part")?);
    let here = match platform.strip_suffix(" && ") {
        None if platform.is_empty() => true,
        Some("runner.os == 'macOS'") => os.starts_with("macos"),
        Some(p) => {
            os == p
                .trim_matches(['(', ')'])
                .strip_prefix("matrix.os == '")?
                .strip_suffix('\'')?
        }
        None => return None,
    };
    let own = match own.strip_prefix("matrix.part == ")? {
        "1" => 1,
        "2" => 2,
        "(matrix.of == 3 && 3 || 1)" => [1, 3][usize::from(of == 3)],
        "(matrix.of == 3 && 3 || 2)" => [2, 3][usize::from(of == 3)],
        _ => return None,
    };
    Some(here && part == own)
}

/// What is wrong with the release suites' split: each platform has its
/// parts (three on Windows, two elsewhere), and every cargo step runs in
/// exactly one of them on each platform it runs on.
fn suite_faults(workflow: &str) -> Vec<String> {
    let platforms = [
        ("ubuntu-latest", 2),
        ("ubuntu-24.04-arm", 2),
        ("windows-latest", 3),
        ("macos-latest", 2),
    ];
    let mut want: Vec<String> = platforms
        .iter()
        .flat_map(|(os, of)| {
            (1..=*of).map(move |part| format!("- {{ os: {os}, part: {part}, of: {of} }}"))
        })
        .collect();
    let mut have = entries(workflow, "release-suites");
    want.sort();
    have.sort();
    let mut faults = Vec::new();
    if have != want {
        faults.push(format!("release-suites: its parts are {have:?}"));
    }
    for (when, what) in steps(workflow, "release-suites") {
        if !what.contains("cargo ") {
            continue;
        }
        let ran: Vec<Option<usize>> = platforms
            .iter()
            .map(|(os, of)| {
                (1..=*of)
                    .map(|part| suite_runs(&when, os, part, *of).map(usize::from))
                    .sum()
            })
            .collect();
        // A step for one platform runs on no other; every other step on all.
        let one = when.contains(".os == ");
        let total: Option<usize> = ran.iter().copied().sum();
        if ran.iter().any(|n| n.is_none_or(|n| n > 1))
            || total != Some(if one { 1 } else { platforms.len() })
        {
            faults.push(format!(
                "release-suites: a step not in exactly one part (if: {when:?}): {what}"
            ));
        }
    }
    faults
}

/// What is wrong with the steps `native` runs once a platform: fmt and
/// clippy in part 1 alone, and the burst under Xvfb on the one part of
/// ubuntu-latest that tests ryucad-app.
fn once_faults(workflow: &str) -> Vec<String> {
    let mut faults = Vec::new();
    let steps = steps(workflow, "native");
    let find = |text: &str| -> Vec<&str> {
        steps
            .iter()
            .filter(|(_, what)| what.contains(text))
            .map(|(when, _)| when.as_str())
            .collect()
    };
    for (text, n) in [("cargo fmt ", 1), ("cargo clippy ", 2)] {
        let when = find(text);
        if when != vec!["matrix.part == 1"; n] {
            faults.push(format!("{text}runs if {when:?}, not in part 1 alone"));
        }
    }
    let app = parts(workflow, "native")
        .into_iter()
        .find(|p| p.os == "ubuntu-latest" && p.tests("ryucad-app"))
        .map_or(0, |p| p.part);
    let want = format!("matrix.os == 'ubuntu-latest' && matrix.part == {app}");
    let burst = find("--test burst");
    if burst != [want.as_str()] {
        faults.push(format!("the burst runs if {burst:?}, not if {want}"));
    }
    faults
}

/// What is wrong with macOS's order (ryucad 58.B): `release-only` and
/// `installers` each leave macOS to a job of its own, which runs the same
/// steps, and the installers' waits for the release-only tests', so a
/// short job never takes one of the five macOS runners from a long one.
fn order_faults(workflow: &str) -> Vec<String> {
    let mut faults = Vec::new();
    // A job's own lines, less its steps.
    let head = |name: &str| -> Vec<String> {
        job(workflow, name)
            .into_iter()
            .filter(|l| l.starts_with("    ") && !l.starts_with("      - "))
            .take_while(|l| !l.starts_with("    steps: &"))
            .map(|l| l.trim().to_string())
            .collect()
    };
    let has = |name: &str, line: &str| job(workflow, name).iter().any(|l| l.trim() == line);
    for (name, others, anchor) in [
        (
            "release-only",
            "os: [ubuntu-latest, ubuntu-24.04-arm, windows-latest]",
            "release_only_steps",
        ),
        (
            "installers",
            "os: [ubuntu-latest, windows-latest]",
            "installers_steps",
        ),
    ] {
        let mac = format!("{name}-macos");
        for (job, line) in [
            (name, others.to_string()),
            (name, format!("steps: &{anchor}")),
            (&mac, "os: [macos-latest]".to_string()),
            (&mac, format!("steps: *{anchor}")),
        ] {
            if !has(job, &line) {
                faults.push(format!("{job} has no line `{line}`"));
            }
        }
    }
    // Skipped, the tests would leave the gate green: nothing may skip
    // them. Red, they don't stop the installers, and the gate is red.
    for (name, want) in [
        ("release-only-macos", &[][..]),
        (
            "installers-macos",
            &["needs: release-only-macos", "if: ${{ !cancelled() }}"][..],
        ),
    ] {
        let have: Vec<String> = head(name)
            .into_iter()
            .filter(|l| l.starts_with("if:") || l.starts_with("needs:"))
            .collect();
        if have != want {
            faults.push(format!("{name} waits and runs on {have:?}, not {want:?}"));
        }
    }
    faults
}

fn crates() -> Vec<String> {
    packages().into_iter().map(|(_, name)| name).collect()
}

/// The debug tests' split loses no crate and runs none twice (ryucad
/// 58.A). That a part's crates also keep the features the whole
/// workspace gives them is `scripts/gate-test-list.py features`'s to
/// say: only cargo can, and ci.yml runs it.
#[test]
fn every_crate_runs_in_exactly_one_debug_part() {
    let faults = split_faults(&workflow("full.yml"), &crates());
    assert!(faults.is_empty(), "full.yml:\n  {}", faults.join("\n  "));
    assert!(
        workflow("ci.yml").contains("scripts/gate-test-list.py features"),
        "ci.yml no longer checks the parts' features"
    );
}

/// How many parts each platform's debug tests are in: three where one
/// job was the longest, two on ARM, and on macOS, whose runners are the
/// scarce ones (ryucad 58.B).
#[test]
fn the_longest_platforms_have_three_parts() {
    let full = workflow("full.yml");
    let count = |name: &str, os: &str| parts(&full, name).iter().filter(|p| p.os == os).count();
    for (name, os, want) in [
        ("native", "ubuntu-latest", 3),
        ("native", "windows-latest", 3),
        ("native", "ubuntu-24.04-arm", 2),
        ("native", "macos-latest", 2),
        ("devcontainer", "ubuntu-latest", 3),
    ] {
        assert_eq!(count(name, os), want, "{name} on {os}");
    }
}

#[test]
fn every_release_suite_step_runs_in_exactly_one_part() {
    let full = workflow("full.yml");
    assert!(
        steps(&full, "release-suites").len() > 90,
        "is the scan broken?"
    );
    let faults = suite_faults(&full);
    assert!(faults.is_empty(), "full.yml:\n  {}", faults.join("\n  "));
}

#[test]
fn clippy_and_the_burst_run_once_a_platform() {
    let faults = once_faults(&workflow("full.yml"));
    assert!(faults.is_empty(), "full.yml:\n  {}", faults.join("\n  "));
}

#[test]
fn macos_installers_wait_for_the_release_only_tests() {
    let faults = order_faults(&workflow("full.yml"));
    assert!(faults.is_empty(), "full.yml:\n{}", faults.join("\n"));
}

/// The checks above, each on a full.yml broken for it.
#[test]
fn a_broken_split_is_caught() {
    let full = workflow("full.yml");
    let crates = crates();
    let broken = |from: &str, to: &str| {
        assert!(full.contains(from), "full.yml has no {from:?} to break");
        full.replacen(from, to, 1)
    };
    // In no part: excluded from part 1, named by no other.
    let lost = split_faults(
        &broken(
            "--workspace --exclude",
            "--workspace --exclude ryukei --exclude",
        ),
        &crates,
    );
    assert!(
        lost.iter().any(|f| f.ends_with("ryukei is in 0 parts")),
        "{lost:?}"
    );
    // In two.
    let twice = split_faults(&broken("\"-p ryueda ", "\"-p ryukei -p ryueda "), &crates);
    assert!(
        twice.iter().any(|f| f.ends_with("ryukei is in 2 parts")),
        "{twice:?}"
    );
    // A part gone.
    let gone = split_faults(&broken("part: 1, of: 3", "part: 2, of: 3"), &crates);
    assert!(gone.iter().any(|f| f.contains("not 1 to `of`")), "{gone:?}");
    // A part this can't read is named, not skipped: a field after
    // `tests`, and no `tests`.
    let line = entries(&full, "devcontainer")[1];
    for bad in [
        line.replace("\" }", "\", extra: 1 }"),
        format!("{} }}", line.split_once(", tests").unwrap().0),
    ] {
        let unread = split_faults(&full.replace(line, &bad), &crates);
        assert!(
            unread.contains(&format!("devcontainer: can't read the part {bad}")),
            "{unread:?}"
        );
    }
    // A suite's step in both parts, and a platform with one part.
    let both = suite_faults(&broken(
        "      - if: matrix.part == 1\n        run: cargo test -p ryukei --release --test booleans\n",
        "      - run: cargo test -p ryukei --release --test booleans\n",
    ));
    assert!(
        both.len() == 1 && both[0].contains("--test booleans"),
        "{both:?}"
    );
    // Left as before there was a third part, when `!= 2` meant part 1.
    let left = suite_faults(&broken(
        "matrix.part == 1\n        run: cargo test -p ryukei --release --test booleans\n",
        "matrix.part != 2\n        run: cargo test -p ryukei --release --test booleans\n",
    ));
    assert!(
        left.len() == 1 && left[0].contains("--test booleans"),
        "{left:?}"
    );
    // In Windows' third part and in no other platform's.
    let nowhere = suite_faults(&broken(
        "matrix.part == (matrix.of == 3 && 3 || 1)",
        "matrix.part == 3",
    ));
    assert_eq!(nowhere.len(), 1, "{nowhere:?}");
    // A platform's part gone, and one in a shape this can't read.
    let third = "          - { os: windows-latest, part: 3, of: 3 }\n";
    for to in ["", "          - os: windows-latest\n            part: 3\n"] {
        let gone = suite_faults(&broken(third, to));
        assert!(
            gone.len() == 1 && gone[0].contains("its parts are"),
            "{gone:?}"
        );
    }
    // Clippy in every part but the second, as before there was a third.
    let clippy = once_faults(&broken("if: matrix.part == 1", "if: matrix.part != 2"));
    assert_eq!(clippy.len(), 1, "{clippy:?}");
    // macOS's release-only tests that something could skip, and its
    // installers no longer waiting for them.
    for (from, to) in [
        (
            "  release-only-macos:\n",
            "  release-only-macos:\n    if: inputs.macos\n",
        ),
        ("    needs: release-only-macos\n", ""),
    ] {
        let order = order_faults(&broken(from, to));
        assert!(
            order.len() == 1 && order[0].contains("waits and runs on"),
            "{order:?}"
        );
    }
}

/// What a release's `gate` job is: it may only read, and it asks
/// scripts/full-gate-passed.py from the tagged commit.
const GATE: &str = "    name: full tests needed?
    runs-on: ubuntu-latest
    permissions:
      contents: read
      actions: read
      checks: read
    outputs:
      full: ${{ steps.g.outputs.full }}
    steps:
      - uses: actions/checkout@v4
        with:
          sparse-checkout: scripts
      - id: g
        env:
          GH_TOKEN: ${{ github.token }}
        run: python3 -I scripts/full-gate-passed.py ask";

/// The full tests run unless `gate` said this commit passed them.
const FULL: &str = "    name: full tests
    needs: gate
    if: needs.gate.outputs.full == 'true'
    uses: ./.github/workflows/full.yml";

/// Nothing is published unless they passed, or were skipped because
/// `gate` said so.
const PUBLISH: &str = "    if: >-
      always() && github.ref_type == 'tag'
      && needs.version.result == 'success' && needs.build.result == 'success'
      && needs.gate.result == 'success'
      && (needs.full.result == 'success'
          || (needs.full.result == 'skipped' && needs.gate.outputs.full == 'false'))
    needs: [version, build, gate, full]";

/// Every workflow's file name and text.
fn workflows() -> Vec<(String, String)> {
    let mut out: Vec<_> = std::fs::read_dir(root().join(".github/workflows"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .map(|name| (name.clone(), workflow(&name)))
        .collect();
    out.sort();
    out
}

/// What is wrong with how a release asks whether its commit passed.
fn gate_faults(workflow: &str) -> Vec<String> {
    let text = |name: &str| job(workflow, name).join("\n").trim_end().to_string();
    let mut faults = Vec::new();
    for (name, want) in [("gate", GATE), ("full", FULL)] {
        if text(name) != want {
            faults.push(format!("{name} is not\n{want}\nbut\n{}", text(name)));
        }
    }
    if !text("publish").contains(PUBLISH) {
        faults.push(format!("publish doesn't hold\n{PUBLISH}"));
    }
    faults
}

/// No commit is gated twice (ryucad 58.C): every release asks the same
/// question the same way, and the script knows every workflow that runs
/// the full tests.
#[test]
fn every_release_asks_whether_its_commit_passed() {
    let callers: Vec<_> = workflows()
        .into_iter()
        .filter(|(_, w)| w.contains("uses: ./.github/workflows/full.yml"))
        .collect();
    let script = std::fs::read_to_string(root().join("scripts/full-gate-passed.py")).unwrap();
    let known: Vec<&str> = script
        .lines()
        .skip_while(|l| *l != "WORKFLOWS = [")
        .skip(1)
        .take_while(|l| *l != "]")
        .map(|l| l.trim().trim_matches(['"', ',']))
        .collect();
    let names: Vec<&str> = callers.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(
        known, names,
        "full-gate-passed.py's WORKFLOWS, against the workflows that call full.yml"
    );
    let releases: Vec<_> = callers.iter().filter(|(n, _)| n != "nightly.yml").collect();
    assert_eq!(releases.len(), 4, "{names:?}");
    for (name, text) in releases {
        let faults = gate_faults(text);
        assert!(faults.is_empty(), "{name}: {}", faults.join("\n"));
        // Each way to publish without the tests is caught.
        for (from, to) in [
            ("outputs.full == 'true'", "outputs.full == 'yes'"),
            ("&& needs.gate.result == 'success'", ""),
            (
                "|| (needs.full.result == 'skipped' && needs.gate.outputs.full == 'false'))",
                "|| needs.full.result == 'skipped')",
            ),
            ("full-gate-passed.py ask", "full-gate-passed.py ask || true"),
        ] {
            let broken = text.replacen(from, to, 1);
            assert_ne!(&broken, text, "{name} has no {from}");
            assert!(!gate_faults(&broken).is_empty(), "{name}: {to} passes");
        }
    }
}

/// Packages are installed through scripts/apt-install.sh, which leaves a
/// slow mirror (#2234).
#[test]
fn no_workflow_installs_packages_by_itself() {
    let mut own = Vec::new();
    for (name, text) in workflows() {
        for line in text.lines() {
            if !line.trim_start().starts_with('#') && line.contains("apt-get install") {
                own.push(format!("{name}: {}", line.trim()));
            }
        }
    }
    assert!(
        own.is_empty(),
        "use scripts/apt-install.sh:\n{}",
        own.join("\n")
    );
}

/// `text` as long as it was, its comments blank, and its strings and
/// characters too unless `strings` stay, so braces and calls found in it
/// are code's.
fn blanked(text: &str, strings: bool) -> String {
    let b = text.as_bytes();
    let mut out = b.to_vec();
    let mut blank = |from: usize, to: usize| {
        for c in &mut out[from..to] {
            if *c != b'\n' {
                *c = b' ';
            }
        }
    };
    let word = |i: usize| b[i].is_ascii_alphanumeric() || b[i] == b'_';
    let mut i = 0;
    while i < b.len() {
        let rest = &b[i..];
        let end = if rest.starts_with(b"//") {
            i + rest.iter().position(|c| *c == b'\n').unwrap_or(rest.len())
        } else if rest.starts_with(b"/*") {
            i + text[i..].find("*/").map_or(rest.len(), |n| n + 2)
        } else {
            let raw = b[i] == b'r' && (i == 0 || !word(i - 1) || b[i - 1] == b'b');
            let hashes = rest[1..].iter().take_while(|c| **c == b'#').count();
            let end = if raw && rest.get(1 + hashes) == Some(&b'"') {
                let close = format!("\"{}", "#".repeat(hashes));
                let from = i + hashes + 2;
                from + text[from..].find(&close).unwrap() + close.len()
            } else if b[i] == b'"' {
                let mut j = i + 1;
                while b[j] != b'"' {
                    j += if b[j] == b'\\' { 2 } else { 1 };
                }
                j + 1
            } else if rest.starts_with(b"'\\") {
                i + 3 + rest[3..].iter().position(|c| *c == b'\'').unwrap() + 1
            } else if b[i] == b'\'' {
                // A character, unless it is a lifetime.
                let c = text[i + 1..].chars().next().map_or(1, char::len_utf8);
                if b.get(i + 1 + c) != Some(&b'\'') {
                    i += 1;
                    continue;
                }
                i + c + 2
            } else {
                i += 1;
                continue;
            };
            if strings {
                i = end;
                continue;
            }
            end
        };
        blank(i, end);
        i = end;
    }
    String::from_utf8(out).unwrap()
}

/// How a test is kept out of a plain `cargo test --release`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ignored {
    /// It isn't (one ignored in debug builds alone runs there).
    No,
    Always,
}

/// A test that reads a strict switch, itself or by what it calls in its
/// file.
#[derive(Debug, PartialEq, Eq)]
struct Strict {
    name: String,
    switch: String,
    ignored: Ignored,
}

/// What a test file holds.
struct Scan {
    /// Its functions' and macros' names.
    names: Vec<String>,
    /// Its tests that are always ignored.
    ignored: Vec<String>,
    strict: Vec<Strict>,
}

/// A test file's tests that read a strict switch (`RYU…_BARS`); a `main`
/// is one, for a target with no harness. Calls are found by name, so a test may be listed that only
/// calls a method of a reader's name, never the other way.
fn strict_tests(text: &str) -> Scan {
    struct Item {
        name: String,
        attributes: String,
        body: std::ops::Range<usize>,
        switches: Vec<String>,
    }
    let code = blanked(text, false);
    let said = blanked(text, true);
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    let mut items: Vec<Item> = Vec::new();
    for key in ["fn ", "macro_rules! "] {
        for (at, _) in code.match_indices(key) {
            if code[..at].ends_with(ident) {
                continue;
            }
            let rest = &code[at + key.len()..];
            let name: String = rest.chars().take_while(|c| ident(*c)).collect();
            if name.is_empty() {
                continue;
            }
            // The body opens at the first brace outside the signature's
            // brackets; a declaration ends at a semicolon first.
            let (mut depth, mut open) = (0, None);
            for (i, c) in rest.char_indices() {
                match c {
                    '(' | '[' => depth += 1,
                    ')' | ']' => depth -= 1,
                    '{' if depth == 0 => {
                        open = Some(at + key.len() + i);
                        break;
                    }
                    ';' if depth == 0 => break,
                    _ => {}
                }
            }
            let Some(open) = open else { continue };
            let mut depth = 0;
            let close = code[open..]
                .char_indices()
                .find(|(_, c)| {
                    depth += i32::from(*c == '{') - i32::from(*c == '}');
                    depth == 0
                })
                .map_or(code.len(), |(i, _)| open + i);
            let before = code[..at].rfind(['{', '}', ';']).map_or(0, |i| i + 1);
            items.push(Item {
                name,
                attributes: code[before..at].split_whitespace().collect(),
                body: open..close,
                switches: Vec::new(),
            });
        }
    }
    for (at, _) in said.match_indices("\"RYU") {
        let word = said[at + 1..].split('"').next().unwrap();
        if !word.ends_with("_BARS") {
            continue;
        }
        let mut inside = false;
        for item in items.iter_mut().filter(|i| i.body.contains(&at)) {
            inside = true;
            if !item.switches.iter().any(|s| s == word) {
                item.switches.push(word.to_owned());
            }
        }
        assert!(inside, "{word} is read outside every function");
    }
    // What each item calls: the names before `(` or `!`.
    let called: Vec<std::collections::BTreeSet<&str>> = items
        .iter()
        .map(|i| {
            let body = &code[i.body.clone()];
            body.match_indices(['(', '!'])
                .map(|(at, _)| {
                    let before = body[..at].trim_end();
                    &before[before.trim_end_matches(ident).len()..]
                })
                .collect()
        })
        .collect();
    loop {
        let readers: Vec<(String, Vec<String>)> = items
            .iter()
            .filter(|i| !i.switches.is_empty())
            .map(|i| (i.name.clone(), i.switches.clone()))
            .collect();
        let mut grew = false;
        for (item, called) in items.iter_mut().zip(&called) {
            for (name, switches) in &readers {
                if !called.contains(name.as_str()) {
                    continue;
                }
                for s in switches {
                    if !item.switches.contains(s) {
                        item.switches.push(s.clone());
                        grew = true;
                    }
                }
            }
        }
        if !grew {
            break;
        }
    }
    let strict = items
        .iter()
        .filter(|i| i.attributes.contains("#[test]") || i.name == "main")
        .flat_map(|i| {
            i.switches.iter().map(|switch| Strict {
                name: i.name.clone(),
                switch: switch.clone(),
                ignored: if i.attributes.contains("#[ignore") {
                    Ignored::Always
                } else {
                    Ignored::No
                },
            })
        })
        .collect();
    let always = |i: &&Item| i.attributes.contains("#[ignore");
    Scan {
        ignored: items
            .iter()
            .filter(always)
            .map(|i| i.name.clone())
            .collect(),
        names: items.into_iter().map(|i| i.name).collect(),
        strict,
    }
}

/// A row of scripts/release-bars.txt.
#[derive(Debug)]
struct Row {
    product: String,
    place: String,
    package: String,
    target: String,
    switch: String,
    /// The tests it names; none is the whole target.
    tests: Vec<String>,
    /// `--ignored`, the tests always ignored and only those, or
    /// `--include-ignored`, all; empty, the others.
    which: String,
    why: String,
}

impl Row {
    /// Whether this row runs `t`, or names it as left to a person.
    fn covers(&self, t: &Strict) -> bool {
        self.switch == t.switch
            && (self.tests.is_empty() || self.tests.contains(&t.name))
            && (self.place == "hand"
                || match self.which.as_str() {
                    "" => t.ignored == Ignored::No,
                    "--ignored" => t.ignored == Ignored::Always,
                    _ => true,
                })
    }
}

fn rows_of(text: &str) -> Vec<Row> {
    text.lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| {
            let c: Vec<&str> = l.split('|').map(str::trim).collect();
            let [
                product,
                place,
                package,
                target,
                switch,
                _features,
                _corpus,
                tests,
                why,
            ] = c[..]
            else {
                panic!("release-bars.txt: not nine columns: {l}");
            };
            let (flags, tests): (Vec<&str>, Vec<&str>) =
                tests.split_whitespace().partition(|w| w.starts_with("--"));
            assert!(
                ["", "--ignored", "--include-ignored"].contains(&flags.join(" ").as_str()),
                "release-bars.txt: {l}"
            );
            Row {
                product: product.into(),
                place: place.into(),
                package: package.into(),
                target: target.into(),
                switch: switch.into(),
                tests: tests.into_iter().map(str::to_owned).collect(),
                which: flags.join(" "),
                why: why.into(),
            }
        })
        .collect()
}

/// Every test that reads a strict switch is among the runs a release
/// needs, or among those left to a person, with the reason: the gate's
/// shared runners may only warn about a time, so a test missing there is
/// judged nowhere. It goes by test, so an ignored one beside others that
/// run is seen. And every row names a target that reads its switch, and
/// tests that are in it.
#[test]
fn every_strict_switch_is_run_before_a_release() {
    let list = std::fs::read_to_string(root().join("scripts/release-bars.txt")).unwrap();
    let rows = rows_of(&list);
    let script = std::fs::read_to_string(root().join("scripts/release-bars.sh")).unwrap();
    let bars = workflow("bars.yml");
    let mut missing = Vec::new();
    let mut found = 0;
    let mut targets = std::collections::BTreeMap::new();
    for (dir, package) in packages() {
        if package == "ryu-doc" {
            continue;
        }
        let mut files = Vec::new();
        rust_files(&dir.join("tests"), &mut files);
        for file in files {
            let text = std::fs::read_to_string(&file).unwrap();
            let scan = strict_tests(&text);
            let (Some(Target::Test(target)), _) = target_of(file.strip_prefix(&dir).unwrap())
            else {
                assert!(
                    !text.contains(concat!("_BARS", "\"")),
                    "{}: read a strict switch in the test's own file, where this finds the \
                     tests that do",
                    file.display()
                );
                continue;
            };
            found += scan.strict.len();
            for t in &scan.strict {
                if !rows
                    .iter()
                    .any(|r| r.package == package && r.target == target && r.covers(t))
                {
                    missing.push(format!(
                        "  {package} {target} {} ({}{})",
                        t.name,
                        t.switch,
                        if t.ignored == Ignored::Always {
                            ", ignored"
                        } else {
                            ""
                        }
                    ));
                }
            }
            targets.insert((package.clone(), target), (scan, text));
        }
    }
    assert!(
        found >= 150,
        "only {found} strict tests found: is the scan broken?"
    );
    assert!(
        missing.is_empty(),
        "no row of scripts/release-bars.txt runs these, or names them as run by hand:\n{}",
        missing.join("\n")
    );
    let mut unnamed = Vec::new();
    for r in &rows {
        assert!(
            ["bars", "devcontainer", "hand"].contains(&r.place.as_str()),
            "{r:?}"
        );
        assert_eq!(r.place == "hand", !r.why.is_empty(), "{r:?}: the reason");
        assert!(
            bars.contains(&r.product),
            "bars.yml takes no product {}",
            r.product
        );
        let (scan, text) = targets
            .get(&(r.package.clone(), r.target.clone()))
            .unwrap_or_else(|| panic!("{r:?}: no such test target"));
        assert!(
            // One left to a person by name may print a time and judge nothing.
            scan.strict.iter().any(|t| r.covers(t)) || (r.place == "hand" && !r.tests.is_empty()),
            "{r:?}: no strict test of it reads {}",
            r.switch
        );
        for name in &r.tests {
            assert!(scan.names.contains(name), "{r:?}: no test {name}");
        }
        if r.place == "hand" {
            continue;
        }
        // The script's judge fails on a test left ignored that no other row
        // names, so what this run leaves out is always written down.
        if r.tests.is_empty() && r.which.is_empty() {
            for name in &scan.ignored {
                if !rows.iter().any(|o| {
                    o.package == r.package && o.target == r.target && o.tests.contains(name)
                }) {
                    unnamed.push(format!("  {} {} {name}", r.package, r.target));
                }
            }
        }
        // A test whose files are missing fails there rather than skip.
        for (at, _) in text.match_indices("_REQUIRE_") {
            let word = |c: char| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_';
            let from = text[..at].trim_end_matches(word).len();
            let name: String = text[from..].chars().take_while(|c| word(*c)).collect();
            assert!(
                script.contains(&format!("{name}=1")),
                "{r:?}: scripts/release-bars.sh doesn't set {name}"
            );
        }
    }
    assert!(
        unnamed.is_empty(),
        "ignored in a row that names no tests, and named by no other:\n{}",
        unnamed.join("\n")
    );
}

/// The scan above sees a switch through a helper and a macro, an ignored
/// test beside one that runs, and nothing in a string or a comment.
#[test]
fn a_strict_test_left_out_is_found() {
    let text = r##"
        fn strict() -> bool { std::env::var("RYUX_BARS").is_ok() }
        macro_rules! in_time { ($m:expr) => { assert!($m || !strict()) }; }
        fn plain<'a>(x: &'a [u8; 2]) -> char { '}' }
        #[test]
        fn runs() { in_time!(true); }
        #[test]
        #[ignore = "a quiet machine; } by hand"]
        fn left_out() { let s = "{"; if strict() {} }
        #[test]
        #[cfg_attr(IN_DEBUG, ignore = "slow")]
        fn released() { strict(); }
        // strict()
        #[test]
        fn neither() { let strict = "strict()"; plain(b"ab"); }
    "##;
    let Scan {
        names,
        ignored,
        strict,
    } = strict_tests(text);
    assert_eq!(ignored, ["left_out"]);
    assert!(names.contains(&"neither".to_owned()));
    let t = |name: &str, ignored| Strict {
        name: name.into(),
        switch: "RYUX_BARS".into(),
        ignored,
    };
    assert_eq!(
        strict,
        [
            t("runs", Ignored::No),
            t("left_out", Ignored::Always),
            t("released", Ignored::No)
        ]
    );
    let covered = |row: &str| -> Vec<bool> {
        let rows = rows_of(row);
        strict
            .iter()
            .map(|t| rows.iter().any(|r| r.covers(t)))
            .collect()
    };
    let whole = "p | bars | c | t | RYUX_BARS | | | |";
    assert_eq!(covered(whole), [true, false, true]);
    assert_eq!(
        covered("p | bars | c | t | RYUX_BARS | | | --ignored |"),
        [false, true, false]
    );
    assert_eq!(
        covered("p | bars | c | t | RYUX_BARS | | | --include-ignored |"),
        [true; 3]
    );
    assert_eq!(
        covered("p | bars | c | t | RYUX_BARS | | | left_out |"),
        [false; 3]
    );
    assert_eq!(
        covered(&format!(
            "{whole}\np | hand | c | t | RYUX_BARS | | | left_out | why"
        )),
        [true; 3]
    );
}
