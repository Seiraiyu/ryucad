//! A session's stamps and, in a daemon, its file events: the one check
//! every product's session makes before a request (ryucad 34, design
//! 1022), lifted from ryucad's and ryueda's sessions.

use super::{Changes, Stamps, Watch, WatchStats};
use ryu_doc::error::{Error, Result};
use ryu_doc::source::relative;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// `rel` (relative, with `/`) as a path under `root`.
fn path_of(root: &Path, rel: &str) -> PathBuf {
    rel.split('/').fold(root.to_path_buf(), |p, s| p.join(s))
}

/// The variable that turns a product's file events off, every request
/// then checking every file: `RYUCAD_NO_WATCH` for `ryucad`.
pub fn no_watch_var(name: &str) -> String {
    format!("{}_NO_WATCH", name.to_ascii_uppercase())
}

/// What a product's session tracks, for a check that file events narrow.
pub trait Tracked {
    /// The product's name, in what the check logs and in
    /// [`no_watch_var`].
    const NAME: &'static str;

    /// Every tracked file under `root`, with its metadata: what a full
    /// check lists.
    fn listed(root: &Path) -> Result<Vec<(PathBuf, fs::Metadata)>>;

    /// Whether `rel` (relative, with `/`) has the shape of a file
    /// [`Tracked::listed`] gives.
    fn tracks(rel: &str) -> bool;

    /// Whether an event at `rel` may concern a tracked file: `rel` is one,
    /// or a folder one may lie under. The watch keeps only these; what it
    /// drops only a full check sees.
    fn keep(rel: &str) -> bool;

    /// The tracked files at or under `rel`: the file itself when
    /// [`Tracked::tracks`] takes it, or the files under the folder it
    /// names that `tracks` takes, walking only folders [`Tracked::keep`]
    /// takes. Symlinks aren't followed, as ryuplm's, ryueda's and
    /// ryudfm's listings don't. Nothing when `rel` is gone.
    fn listed_at(root: &Path, rel: &str) -> Result<Vec<(PathBuf, fs::Metadata)>> {
        let path = path_of(root, rel);
        let Ok(meta) = fs::symlink_metadata(&path) else {
            return Ok(Vec::new());
        };
        if meta.is_file() {
            return Ok(if Self::tracks(rel) {
                vec![(path, meta)]
            } else {
                Vec::new()
            });
        }
        let mut out = Vec::new();
        if !meta.is_dir() {
            return Ok(out);
        }
        let mut stack = vec![(rel.to_owned(), path)];
        while let Some((rel, dir)) = stack.pop() {
            let entries = match fs::read_dir(&dir) {
                Ok(e) => e,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(Error::io(&dir, &e)),
            };
            for entry in entries {
                let entry = entry.map_err(|e| Error::io(&dir, &e))?;
                // Gone since the folder was listed: as a scan would.
                let Ok(meta) = entry.metadata() else {
                    continue;
                };
                let r = format!("{rel}/{}", entry.file_name().to_string_lossy());
                if meta.is_dir() && Self::keep(&r) {
                    stack.push((r, entry.path()));
                } else if meta.is_file() && Self::tracks(&r) {
                    out.push((entry.path(), meta));
                }
            }
        }
        Ok(out)
    }
}

