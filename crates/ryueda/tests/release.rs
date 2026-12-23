//! The repository's release lines, ryucad's, ryueda's, ryudfm's and
//! ryuplm's: each release workflow is triggered by its own tags only,
//! ryueda's, ryudfm's and ryuplm's releases never take ryucad's "latest", a
//! release is a prerelease only when its version has a suffix (#1214), and
//! `scripts/stamp-version.sh` reads every line's tags.

use std::path::{Path, PathBuf};

/// The repository's root.
fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Runs `scripts/stamp-version.sh ARG` on a copy of the workspace's
/// manifests and the Python client's `pyproject.toml`: its exit code, what
/// it printed, and the root manifest and `python/pyproject.toml` after.
#[cfg(unix)]
fn stamp(arg: &str) -> (i32, String, String, String) {
    let tmp = tempfile::tempdir().unwrap();
    let root = root();
    std::fs::copy(root.join("Cargo.toml"), tmp.path().join("Cargo.toml")).unwrap();
    std::fs::copy(root.join("Cargo.lock"), tmp.path().join("Cargo.lock")).unwrap();
    for crate_dir in std::fs::read_dir(root.join("crates")).unwrap() {
        let crate_dir = crate_dir.unwrap().path();
        let manifest = crate_dir.join("Cargo.toml");
        if manifest.is_file() {
            let to = tmp
                .path()
                .join("crates")
                .join(crate_dir.file_name().unwrap());
            std::fs::create_dir_all(&to).unwrap();
            std::fs::copy(&manifest, to.join("Cargo.toml")).unwrap();
        }
    }
    std::fs::create_dir_all(tmp.path().join("python")).unwrap();
    std::fs::copy(
        root.join("python/pyproject.toml"),
        tmp.path().join("python/pyproject.toml"),
    )
    .unwrap();
    let out = std::process::Command::new("sh")
        .arg(root.join("scripts/stamp-version.sh"))
        .arg(arg)
        .current_dir(tmp.path())
        .output()
        .unwrap();
    let manifest = std::fs::read_to_string(tmp.path().join("Cargo.toml")).unwrap();
    let pyproject = std::fs::read_to_string(tmp.path().join("python/pyproject.toml")).unwrap();
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr),
        manifest,
        pyproject,
    )
}

#[cfg(unix)]
#[test]
fn stamp_version_reads_every_lines_tags() {
    for (arg, version) in [
        ("1.2.3", "1.2.3"),
        ("v1.2.3", "1.2.3"),
        ("ryueda-v1.2.3", "1.2.3"),
        ("ryueda-v0.1.0-pre.4", "0.1.0-pre.4"),
        ("ryudfm-v1.2.3", "1.2.3"),
        ("ryudfm-v0.1.0-pre.2", "0.1.0-pre.2"),
        ("ryuplm-v1.2.3", "1.2.3"),
        ("ryuplm-v0.1.0-pre.2", "0.1.0-pre.2"),
    ] {
        let (code, printed, manifest, _) = stamp(arg);
        assert_eq!(code, 0, "{arg}: {printed}");
        assert!(
            printed.contains(&format!("stamped {version}")),
            "{arg}: {printed}"
        );
        assert!(
            manifest.contains(&format!("\nversion = \"{version}\"")),
            "{arg}: the workspace isn't stamped"
        );
    }
    // Another product's tag is no version.
    for arg in [
        "ryucad-v1.2.3",
        "ryueda-1.2.3",
        "ryudfm-1.2.3",
        "ryuplm-1.2.3",
        "vx",
    ] {
        let (code, printed, _, _) = stamp(arg);
        assert_eq!(code, 2, "{arg}: {printed}");
        assert!(printed.contains("not a version"), "{arg}: {printed}");
    }
}

/// The version line of a `pyproject.toml`: its first `version = "…"`.
#[cfg(unix)]
fn python_version(pyproject: &str) -> &str {
    pyproject
        .lines()
        .find_map(|l| l.strip_prefix("version = \""))
        .and_then(|rest| rest.strip_suffix('"'))
        .expect("a version line")
}

