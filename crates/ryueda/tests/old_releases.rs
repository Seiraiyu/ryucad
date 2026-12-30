//! Releases the published ryuedas made, judged by this one (#2266): each
//! `tests/data/old-releases/<version>.bundle` is a repository in which
//! that version's own binary released a library component (`lib`), a
//! design with three boards (`brd`: `two` and `four` on the built-in
//! presets, `own` on the project's) and a design without one (`plain`),
//! as `make.sh` there does. Every record judges clean as it was written;
//! a changed one fails, whatever version it claims to be by.
//!
//! When a version is published, make its bundle and add it to [`ALL`].

#[path = "support/breakout.rs"]
mod breakout;
#[path = "support/draw.rs"]
mod draw;
#[path = "support/gitrepo.rs"]
mod gitrepo;
use gitrepo::*;
use ryu_doc::source::Folder;
use ryueda::Eda;
use ryupdm::check::Finding;
use ryupdm::config::Config;
use ryupdm::history::Releases;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// The versions with a bundle: every release, and a pre-release of each
/// hash rule.
const ALL: [&str; 9] = [
    "0.1.0",
    "0.2.0-pre.1",
    "0.2.0",
    "0.3.0-pre.1",
    "0.3.0",
    "0.3.1",
    "0.3.2",
    "0.4.0-pre.1",
    "0.4.0",
];

/// Whether `version`'s designs were hashed without their boards.
fn boardless(version: &str) -> bool {
    version.starts_with("0.1.") || version.starts_with("0.2.")
}

/// `version`'s repository, cloned to `<dir>/repo` with `args`.
fn cloned(dir: &Path, version: &str, args: &[&str]) -> PathBuf {
    let bundle = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/old-releases")
        .join(format!("{version}.bundle"));
    let mut all = vec!["clone", "-q", "-b", "main"];
    all.extend(args);
    let bundle = bundle.to_str().unwrap().to_owned();
    all.extend([bundle.as_str(), "repo"]);
    git(dir, &all);
    dir.join("repo")
}

/// `top`'s files as they stand, in a repository with that one commit: it
/// is where every record in it became official.
fn one_commit(top: &Path) {
    std::fs::remove_dir_all(top.join(".git")).unwrap();
    git(top, &["init", "-q", "-b", "main"]);
    git(top, &["add", "-A"]);
    git(top, &["commit", "-q", "--no-verify", "-m", "all"]);
}

fn releases(top: &Path, project: &str) -> (gix::Repository, Releases) {
    let repo = gix::open(top).unwrap();
    let config = Config::read_in(&Folder(&top.join(project)), "ryueda").unwrap();
    let r = Releases::read(&repo, &format!("{project}/"), &config).unwrap();
    (repo, r)
}

/// `release check`'s errors for the project in `top/project`.
fn errors(top: &Path, project: &str) -> Vec<Finding> {
    let (repo, releases) = releases(top, project);
    let history = ryupdm::check::History {
        repo: &repo,
        prefix: &format!("{project}/"),
        releases: &releases,
    };
    ryupdm::check::run_for::<Eda>(&Folder(&top.join(project)), Some(history), None)
        .unwrap()
        .into_iter()
        .filter(|f| f.severity() == "error")
        .collect()
}

/// Each error as `code part`.
fn named(found: &[Finding]) -> Vec<String> {
    let mut out: Vec<String> = found
        .iter()
        .map(|f| format!("{} {}", f.code, f.part.as_ref().unwrap()))
        .collect();
    out.sort();
    out
}

fn state(top: &Path, project: &str, part: &str) -> String {
    let (_, releases) = releases(top, project);
    let part = ryueda::id::Id::parse(part, "part").unwrap();
    let src = top.join(project);
    ryupdm::state::derive_for::<Eda>(&Folder(&src), &part, &releases)
        .status
        .name()
        .to_owned()
}

fn edit(path: &Path, change: impl Fn(&mut Value)) {
    let mut v: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    change(&mut v);
    std::fs::write(path, ryueda::canonical::to_string(&v)).unwrap();
}

