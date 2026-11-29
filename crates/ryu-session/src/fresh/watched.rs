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
}