/// Design 697: ryucad's tags stamp the Python client in PEP 440's form;
/// a bare version (every release workflow's build jobs, full.yml's
/// 9.9.9-ci) and the other lines' tags leave it at 0.0.0.
#[cfg(unix)]
#[test]
fn ryucads_tags_stamp_the_python_client_in_pep_440() {
    for (arg, python) in [
        ("v1.2.3", "1.2.3"),
        ("v0.11.0-pre.4", "0.11.0rc4"),
        ("v0.11.0-pre.0", "0.11.0rc0"),
        ("v0.0.0-dev", "0.0.0.dev0"),
        ("1.2.3", "0.0.0"),
        ("0.11.0-pre.4", "0.0.0"),
        ("9.9.9-ci", "0.0.0"),
        ("ryueda-v1.2.3", "0.0.0"),
        ("ryudfm-v0.1.0-pre.2", "0.0.0"),
        ("ryuplm-v0.1.0-pre.2", "0.0.0"),
    ] {
        let (code, printed, _, pyproject) = stamp(arg);
        assert_eq!(code, 0, "{arg}: {printed}");
        assert_eq!(python_version(&pyproject), python, "{arg}: {printed}");
        assert_eq!(
            printed.contains(&format!("stamped python {python}")),
            python != "0.0.0",
            "{arg}: {printed}"
        );
    }
    // Any other suffix has no PEP 440 form here: refused before anything
    // is written, Cargo's files included.
    for arg in [
        "v12.34.56-rc.1",
        "v1.2.3-pre.01",
        "v1.2.3-pre",
        "v1.2.3-dev.1",
    ] {
        let (code, printed, manifest, pyproject) = stamp(arg);
        assert_eq!(code, 2, "{arg}: {printed}");
        assert!(printed.contains("no PEP 440 form"), "{arg}: {printed}");
        assert!(
            manifest.contains("\nversion = \"0.0.0\""),
            "{arg}: the workspace was stamped"
        );
        assert_eq!(python_version(&pyproject), "0.0.0", "{arg}");
    }
}

/// A workflow file under `.github/workflows`.
fn workflow(name: &str) -> String {
    std::fs::read_to_string(root().join(".github/workflows").join(name)).unwrap()
}

/// The tag patterns a workflow's `push` trigger lists: its `tags: [...]`.
fn tag_patterns(workflow: &str) -> Vec<String> {
    let line = workflow
        .lines()
        .find(|l| l.trim_start().starts_with("tags:"))
        .expect("a tags trigger");
    line.split('"')
        .skip(1)
        .step_by(2)
        .map(str::to_owned)
        .collect()
}

/// One piece of a filter pattern and how many times it repeats.
enum Atom {
    Char(char),
    Class(Vec<(char, char)>),
    /// `*`: anything but `/`.
    Star,
}

impl Atom {
    fn takes(&self, c: char) -> bool {
        match self {
            Atom::Char(x) => *x == c,
            Atom::Class(ranges) => ranges.iter().any(|&(lo, hi)| lo <= c && c <= hi),
            Atom::Star => c != '/',
        }
    }
}

/// Whether GitHub's filter pattern matches `text`, as far as the release
/// triggers use its syntax: `*`, classes such as `[0-9]`, `+` (one or more
/// of what precedes it) and `?` (zero or one); anything else is literal.
fn matches(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let mut pieces = Vec::new();
    let mut i = 0;
    while i < p.len() {
        let atom = match p[i] {
            '*' => {
                i += 1;
                Atom::Star
            }
            '[' => {
                let end = i + p[i..].iter().position(|&c| c == ']').expect("a class ends");
                let body = &p[i + 1..end];
                let mut ranges = Vec::new();
                let mut j = 0;
                while j < body.len() {
                    if j + 2 < body.len() && body[j + 1] == '-' {
                        ranges.push((body[j], body[j + 2]));
                        j += 3;
                    } else {
                        ranges.push((body[j], body[j]));
                        j += 1;
                    }
                }
                i = end + 1;
                Atom::Class(ranges)
            }
            c => {
                i += 1;
                Atom::Char(c)
            }
        };
        let (min, max) = match p.get(i) {
            Some('+') => {
                i += 1;
                (1, usize::MAX)
            }
            Some('?') => {
                i += 1;
                (0, 1)
            }
            _ if matches!(atom, Atom::Star) => (0, usize::MAX),
            _ => (1, 1),
        };
        pieces.push((atom, min, max));
    }
    fn go(pieces: &[(Atom, usize, usize)], text: &[char]) -> bool {
        let Some(((atom, min, max), rest)) = pieces.split_first() else {
            return text.is_empty();
        };
        let mut n = 0;
        loop {
            if n >= *min && go(rest, &text[n..]) {
                return true;
            }
            if n == *max || n == text.len() || !atom.takes(text[n]) {
                return false;
            }
            n += 1;
        }
    }
    go(&pieces, &text.chars().collect::<Vec<_>>())
}

#[test]
fn filter_patterns_match_as_github_reads_them() {
    assert!(matches("v[0-9]+.[0-9]+.[0-9]+*", "v0.7.0"));
    assert!(matches("v[0-9]+.[0-9]+.[0-9]+*", "v10.2.33-pre.1"));
    assert!(!matches("v[0-9]+.[0-9]+.[0-9]+*", "v0.7"));
    assert!(!matches("v[0-9]+.[0-9]+.[0-9]+*", "xv0.7.0"));
    assert!(!matches("v[0-9]+.[0-9]+.[0-9]+*", "v0.7.0/x"));
    assert!(matches("a?b", "b") && matches("a?b", "ab") && !matches("a?b", "aab"));
}