/// How `T`'s listing, its shapes and its events filter disagree under
/// `root`, each said in a line; empty when they agree. Every product's
/// tests call it on a seeded project holding every kind of file it
/// tracks:
/// - every file under `root` that [`Tracked::tracks`] takes is what
///   [`Tracked::listed`] gives;
/// - [`Tracked::keep`] takes every listed file and each folder on the
///   way to it, so no change to one is dropped;
/// - [`Tracked::listed_at`] of each top-level name gives what the
///   listing has at or under it.
pub fn disagreements<T: Tracked>(root: &Path) -> Result<Vec<String>> {
    let listed: BTreeSet<String> = T::listed(root)?
        .into_iter()
        .map(|(p, _)| relative(root, &p))
        .collect();
    let mut walked = BTreeSet::new();
    let mut stack = vec![(String::new(), root.to_path_buf())];
    while let Some((rel, dir)) = stack.pop() {
        for e in fs::read_dir(&dir).map_err(|e| Error::io(&dir, &e))? {
            let e = e.map_err(|e| Error::io(&dir, &e))?;
            let t = e.file_type().map_err(|x| Error::io(&e.path(), &x))?;
            let name = e.file_name().to_string_lossy().into_owned();
            let r = if rel.is_empty() {
                name
            } else {
                format!("{rel}/{name}")
            };
            if t.is_dir() {
                stack.push((r, e.path()));
            } else if t.is_file() && T::tracks(&r) {
                walked.insert(r);
            }
        }
    }
    let mut out: Vec<String> = Vec::new();
    out.extend(
        listed
            .difference(&walked)
            .map(|r| format!("listed, not tracked: {r}")),
    );
    out.extend(
        walked
            .difference(&listed)
            .map(|r| format!("tracked, not listed: {r}")),
    );
    for r in &listed {
        let mut at = String::new();
        for step in r.split('/') {
            if !at.is_empty() {
                at.push('/');
            }
            at.push_str(step);
            if !T::keep(&at) {
                out.push(format!("events dropped at {at} (on the way to {r})"));
                break;
            }
        }
    }
    let tops: BTreeSet<&str> = listed
        .iter()
        .map(|r| r.split('/').next().unwrap_or_default())
        .collect();
    for top in tops {
        let at: BTreeSet<String> = T::listed_at(root, top)?
            .into_iter()
            .map(|(p, _)| relative(root, &p))
            .collect();
        let under = format!("{top}/");
        let full: BTreeSet<String> = listed
            .iter()
            .filter(|r| *r == top || r.starts_with(&under))
            .cloned()
            .collect();
        if at != full {
            let more: Vec<_> = at.difference(&full).collect();
            let less: Vec<_> = full.difference(&at).collect();
            out.push(format!(
                "listed_at({top}) adds {more:?} and leaves out {less:?}"
            ));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The toy product: `m.json`, and the files of `a/` and of each
    /// folder in it.
    pub(super) struct Toy;

    impl Tracked for Toy {
        const NAME: &'static str = "toy";
        fn listed(root: &Path) -> Result<Vec<(PathBuf, fs::Metadata)>> {
            let mut out: Vec<_> = crate::fresh::read_dir(root)?
                .into_iter()
                .filter(|(p, m)| m.is_file() && p.file_name().is_some_and(|n| n == "m.json"))
                .collect();
            for (p, m) in crate::fresh::read_dir(&root.join("a"))? {
                if m.is_file() {
                    out.push((p, m));
                } else if m.is_dir() {
                    out.extend(
                        crate::fresh::read_dir(&p)?
                            .into_iter()
                            .filter(|(_, m)| m.is_file()),
                    );
                }
            }
            Ok(out)
        }
        fn tracks(rel: &str) -> bool {
            let p: Vec<&str> = rel.split('/').collect();
            matches!(p.as_slice(), ["m.json"] | ["a", _] | ["a", _, _])
        }
        fn keep(rel: &str) -> bool {
            rel == "m.json" || rel.split('/').next() == Some("a")
        }
    }

    /// The toy's files, its events all dropped: what a platform whose
    /// events lie would give.
    struct Blind;

    impl Tracked for Blind {
        const NAME: &'static str = "blind";
        fn listed(root: &Path) -> Result<Vec<(PathBuf, fs::Metadata)>> {
            Toy::listed(root)
        }
        fn tracks(rel: &str) -> bool {
            Toy::tracks(rel)
        }
        fn keep(_: &str) -> bool {
            false
        }
    }

    /// A project: `m.json`, `a/x.json`, `a/d/y.json` tracked, `b.json` not;
    /// and a markers folder beside it.
    fn project() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("p");
        fs::create_dir_all(root.join("a/d")).unwrap();
        let root = root.canonicalize().unwrap();
        fs::write(root.join("m.json"), "m").unwrap();
        fs::write(root.join("a/x.json"), "x").unwrap();
        fs::write(root.join("a/d/y.json"), "y").unwrap();
        fs::write(root.join("b.json"), "b").unwrap();
        let marks = d.path().join("m");
        (d, root, marks)
    }

    fn rels(root: &Path, files: Vec<(PathBuf, fs::Metadata)>) -> Vec<String> {
        let mut v: Vec<String> = files.into_iter().map(|(p, _)| relative(root, &p)).collect();
        v.sort();
        v
    }

    #[test]
    fn listed_at_gives_the_tracked_files_at_or_under_a_path() {
        let (_d, root, _) = project();
        let at = |rel| rels(&root, Toy::listed_at(&root, rel).unwrap());
        assert_eq!(at("a"), ["a/d/y.json", "a/x.json"]);
        assert_eq!(at("a/d"), ["a/d/y.json"]);
        assert_eq!(at("a/x.json"), ["a/x.json"]);
        assert_eq!(at("m.json"), ["m.json"]);
        assert!(at("b.json").is_empty());
        assert!(at("a/gone").is_empty());
    }

    #[test]
    fn the_variable_is_named_for_the_product() {
        assert_eq!(no_watch_var("ryuplm"), "RYUPLM_NO_WATCH");
        assert_eq!(no_watch_var("ryucad"), "RYUCAD_NO_WATCH");
    }

    #[test]
    fn the_toy_agrees_with_itself() {
        let (_d, root, _) = project();
        assert_eq!(disagreements::<Toy>(&root).unwrap(), Vec::<String>::new());
    }

    #[test]
    fn a_listing_that_disagrees_is_named() {
        let (_d, root, _) = project();
        /// Takes `a/x.json` out of `tracks` but not out of `listed`.
        struct Wrong;
        impl Tracked for Wrong {
            const NAME: &'static str = "wrong";
            fn listed(root: &Path) -> Result<Vec<(PathBuf, fs::Metadata)>> {
                Toy::listed(root)
            }
            fn tracks(rel: &str) -> bool {
                Toy::tracks(rel) && rel != "a/x.json"
            }
            fn keep(rel: &str) -> bool {
                Toy::keep(rel)
            }
        }
        let got = disagreements::<Wrong>(&root).unwrap();
        assert!(got.contains(&"listed, not tracked: a/x.json".to_owned()), "{got:?}");
        // Events under `a/` dropped: named on the way to the file.
        assert!(
            disagreements::<Blind>(&root)
                .unwrap()
                .contains(&"events dropped at a (on the way to a/d/y.json)".to_owned())
        );
    }
}