/// The records of `version`'s bundle, by project and part.
fn records(version: &str) -> Vec<(&'static str, &'static str)> {
    let mut out = vec![("lib", "ryu_test_r"), ("brd", "brd"), ("brd", "plain")];
    if !boardless(version) {
        out.extend([("brd", "two"), ("brd", "four"), ("brd", "own")]);
    }
    out
}

fn record(top: &Path, project: &str, part: &str) -> PathBuf {
    top.join(format!("{project}/releases/{part}/A.json"))
}

#[test]
fn every_published_versions_releases_judge_clean() {
    for version in ALL {
        let d = tempfile::tempdir().unwrap();
        let top = cloned(d.path(), version, &[]);
        for (project, part) in records(version) {
            let v: Value =
                serde_json::from_slice(&std::fs::read(record(&top, project, part)).unwrap())
                    .unwrap();
            assert_eq!(v["built_with"]["version"], version, "{part}");
            // A design whose record never covered its boards is work
            // towards its next release, or it could never have one.
            let want = if part == "brd" && boardless(version) {
                "modified"
            } else {
                "released"
            };
            assert_eq!(state(&top, project, part), want, "{version} {part}");
        }
        for project in ["lib", "brd"] {
            let found = errors(&top, project);
            assert!(found.is_empty(), "{version} {project}: {:?}", named(&found));
        }
    }
}

/// What a change to the files under a record touches: the parts whose
/// releases it falsifies, those of 0.1 and 0.2 apart, whose designs
/// weren't hashed with their boards.
struct Change {
    what: &'static str,
    parts: &'static [&'static str],
    boardless: &'static [&'static str],
    make: fn(&Path),
}

const CHANGES: [Change; 6] = [
    Change {
        what: "a part moved on a board",
        parts: &["brd", "two"],
        boardless: &[],
        make: |t| {
            edit(&t.join("brd/boards/two/placements/r2.json"), |v| {
                v["at"] = json!([11_000_000, 6_000_000]);
            })
        },
    },
    Change {
        what: "a board's preset",
        parts: &["brd", "own"],
        boardless: &[],
        make: |t| {
            edit(&t.join("brd/presets/mine.json"), |v| {
                v["edge_clearance_nm"] = json!(1);
            })
        },
    },
    Change {
        what: "a value in the schematic",
        parts: &["brd", "four", "own", "two"],
        boardless: &["brd"],
        make: |t| {
            edit(&t.join("brd/blocks/top/components/r1.json"), |v| {
                v["value"] = json!("1M");
            })
        },
    },
    Change {
        what: "a footprint",
        parts: &["brd", "four", "own", "two"],
        boardless: &["brd"],
        make: |t| {
            let dir = t.join("brd/library/footprints");
            for f in std::fs::read_dir(dir).unwrap() {
                edit(&f.unwrap().path(), |v| v["description"] = json!("changed"));
            }
        },
    },
    Change {
        what: "a design without a board",
        parts: &["plain"],
        boardless: &["plain"],
        make: |t| {
            edit(&t.join("brd/blocks/one/components/r1.json"), |v| {
                v["value"] = json!("1M");
            })
        },
    },
    Change {
        what: "a library component",
        parts: &["ryu_test_r"],
        boardless: &["ryu_test_r"],
        make: |t| {
            edit(&t.join("lib/library/components/ryu_test_r.json"), |v| {
                v["description"] = json!("changed");
            })
        },
    },
];

/// The versions a changed record may claim: one of each rule, a
/// pre-release, and ones that say nothing.
const CLAIMS: [&str; 7] = [
    "0.1.0",
    "0.2.0",
    "0.3.0-pre.1",
    "0.3.2",
    "0.4.0",
    "0.0.0",
    "none",
];