/// Each release line's workflow and the tags it must take.
const LINES: [(&str, &[&str]); 4] = [
    (
        "release.yml",
        &["v0.7.0", "v0.7.0-pre.2", "v1.0.0", "v12.34.56-rc.1"],
    ),
    (
        "ryueda-release.yml",
        &["ryueda-v0.1.0", "ryueda-v0.1.0-pre.1", "ryueda-v2.10.3"],
    ),
    (
        "ryudfm-release.yml",
        &["ryudfm-v0.1.0", "ryudfm-v0.1.0-pre.1", "ryudfm-v2.10.3"],
    ),
    (
        "ryuplm-release.yml",
        &["ryuplm-v0.1.0", "ryuplm-v0.1.0-pre.1", "ryuplm-v2.10.3"],
    ),
];

#[test]
fn each_release_workflow_takes_only_its_own_tags() {
    let fires = |patterns: &[String], tag: &str| patterns.iter().any(|p| matches(p, tag));
    let patterns: Vec<Vec<String>> = LINES
        .iter()
        .map(|(file, _)| tag_patterns(&workflow(file)))
        .collect();
    for (i, (file, tags)) in LINES.iter().enumerate() {
        for tag in *tags {
            assert!(fires(&patterns[i], tag), "{file} misses {tag}");
            for (j, (other, _)) in LINES.iter().enumerate() {
                if j != i {
                    assert!(!fires(&patterns[j], tag), "{other} takes {tag}");
                }
            }
        }
    }
    for tag in [
        "ryupdm/bracket/A",
        "ryueda-0.1.0",
        "ryudfm-0.1.0",
        "ryuplm-0.1.0",
        "ryucad-v0.1.0",
        "v0.1",
    ] {
        for (j, (file, _)) in LINES.iter().enumerate() {
            assert!(!fires(&patterns[j], tag), "{file} takes {tag}");
        }
    }
}

#[test]
fn other_lines_leave_ryucads_latest_alone() {
    // install.sh and install.ps1 fetch releases/latest: a ryueda, ryudfm
    // or ryuplm release marked latest, or carrying ryucad's installers,
    // would break them.
    for file in [
        "ryueda-release.yml",
        "ryudfm-release.yml",
        "ryuplm-release.yml",
    ] {
        let text = workflow(file);
        assert!(text.contains("--latest=false"), "{file} may take latest");
        for word in ["install.sh", "install.ps1"] {
            assert!(
                !text
                    .lines()
                    .filter(|l| !l.trim_start().starts_with('#'))
                    .flat_map(str::split_whitespace)
                    .any(|w| w == word),
                "{file}'s release carries {word}"
            );
        }
    }
}