/// `version`'s releases with each [`Change`] slipped in under them, each
/// record as it was and claiming every other version: every record the
/// change falsifies fails, by its hash.
fn changes_fail(version: &str) {
    let d = tempfile::tempdir().unwrap();
    cloned(d.path(), version, &[]);
    for (i, c) in CHANGES.iter().enumerate() {
        let name = format!("c{i}");
        git(d.path(), &["clone", "-q", "repo", &name]);
        let at = d.path().join(name);
        (c.make)(&at);
        let changed = if c.parts == ["ryu_test_r"] {
            "lib"
        } else {
            "brd"
        };
        let claims = CLAIMS.iter().filter(|v| **v != version);
        for claim in std::iter::once(&version).chain(claims) {
            for (project, part) in records(version) {
                edit(&record(&at, project, part), |v| {
                    v["built_with"]["version"] = json!(claim);
                });
            }
            one_commit(&at);
            let found = named(&errors(&at, changed));
            // Only a record that is by 0.1 or 0.2, and says so, never
            // covered its design's boards.
            let must = if boardless(version) {
                c.boardless
            } else {
                c.parts
            };
            for part in must {
                assert!(
                    found.contains(&format!("release_hash_mismatch {part}")),
                    "{version} claiming {claim}, {} changed, passes {part}: {found:?}",
                    c.what
                );
            }
            // As it was written, nothing else is said to have changed.
            if *claim == version {
                assert_eq!(found.len(), must.len(), "{version}, {}: {found:?}", c.what);
            }
        }
    }
}

macro_rules! changes_fail {
    ($($name:ident $version:literal),*) => {
        $(#[test] fn $name() { changes_fail($version); })*
        #[test]
        fn every_bundle_is_changed() {
            assert_eq!([$($version),*], ALL);
        }
    };
}
changes_fail!(
    changes_under_0_1_0_fail "0.1.0",
    changes_under_0_2_0_pre_1_fail "0.2.0-pre.1",
    changes_under_0_2_0_fail "0.2.0",
    changes_under_0_3_0_pre_1_fail "0.3.0-pre.1",
    changes_under_0_3_0_fail "0.3.0",
    changes_under_0_3_1_fail "0.3.1",
    changes_under_0_3_2_fail "0.3.2",
    changes_under_0_4_0_pre_1_fail "0.4.0-pre.1",
    changes_under_0_4_0_fail "0.4.0"
);

#[test]
fn a_records_own_hash_changed_fails() {
    for version in ALL {
        let d = tempfile::tempdir().unwrap();
        let top = cloned(d.path(), version, &[]);
        for (project, part) in records(version) {
            edit(&record(&top, project, part), |v| {
                let old = v["content"].as_str().unwrap();
                let first = if old.starts_with('0') { '1' } else { '0' };
                v["content"] = json!(format!("{first}{}", &old[1..]));
            });
        }
        one_commit(&top);
        for (project, part) in records(version) {
            let found = named(&errors(&top, project));
            assert!(
                found.contains(&format!("release_hash_mismatch {part}")),
                "{version} {part}: {found:?}"
            );
        }
    }
}

/// The official commit's record picks the rule, not the checkout's: a
/// record edited there is changed, and what it hid is still found.
#[test]
fn a_record_edited_in_the_checkout_doesnt_pick_its_rule() {
    let d = tempfile::tempdir().unwrap();
    let top = cloned(d.path(), "0.4.0", &[]);
    (CHANGES[0].make)(&top);
    one_commit(&top);
    let before = ["release_hash_mismatch brd", "release_hash_mismatch two"];
    assert_eq!(named(&errors(&top, "brd")), before);
    edit(&record(&top, "brd", "brd"), |v| {
        v["built_with"]["version"] = json!("0.2.0");
        v["results"] = json!({});
    });
    assert_eq!(
        named(&errors(&top, "brd")),
        [before[0], before[1], "release_modified brd"]
    );
}

/// An old version's proposal still open is judged by today's rule, and
/// told what to do about it.
#[test]
fn an_old_versions_open_proposal_is_proposed_again() {
    for (version, part) in [("0.2.0", "brd"), ("0.3.2", "two")] {
        let d = tempfile::tempdir().unwrap();
        let top = cloned(d.path(), version, &[]);
        // `main` before any release of the boards' project.
        let base = "HEAD~1";
        let base = if version == "0.3.2" { "HEAD~2" } else { base };
        git(&top, &["checkout", "-q", "-b", "work"]);
        git(&top, &["branch", "-q", "-f", "main", base]);
        git(&top, &["update-ref", "refs/remotes/origin/main", "main"]);
        let found = errors(&top, "brd");
        let stale = found
            .iter()
            .find(|f| f.part.as_ref().is_some_and(|p| p.as_str() == part))
            .unwrap_or_else(|| panic!("{version}: {found:?}"));
        assert_eq!(stale.code, "release_stale");
        let want = format!("it names ryueda {version} as its build");
        assert!(stale.message.contains(&want), "{}", stale.message);
        assert!(
            stale.message.contains("propose it again with this version"),
            "{}",
            stale.message
        );
    }
}

/// A shallow clone's oldest commit needn't be where a record became
/// official, so no older rule is granted there: never read as clean, and
/// the message says how to know.
#[test]
fn a_shallow_clone_doesnt_grant_an_old_rule() {
    for (version, part) in [("0.2.0", "brd"), ("0.3.2", "two")] {
        let d = tempfile::tempdir().unwrap();
        cloned(d.path(), version, &["--bare"]);
        let url = format!("file://{}", d.path().join("repo").display());
        git(d.path(), &["clone", "-q", "--depth", "1", &url, "shallow"]);
        let top = d.path().join("shallow");
        assert!(releases(&top, "brd").1.shallow);
        let found = errors(&top, "brd");
        let f = found
            .iter()
            .find(|f| f.part.as_ref().is_some_and(|p| p.as_str() == part))
            .unwrap_or_else(|| panic!("{version}: {found:?}"));
        assert_eq!(f.code, "release_hash_mismatch");
        assert!(f.message.contains("git fetch --unshallow"), "{}", f.message);
        assert_eq!(state(&top, "brd", part), "modified");
    }
}

/// A repository without the official commit's files answers an error, not
/// a clean check.
#[test]
fn a_missing_official_commit_is_an_error() {
    let d = tempfile::tempdir().unwrap();
    let top = cloned(d.path(), "0.2.0", &[]);
    one_commit(&top);
    let (repo, releases) = releases(&top, "brd");
    let official = &releases.official["releases/brd/A.json"].commit;
    let out = git_command(&top)
        .args(["rev-parse", &format!("{official}:brd/designs")])
        .output()
        .unwrap();
    let tree = String::from_utf8(out.stdout).unwrap();
    let object = top
        .join(".git/objects")
        .join(&tree[..2])
        .join(tree[2..].trim());
    std::fs::remove_file(object).unwrap();
    let history = ryupdm::check::History {
        repo: &repo,
        prefix: "brd/",
        releases: &releases,
    };
    assert!(ryupdm::check::run_for::<Eda>(&Folder(&top.join("brd")), Some(history), None).is_err());
}

/// An edit after a release is work towards the next, by the release's own
/// rule or by what that rule left out.
#[test]
fn an_old_release_edited_since_is_modified() {
    let d = tempfile::tempdir().unwrap();
    let top = cloned(d.path(), "0.3.2", &[]);
    (CHANGES[0].make)(&top);
    for (part, want) in [
        ("two", "modified"),
        ("brd", "modified"),
        ("four", "released"),
        ("plain", "released"),
    ] {
        assert_eq!(state(&top, "brd", part), want, "{part}");
    }
    // 0.3's rule knows no testbenches.
    let sims = top.join("brd/sims");
    std::fs::create_dir_all(&sims).unwrap();
    std::fs::write(sims.join("s.json"), r#"{"design":"plain"}"#).unwrap();
    assert_eq!(state(&top, "brd", "plain"), "modified");
    assert!(errors(&top, "brd").is_empty(), "work isn't a fault");
}

/// The way out of a 0.2.0 release (#2266): its boards released, then the
/// design again, and both of its records judge clean.
#[test]
fn a_design_released_by_0_2_0_is_released_again_with_its_boards() {
    let d = tempfile::tempdir().unwrap();
    let top = cloned(d.path(), "0.2.0", &[]);
    let (brd, run) = (top.join("brd"), d.path().join("run"));
    let ok = |args: &[&str]| {
        let (code, v) = ryueda(&brd, &run, false, args);
        assert_eq!(code, 0, "{args:?}: {v}");
        v["result"].clone()
    };
    let save = |what: &str| {
        git(&top, &["add", "-A"]);
        git(&top, &["commit", "-q", "--no-verify", "-m", what]);
        git(&top, &["update-ref", "refs/remotes/origin/main", "main"]);
    };
    assert_eq!(ok(&["release", "check"])["errors"], 0);
    let boards = ["two", "four", "own"];
    for b in boards {
        ok(&["props", "set", b, &format!("number=B-{b}")]);
    }
    let mut args = vec!["release", "propose"];
    args.extend(boards);
    ok(&args);
    save("the boards");
    let v = ok(&["release", "propose", "brd"]);
    assert_eq!(v["proposed"][0]["label"], "B", "{v}");
    save("brd B");
    assert_eq!(ok(&["release", "check"])["errors"], 0);
    assert_eq!(state(&top, "brd", "brd"), "released");
}

/// Whatever build a proposal names, it passes only if it would still pass
/// once official, where that name picks its rule and it can't be changed
/// any more. The check, the commit guard and a merge agree.
#[test]
fn a_proposal_passes_only_as_it_would_once_official() {
    let d = tempfile::tempdir().unwrap();
    let top = cloned(d.path(), "0.4.0", &[]);
    git(&top, &["update-ref", "refs/remotes/origin/main", "main"]);
    git(&top, &["checkout", "-q", "-b", "work"]);
    let (brd, run) = (top.join("brd"), d.path().join("run"));
    edit(&brd.join("boards/two/board.json"), |v| {
        v["name"] = json!("Two");
    });
    (CHANGES[4].make)(&top); // `plain`
    let (code, v) = ryueda(&brd, &run, false, &["release", "propose", "two", "plain"]);
    assert_eq!(code, 0, "{v}");
    let mut refused = Vec::new();
    for claim in CLAIMS {
        for part in ["two", "plain"] {
            edit(&brd.join(format!("releases/{part}/B.json")), |v| {
                v["built_with"]["version"] = json!(claim);
            });
        }
        git(&top, &["add", "-A"]);
        let checked = errors(&top, "brd");
        let stale: Vec<String> = named(&checked);

        let (repo, releases) = releases(&top, "brd");
        let staged = ryupdm::check::staged_for::<Eda>(&repo, "brd/").unwrap();
        assert_eq!(named(&staged), stale, "the guard, claiming {claim}");
        // Its message says why: the part hasn't changed.
        for f in checked.iter().chain(&staged) {
            assert!(f.message.contains(claim), "{}", f.message);
            assert!(f.message.contains("propose it again with this version"));
        }

        let empty = d.path().join("empty");
        std::fs::create_dir_all(&empty).unwrap();
        let none = Folder(&empty);
        let merged =
            ryupdm::merge::validate_for::<Eda>(&none, &none, &none, &Folder(&brd), &releases);
        let mut broke: Vec<String> = merged
            .iter()
            .map(|b| format!("{} {}", b.code, b.part))
            .collect();
        broke.sort();
        assert_eq!(broke, stale, "a merge, claiming {claim}");

        // A pull request's checkout: its merge, detached, with `main` moved.
        if ["0.3.2", "0.4.0"].contains(&claim) {
            let pr = d.path().join("pr");
            git(&top, &["commit", "-q", "--no-verify", "-m", "propose"]);
            git(d.path(), &["clone", "-q", "-b", "main", "repo", "pr"]);
            std::fs::write(pr.join("README"), "notes\n").unwrap();
            git(&pr, &["add", "-A"]);
            git(&pr, &["commit", "-q", "--no-verify", "-m", "notes"]);
            git(&pr, &["update-ref", "refs/remotes/origin/main", "main"]);
            git(&pr, &["checkout", "-q", "--detach"]);
            git(&pr, &["merge", "-q", "--no-ff", "-m", "pr", "origin/work"]);
            let (code, v) = ryueda(&pr.join("brd"), &run, false, &["release", "check"]);
            assert_eq!(code == 0, stale.is_empty(), "the pull request: {v}");
            assert_eq!(
                v.to_string().contains("\"release_stale\""),
                !stale.is_empty(),
                "{v}"
            );
            std::fs::remove_dir_all(&pr).unwrap();
            git(&top, &["reset", "-q", "--soft", "HEAD~1"]);
        }

        let copy = d.path().join("official");
        git(d.path(), &["clone", "-q", "repo", "official"]);
        for part in ["two", "plain"] {
            for f in [
                format!("brd/releases/{part}/B.json"),
                "brd/boards/two/board.json".to_owned(),
                "brd/blocks/one/components/r1.json".to_owned(),
            ] {
                std::fs::copy(top.join(&f), copy.join(&f)).unwrap();
            }
        }
        one_commit(&copy);
        let once: Vec<String> = errors(&copy, "brd")
            .iter()
            .filter(|f| f.label.as_deref() == Some("B"))
            .map(|f| f.part.as_ref().unwrap().to_string())
            .collect();
        std::fs::remove_dir_all(&copy).unwrap();
        let now: Vec<String> = checked
            .iter()
            .map(|f| f.part.as_ref().unwrap().to_string())
            .collect();
        assert_eq!(now, once, "proposed against official, claiming {claim}");
        refused.extend(now.into_iter().map(|p| format!("{p} {claim}")));
    }
    // 0.3 held other presets; a design without a board hashes the same.
    assert_eq!(refused, ["two 0.3.0-pre.1", "two 0.3.2"]);
}

/// #2190: the board font changed after 0.4.0, and its releases stand. Of
/// the package 0.4.0 made of `two` (`0.4.0-two.package.txt`: each file's
/// SHA-256 with ryueda's version taken out), this one's differs only in
/// the files that draw text.
#[test]
fn a_released_boards_package_differs_only_in_its_text() {
    use sha2::{Digest, Sha256};
    let d = tempfile::tempdir().unwrap();
    let top = cloned(d.path(), "0.4.0", &[]);
    let brd = top.join("brd");
    let run = d.path().join("run");
    assert_eq!(state(&top, "brd", "two"), "released");
    let (code, v) = ryueda(&brd, &run, false, &["release", "check", "--results"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["result"]["errors"], 0, "{v}");
    let out = d.path().join("package");
    let args = ["board", "export", "two", "--out", out.to_str().unwrap()];
    let both = ["--format", "gerber", "--format", "ipc2581"];
    let (code, v) = ryueda(&brd, &run, false, &[&args[..], &both[..]].concat());
    assert_eq!(code, 0, "{v}");
    let version = env!("CARGO_PKG_VERSION");
    let was = include_str!("data/old-releases/0.4.0-two.package.txt");
    let mut moved = Vec::new();
    let mut names = std::collections::BTreeSet::from(["manifest.json".to_owned()]);
    for line in was.lines() {
        let (hash, name) = line.split_once(' ').unwrap();
        let text = std::fs::read_to_string(out.join(name)).unwrap();
        let text = text
            .replace(&format!(",ryueda,{version}*"), ",ryueda,VERSION*")
            .replace(&format!("revision=\"{version}\""), "revision=\"VERSION\"");
        let now: String = Sha256::digest(text.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        if now != hash {
            moved.push(name);
        }
        names.insert(name.to_owned());
    }
    assert_eq!(moved, ["two-silk-top.gto", "two.ipc2581.xml"]);
    let written: std::collections::BTreeSet<String> = std::fs::read_dir(&out)
        .unwrap()
        .map(|f| f.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(written, names);
}