/// Runs `scripts/latest-release.sh TAG` with `released` on stdin: what it
/// prints, `true` or `false`.
#[cfg(unix)]
fn latest(tag: &str, released: &str) -> String {
    use std::io::Write;
    let mut c = std::process::Command::new("sh")
        .arg(root().join("scripts/latest-release.sh"))
        .arg(tag)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    // The script decides a pre-release without reading stdin, so it may
    // be gone before the write: a broken pipe is that, not a failure.
    match c.stdin.take().unwrap().write_all(released.as_bytes()) {
        Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => {}
        r => r.unwrap(),
    }
    let out = c.wait_with_output().unwrap();
    assert!(out.status.success(), "latest-release.sh {tag} failed");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

/// Design 312: a v0.7.x patch published after v0.8.0 never becomes GitHub's
/// latest release, which `install.sh` and `install.ps1` fetch.
#[cfg(unix)]
#[test]
fn a_final_tag_is_latest_only_when_it_is_the_highest() {
    let released = "v0.7.2\nv0.7.10\nv0.8.0\nv0.8.1-pre.1\nryueda-v0.2.0\n";
    assert_eq!(latest("v0.8.1", released), "true");
    assert_eq!(latest("v0.8.0", released), "true"); // itself, already listed
    assert_eq!(latest("v0.7.11", released), "false");
    assert_eq!(latest("v0.9.0-pre.1", released), "false"); // a pre-release never is
    assert_eq!(latest("v0.10.0", "v0.9.9\n"), "true"); // numbers, not text
    assert_eq!(latest("v0.9.9", "v0.10.0\n"), "false");
    assert_eq!(latest("v1.0.0", ""), "true");
}

#[test]
fn ryucads_release_asks_whether_a_tag_is_latest() {
    let w = workflow("release.yml");
    assert!(w.contains("sh scripts/latest-release.sh \"$GITHUB_REF_NAME\""));
    assert!(w.contains("--latest=\"$latest\""));
}

/// Runs `scripts/notes-start-tag.sh PREFIX TAG` with `tags` on stdin: the
/// tag a release's notes start at, or "" for none.
#[cfg(unix)]
fn notes_start(prefix: &str, tag: &str, tags: &str) -> String {
    use std::io::Write;
    let mut c = std::process::Command::new("sh")
        .arg(root().join("scripts/notes-start-tag.sh"))
        .arg(prefix)
        .arg(tag)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    // A script that stops early may close its stdin; its status says why.
    let _ = c.stdin.take().unwrap().write_all(tags.as_bytes());
    let out = c.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "notes-start-tag.sh {prefix} {tag} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

/// #1302: a final release's notes start at the final release before it,
/// not at its own last pre-release; a pre-release's at the tag before it.
#[cfg(unix)]
#[test]
fn a_final_releases_notes_start_at_the_final_before_it() {
    // ryueda's tags when ryueda-v0.2.0 was published, as git lists them.
    let tags = "ryueda-v0.1.0\nryueda-v0.1.0-pre.1\nryueda-v0.1.0-pre.2\nryueda-v0.1.0-pre.3\n\
                ryueda-v0.2.0\nryueda-v0.2.0-pre.1\nryueda-v0.2.0-pre.2\nryueda-v0.2.0-pre.3\n";
    let at = |tag: &str| notes_start("ryueda-v", tag, tags);
    assert_eq!(at("ryueda-v0.2.0"), "ryueda-v0.1.0"); // not ryueda-v0.2.0-pre.3
    assert_eq!(at("ryueda-v0.3.0"), "ryueda-v0.2.0");
    assert_eq!(at("ryueda-v0.1.1"), "ryueda-v0.1.0"); // a patch after a newer minor
    assert_eq!(at("ryueda-v0.1.0"), ""); // no final release before it
    // A pre-release starts at the tag before it, pre-releases included.
    assert_eq!(at("ryueda-v0.2.0-pre.3"), "ryueda-v0.2.0-pre.2");
    assert_eq!(at("ryueda-v0.2.0-pre.1"), "ryueda-v0.1.0");
    assert_eq!(at("ryueda-v0.3.0-pre.1"), "ryueda-v0.2.0");
    assert_eq!(at("ryueda-v0.1.0-pre.1"), "");
    // Numbers, not text; a suffix before its final version; other lines'
    // tags, ryucad's included, and malformed ones ignored.
    let mixed = "x-v0.9.0\nx-v0.9.10\nx-v0.10.0-pre.9\nx-v0.10.0-pre.10\nx-v0.10.0-rc.1\n\
                 v0.10.0\ny-v0.9.11\nx-vlatest\n";
    assert_eq!(notes_start("x-v", "x-v0.10.0", mixed), "x-v0.9.10");
    assert_eq!(
        notes_start("x-v", "x-v0.10.0-pre.11", mixed),
        "x-v0.10.0-pre.10"
    );
    assert_eq!(
        notes_start("x-v", "x-v0.10.0-rc.1", mixed),
        "x-v0.10.0-pre.10"
    );
    assert_eq!(notes_start("x-v", "x-v0.10.0", ""), "");
}

/// #1302: ryueda's publish job asks `scripts/notes-start-tag.sh` where its
/// notes start, and full.yml shellchecks the script.
#[test]
fn ryuedas_release_asks_where_its_notes_start() {
    let publish = job(&workflow("ryueda-release.yml"), "publish");
    let want =
        "git tag --list 'ryueda-v*' | sh scripts/notes-start-tag.sh ryueda-v \"$GITHUB_REF_NAME\"";
    assert!(
        publish.contains(want),
        "ryueda-release.yml's publish job lacks: {want}"
    );
    assert!(
        publish.contains("[ -n \"$prev\" ] && since=\"--notes-start-tag $prev\""),
        "ryueda-release.yml doesn't pass the start tag on"
    );
    assert!(
        !publish.contains("grep -vx"),
        "ryueda-release.yml still takes the newest other tag"
    );
    assert!(
        workflow("full.yml")
            .lines()
            .any(|l| l.contains("shellcheck") && l.contains("scripts/notes-start-tag.sh")),
        "full.yml doesn't shellcheck scripts/notes-start-tag.sh"
    );
}

/// One job of a workflow: its `  <name>:` line and every line up to the
/// next job's (the next line indented exactly two spaces that isn't a
/// comment).
fn job(workflow: &str, name: &str) -> String {
    let head = format!("  {name}:");
    let mut lines = workflow.lines().skip_while(|l| *l != head);
    let first = lines
        .next()
        .unwrap_or_else(|| panic!("the workflow has no job {name}"));
    let mut out = vec![first];
    out.extend(lines.take_while(|l| {
        !(l.starts_with("  ") && !l.starts_with("   ") && !l.trim_start().starts_with('#'))
    }));
    out.join("\n")
}

/// The Python client's wheel and sdist are built by one script (design
/// 697), which PR CI runs and full.yml shellchecks.
#[test]
fn the_python_package_is_built_by_python_dist() {
    assert!(root().join("scripts/python-dist.sh").is_file());
    let ci = job(&workflow("ci.yml"), "python");
    assert!(
        ci.contains("sh scripts/python-dist.sh"),
        "ci.yml's python job doesn't build with scripts/python-dist.sh"
    );
    assert!(
        !ci.contains("cp LICENSE NOTICE python/"),
        "ci.yml's python job still copies the licences itself"
    );
    assert!(
        workflow("full.yml")
            .lines()
            .any(|l| l.contains("shellcheck") && l.contains("scripts/python-dist.sh")),
        "full.yml doesn't shellcheck scripts/python-dist.sh"
    );
}

/// Design 697: every ryucad release, dry runs included, stamps the tag's
/// PEP 440 version into the Python client, builds it and runs its unit
/// tests against the installed wheel, beside `build`; it publishes nothing.
#[test]
fn ryucads_release_builds_the_python_package() {
    let python = job(&workflow("release.yml"), "python");
    for want in [
        "needs: version",
        "sh scripts/stamp-version.sh \"v${{ needs.version.outputs.version }}\"",
        "version: ${{ steps.v.outputs.version }}",
        "sh scripts/python-dist.sh",
        "twine check --strict python/dist/*",
        "rm -rf python/src",
        "python -m unittest discover -v -s python/tests",
        "name: python-dist",
    ] {
        assert!(
            python.contains(want),
            "release.yml's python job lacks {want}"
        );
    }
    assert!(
        !python.contains("id-token"),
        "the python job publishes nothing"
    );
    assert!(
        !job(&workflow("release.yml"), "publish").contains("python"),
        "the GitHub release mustn't wait on the Python package"
    );
}

/// Design 697: a tag uploads the package to TestPyPI by trusted publishing
/// (OIDC, no token), after the GitHub release, and a re-run doesn't fail
/// on the upload already made.
#[test]
fn ryucads_release_uploads_to_testpypi_by_trusted_publishing() {
    let testpypi = job(&workflow("release.yml"), "testpypi");
    for want in [
        "github.ref_type == 'tag'",
        "needs.publish.result == 'success'",
        "needs.python.result == 'success'",
        "needs: [publish, python]",
        "name: testpypi",
        "id-token: write",
        "name: python-dist",
        "uses: pypa/gh-action-pypi-publish@release/v1",
        "repository-url: https://test.pypi.org/legacy/",
        "skip-existing: true",
    ] {
        assert!(
            testpypi.contains(want),
            "release.yml's testpypi job lacks {want}"
        );
    }
}

/// Design 697: the wheel TestPyPI serves, with python/src removed, passes
/// the integration tests against the release's own installed binary on
/// Linux, macOS and Windows; it publishes nothing.
#[test]
fn ryucads_release_verifies_the_package_on_three_platforms() {
    let verify = job(&workflow("release.yml"), "python-verify");
    for want in [
        "needs: [version, python, testpypi, installers]",
        "needs.testpypi.result == 'success'",
        "needs.installers.result == 'success'",
        "{ os: ubuntu-latest, python: \"3.10\" }",
        "os: macos-latest",
        "os: windows-latest",
        "-p install.sh -O - | sh",
        "Get-Content -Raw install.ps1 | Invoke-Expression",
        "--no-deps",
        "--index-url https://test.pypi.org/simple/",
        "\"ryucad==$PEP440\"",
        "rm -rf python/src",
        "ryucad.find()",
        "-p test_session.py",
        "RYUCAD_EXE names no ryucad",
    ] {
        assert!(
            verify.contains(want),
            "release.yml's python-verify job lacks {want}"
        );
    }
    assert!(
        !verify.contains("id-token"),
        "python-verify publishes nothing"
    );
}

/// Design 697: PyPI only after the GitHub release, the installers and the
/// TestPyPI verification, by trusted publishing; no release workflow
/// reads a secret, only these two jobs may mint an OIDC token, and
/// ryueda's, ryudfm's and ryuplm's releases never publish the Python
/// package.
#[test]
fn ryucads_release_publishes_to_pypi_by_trusted_publishing() {
    let release = workflow("release.yml");
    let pypi = job(&release, "pypi");
    for want in [
        "github.ref_type == 'tag'",
        "needs.python-verify.result == 'success'",
        "needs: [python-verify]",
        "name: pypi",
        "url: https://pypi.org/p/ryucad",
        "id-token: write",
        "name: python-dist",
        "uses: pypa/gh-action-pypi-publish@release/v1",
        "skip-existing: true",
    ] {
        assert!(pypi.contains(want), "release.yml's pypi job lacks {want}");
    }
    assert!(
        !pypi.contains("repository-url"),
        "the pypi job uploads to PyPI itself"
    );
    assert_eq!(
        release.matches("id-token: write").count(),
        2,
        "only testpypi and pypi may mint an OIDC token"
    );
    for file in [
        "release.yml",
        "ryueda-release.yml",
        "ryudfm-release.yml",
        "ryuplm-release.yml",
    ] {
        let text = workflow(file);
        for word in ["secrets.", "password:", "api-token"] {
            assert!(!text.contains(word), "{file} reads a secret ({word})");
        }
        if file != "release.yml" {
            assert!(
                !text.contains("pypi"),
                "{file} publishes the Python package"
            );
        }
    }
}

/// The devcontainer's .debs are cached from main, whose caches every tag's
/// run can restore, under the path and key full.yml restores: a tag's own
/// save serves only that tag (#677).
#[test]
fn the_devcontainers_debs_are_cached_from_main() {
    let full = workflow("full.yml");
    let debs = workflow("debs.yml");
    let key = "key: devcontainer-debs-${{ hashFiles('.devcontainer/debs.txt') }}";
    let path = "path: .devcontainer/debs/*.deb";
    assert!(
        full.contains(key) && full.contains(path),
        "full.yml no longer restores the .debs under {key}"
    );
    assert!(
        debs.contains(key) && debs.contains(path),
        "debs.yml saves another path or key than full.yml restores"
    );
    assert!(
        debs.contains("uses: actions/cache/save@"),
        "debs.yml saves no cache"
    );
    assert!(
        debs.contains("branches: [main]") && debs.contains("workflow_dispatch:"),
        "debs.yml must run on main, by push and by hand"
    );
    assert!(
        debs.contains("runs-on: ubuntu-latest"),
        "a cache's version includes its compression: save it on full.yml's runner"
    );
}

/// ryueda's archives carry the app (plan 3.D): built for the app's
/// target, staged beside the CLI with the fonts' licences and, on Linux
/// and macOS, share/; its smoke frame must draw; and the installers'
/// job finds it.
#[test]
fn ryuedas_release_carries_the_app() {
    let text =
        std::fs::read_to_string(root().join(".github/workflows/ryueda-release.yml")).unwrap();
    for want in [
        "app: x86_64-unknown-linux-gnu",
        "app: aarch64-unknown-linux-gnu",
        "cargo build --locked --release -p ryueda-app --target \"$APP\"",
        "\"target/$APP/release/ryueda-app$x\"",
        "crates/ryu-app/fonts/LICENSES.md",
        "packaging/linux/ryueda.desktop packaging/linux/ryueda.xml",
        "packaging/macos/ryueda.applescript",
        "RYUEDA_REQUIRE_GPU: \"1\"",
        "mesa-vulkan-drivers",
        "ryueda-app --version",
    ] {
        assert!(text.contains(want), "ryueda-release.yml lacks {want}");
    }
    for file in [
        "packaging/linux/ryueda.desktop",
        "packaging/linux/ryueda.xml",
        "packaging/macos/ryueda.applescript",
    ] {
        assert!(root().join(file).is_file(), "{file}");
    }
}

/// ryueda 15.F: every archive carries the agent skills, written and
/// stamped by the built binary itself, and its smoke run installs them.
#[test]
fn ryuedas_release_carries_the_skills() {
    let text =
        std::fs::read_to_string(root().join(".github/workflows/ryueda-release.yml")).unwrap();
    assert!(
        text.contains("\"dist/$NAME/ryueda$x\" skills install --dir \"dist/$NAME/share/skills\""),
        "the stage step writes share/skills with the built binary"
    );
    let smoke = std::fs::read_to_string(root().join("scripts/smoke-ryueda.sh")).unwrap();
    assert!(
        smoke.contains("skills install --dir"),
        "the smoke run installs the skills"
    );
}

/// ryucad 49 (design 1436): every archive carries the agent skills,
/// written and stamped by the built binary itself, and the smoke step
/// checks they carry the tag's version. Both installers install them,
/// with RYUCAD_NO_SKILLS to leave them out.
#[test]
fn ryucads_release_carries_the_skills() {
    let text = std::fs::read_to_string(root().join(".github/workflows/release.yml")).unwrap();
    assert!(
        text.contains("\"dist/$NAME/ryucad$x\" skills install --dir \"dist/$NAME/share/skills\""),
        "the stage step writes share/skills with the built binary"
    );
    assert!(
        text.contains("\"dist/$NAME/share/skills/ryucad-start/SKILL.md\""),
        "the smoke step reads the archive's stamped skill"
    );
    for installer in ["install.sh", "install.ps1"] {
        let text = std::fs::read_to_string(root().join(installer)).unwrap();
        assert!(
            text.contains("RYUCAD_NO_SKILLS") && text.contains(" skills install"),
            "{installer} installs the skills, and RYUCAD_NO_SKILLS leaves them out"
        );
    }
    let smoke = std::fs::read_to_string(root().join("scripts/smoke.sh")).unwrap();
    for want in [
        "\"$exe\" docs holes",
        "skills install --dir",
        ".ryucad-skill",
    ] {
        assert!(smoke.contains(want), "the smoke run has {want}");
    }
}

/// ryuplm's desktop registration (design 938, Shipping): the files the
/// installers register, each checked by full.yml's installers job.
#[test]
fn ryuplms_desktop_files_are_there_and_checked() {
    for file in [
        "packaging/linux/ryuplm.desktop",
        "packaging/linux/ryuplm.xml",
        "packaging/macos/ryuplm.applescript",
    ] {
        assert!(root().join(file).is_file(), "{file}");
    }
    let desktop = std::fs::read_to_string(root().join("packaging/linux/ryuplm.desktop")).unwrap();
    assert!(desktop.contains("Exec=@EXEC@ %f"), "{desktop}");
    assert!(
        desktop.contains("MimeType=application/x-ryuplm-catalogue;"),
        "{desktop}"
    );
    let full = std::fs::read_to_string(root().join(".github/workflows/full.yml")).unwrap();
    for want in [
        "desktop-file-validate packaging/linux/ryuplm.desktop",
        "xmllint --noout packaging/linux/ryuplm.xml",
        "osacompile -o \"$RUNNER_TEMP/ryuplm.app\" packaging/macos/ryuplm.applescript",
    ] {
        assert!(full.contains(want), "full.yml lacks {want}");
    }
}

/// ryuplm's archives carry the app (design 938, Shipping; ryuplm v0.2.0
/// first, question 1219): built for the app's target, staged beside the
/// CLI with the fonts' licences and, on Linux and macOS, share/; its
/// smoke frame must draw; and the installers' job finds it.
#[test]
fn ryuplms_release_carries_the_app() {
    let text =
        std::fs::read_to_string(root().join(".github/workflows/ryuplm-release.yml")).unwrap();
    for want in [
        "app: x86_64-unknown-linux-gnu",
        "app: aarch64-unknown-linux-gnu",
        "cargo build --locked --release -p ryuplm-app --target \"$APP\"",
        "\"target/$APP/release/ryuplm-app$x\"",
        "crates/ryu-app/fonts/LICENSES.md",
        "packaging/linux/ryuplm.desktop packaging/linux/ryuplm.xml",
        "packaging/macos/ryuplm.applescript",
        "RYUPLM_REQUIRE_GPU: \"1\"",
        "mesa-vulkan-drivers",
        "ryuplm-app --version",
        "sh scripts/smoke-ryuplm.sh \"$exe\" \"dist/$NAME/ryuplm-app$x\"",
    ] {
        assert!(text.contains(want), "ryuplm-release.yml lacks {want}");
    }
}

/// ryueda.app and ryuplm.app opened with no folder ask for one (#1102):
/// an app Finder starts has `/` for its folder.
#[test]
fn the_mac_launcher_asks_for_a_folder_when_given_none() {
    for launcher in [
        "packaging/macos/ryueda.applescript",
        "packaging/macos/ryuplm.applescript",
    ] {
        let text = std::fs::read_to_string(root().join(launcher)).unwrap();
        let run = text
            .split("on run")
            .nth(1)
            .and_then(|t| t.split("end run").next())
            .expect("an on run handler");
        assert!(run.contains("choose folder"), "{launcher} on run: {run}");
        assert!(
            !run.contains("launch(\"\")"),
            "{launcher}'s on run starts the app with no folder"
        );
    }
}

/// The publish job's `pre="--prerelease"` line of a workflow, as written.
#[cfg(unix)]
fn prerelease_line(workflow: &str) -> String {
    let lines: Vec<&str> = workflow
        .lines()
        .filter(|l| l.contains("pre=\"--prerelease\""))
        .collect();
    assert_eq!(lines.len(), 1, "one prerelease line: {lines:?}");
    lines[0].trim().to_owned()
}

/// #1214: whether a release is a prerelease is read from its version, after
/// the line's prefix: `ryueda-v0.1.0` is final, `ryueda-v0.1.0-pre.3` is not.
/// Each workflow's own line runs in `sh` with the tag as `GITHUB_REF_NAME`.
#[cfg(unix)]
#[test]
fn only_a_version_with_a_suffix_is_a_prerelease() {
    for (file, tags) in LINES {
        let line = prerelease_line(&workflow(file));
        for tag in tags.iter().copied() {
            let out = std::process::Command::new("sh")
                .arg("-c")
                .arg(format!("pre=\"\"\n{line}\nprintf '%s' \"$pre\""))
                .env("GITHUB_REF_NAME", tag)
                .output()
                .unwrap();
            assert!(out.status.success(), "{file}: {line}");
            let pre = String::from_utf8(out.stdout).unwrap();
            let want = if tag.contains("-pre") || tag.contains("-rc") {
                "--prerelease"
            } else {
                ""
            };
            assert_eq!(pre, want, "{file} publishes {tag} as {pre:?}");
        }
    }
}

/// Design 1068: every release line's Windows binaries are scanned by
/// Defender after the smoke test and before they are packaged, so a
/// detection stops a release before anything is published (#1157, #1197),
/// and full.yml scans the release binaries it builds and runs the scan's
/// own tests.
#[test]
fn every_release_scans_its_windows_binaries_before_packaging() {
    let lines: [(&str, &[&str]); 4] = [
        ("release.yml", &["ryucad.exe", "ryucad-app.exe"]),
        ("ryueda-release.yml", &["ryueda.exe", "ryueda-app.exe"]),
        ("ryudfm-release.yml", &["ryudfm.exe"]),
        ("ryuplm-release.yml", &["ryuplm.exe", "ryuplm-app.exe"]),
    ];
    for (file, exes) in lines {
        let build = job(&workflow(file), "build");
        let at = |what: &str| {
            build
                .find(what)
                .unwrap_or_else(|| panic!("{file}'s build job has no `{what}`"))
        };
        let smoke = at("- name: smoke test");
        let scan = at("- name: Defender scan");
        let package = at("- name: package (Windows)");
        assert!(
            smoke < scan && scan < package,
            "{file} scans after the smoke test and before packaging"
        );
        let step = &build[scan..package];
        assert!(
            step.contains("if: runner.os == 'Windows'"),
            "{file}'s scan runs on Windows only"
        );
        let run = step
            .lines()
            .find(|l| l.contains("scripts/defender-scan.ps1"))
            .unwrap_or_else(|| panic!("{file}'s scan step never runs the script"));
        for exe in exes {
            assert!(
                run.contains(&format!("\"dist/$env:NAME/{exe}\"")),
                "{file} scans {exe} as staged"
            );
        }
        assert!(
            !step.contains("continue-on-error"),
            "{file}: a detection stops the build"
        );
    }
    let full = workflow("full.yml");
    let scan = full
        .lines()
        .find(|l| l.contains("run: scripts/defender-scan.ps1"))
        .expect("full.yml scans what it builds");
    for exe in [
        "ryucad.exe",
        "ryucad-app.exe",
        "ryueda.exe",
        "ryueda-app.exe",
        "ryudfm.exe",
        "ryuplm.exe",
        "ryuplm-app.exe",
    ] {
        assert!(
            scan.contains(&format!("target/release/{exe}")),
            "full.yml scans {exe}"
        );
    }
    for shell in ["powershell", "pwsh"] {
        assert!(
            full.contains(&format!("scripts/test-defender-scan.ps1 -Shell {shell}")),
            "full.yml runs the scan's tests in {shell}"
        );
    }
    for script in [
        "'scripts/defender-scan.ps1'",
        "'scripts/test-defender-scan.ps1'",
    ] {
        assert!(full.contains(script), "PSScriptAnalyzer reads {script}");
    }
}

/// Design 1606: e2e.yml follows the four release workflows by name, takes
/// no tags of its own (so `each_release_workflow_takes_only_its_own_tags`
/// still holds) and writes nothing.
#[test]
fn e2e_follows_the_four_release_workflows() {
    let e2e = workflow("e2e.yml");
    let follows = e2e
        .lines()
        .find(|l| l.trim_start().starts_with("workflows:"))
        .expect("a workflow_run trigger");
    for file in [
        "release.yml",
        "ryueda-release.yml",
        "ryudfm-release.yml",
        "ryuplm-release.yml",
    ] {
        let text = workflow(file);
        let name = text
            .lines()
            .next()
            .and_then(|l| l.strip_prefix("name: "))
            .unwrap_or_else(|| panic!("{file} starts with no name"));
        assert!(
            follows.contains(&format!("\"{name}\"")),
            "e2e.yml doesn't follow {file} ({name})"
        );
    }
    assert!(
        !e2e.lines().any(|l| l.trim_start().starts_with("tags:")),
        "e2e.yml takes tags of its own"
    );
    assert!(!e2e.contains(": write"), "e2e.yml asks to write");
}

/// Design 1606: each leg installs the published release with its own
/// installer, on the four runners, and smokes what it installed, the app's
/// frame required, then the tag's repro scripts; nothing is built.
#[test]
fn e2e_tests_what_was_published() {
    let e2e = workflow("e2e.yml");
    let legs = job(&e2e, "e2e");
    for want in [
        "macos-latest",
        "ubuntu-latest",
        "ubuntu-24.04-arm",
        "windows-latest",
        "ref: ${{ matrix.target.sha }}",
        "gh release download",
        "Invoke-Expression",
        "scripts/smoke.sh",
        "scripts/smoke-ryueda.sh",
        "scripts/smoke-ryudfm.sh",
        "scripts/smoke-ryuplm.sh",
        "RYUCAD_REQUIRE_GPU=1",
        "RYUEDA_REQUIRE_GPU=1",
        "RYUPLM_REQUIRE_GPU=1",
        "RYUCAD_SMOKE_RELEASE=1",
        "scripts/e2e/",
        "record.tsv",
        ".e2e-tools/scripts/e2e-skills.sh check",
    ] {
        assert!(legs.contains(want), "e2e.yml's legs lack {want}");
    }
    assert!(
        !legs.contains("cargo "),
        "e2e.yml's legs build instead of installing"
    );
    let resolve = job(&e2e, "resolve");
    for prefix in ["ryueda-v*)", "ryudfm-v*)", "ryuplm-v*)", "v[0-9]*)"] {
        assert!(resolve.contains(prefix), "resolve doesn't read {prefix}");
    }
    assert!(
        resolve.contains("scripts/e2e-skills.sh applies"),
        "resolve doesn't ask the release's installer whether skills apply"
    );
    assert!(
        job(&e2e, "summary").contains("scripts/e2e-summary.sh"),
        "the summary isn't e2e-summary.sh's"
    );
}
