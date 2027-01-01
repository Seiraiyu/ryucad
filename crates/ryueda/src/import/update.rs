//! An update's decision per file (design 1145's three ways, ryueda
//! 11.B): what the record says the import last wrote (R), the file now
//! (N) and the source's text now (S).
//!
//! - A path new to the import: S is written; something else holding it
//!   differently is `import_id_taken`.
//! - Ours untouched (N = R): S is written, or the file deleted when the
//!   source dropped it; nothing when S = R.
//! - Ours edited, the source unmoved (S = R, or both gone): ours kept.
//!   One gone here comes back when `--take source` names its path.
//! - Both moved alike (N = S): nothing to do.
//! - Both moved otherwise: `import_conflict`, ours kept unless `--take
//!   source` covers the path.
//!
//! The next record's `written` is the source's version of every path it
//! still has, taken or not, so a conflict kept is said once per change of
//! the source.

use crate::error::{Code, Error, Result};
use crate::fault::Fault;
use std::collections::{BTreeMap, BTreeSet};

/// Which conflicting paths take the source's version.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Take {
    #[default]
    None,
    All,
    Paths(BTreeSet<String>),
}

impl Take {
    /// Whether it names `p`, not only every path.
    fn names(&self, p: &str) -> bool {
        matches!(self, Take::Paths(s) if s.contains(p))
    }

    pub(crate) fn covers(&self, p: &str) -> bool {
        match self {
            Take::None => false,
            Take::All => true,
            Take::Paths(s) => s.contains(p),
        }
    }
}

/// What an update does.
#[derive(Clone, Debug, Default)]
pub struct Outcome {
    /// What to write (`None` deletes), by path.
    pub writes: Vec<(String, Option<String>)>,
    pub added: Vec<String>,
    pub changed: Vec<String>,
    pub deleted: Vec<String>,
    /// Ours, kept: edited here, the source unchanged (or gone too).
    pub kept: Vec<String>,
    /// Both sides changed: `import_conflict` warnings, each with `path`
    /// and the three hashes (`base`, `ours`, `source`), and `taken` when
    /// `--take source` covered it.
    pub conflicts: Vec<Fault>,
    /// The next record's `written`: the source's version of every path it
    /// still has.
    pub written: BTreeMap<String, String>,
}

/// A text's BLAKE3, as records hold them.
pub fn hash(t: &str) -> String {
    blake3::hash(t.as_bytes()).to_hex().to_string()
}

/// The file at `p` as a record holds it: a `board.json` without its mark of
/// an outlined text (#2331), which its drawings decide and no one edits.
pub fn hash_held(p: &str, bytes: &[u8]) -> String {
    use crate::board::file as bf;
    if p.starts_with(bf::BOARDS)
        && p.ends_with(&format!("/{}", bf::BOARD_FILE))
        && let Some(mut b) = bf::read_board(bytes)
        && std::mem::take(&mut b.outlined_texts)
    {
        return hash(&bf::board_text(&b));
    }
    blake3::hash(bytes).to_hex().to_string()
}

/// The outcome of `rec` (the record's hashes), `now` (each file's hash as
/// the project holds it) and `src` (each path the source plans, its text;
/// `None` for a path it plans to delete), refusing a path new to the
/// import that something else holds differently (`import_id_taken`).
pub fn outcome_checked(
    rec: &BTreeMap<String, String>,
    now: &BTreeMap<String, String>,
    src: &BTreeMap<String, Option<String>>,
    take: &Take,
) -> Result<Outcome> {
    let mut o = Outcome::default();
    let paths: BTreeSet<&String> = rec.keys().chain(src.keys()).collect();
    for p in paths {
        let r = rec.get(p);
        let n = now.get(p);
        let s = src.get(p).cloned().flatten();
        let sh = s.as_deref().map(hash);
        if let Some(h) = &sh {
            o.written.insert(p.clone(), h.clone());
        }
        let Some(rh) = r else {
            match (n, &s) {
                (None, Some(t)) => {
                    o.added.push(p.clone());
                    o.writes.push((p.clone(), Some(t.clone())));
                }
                (Some(nh), Some(_)) if Some(nh) == sh.as_ref() => {}
                (Some(_), Some(_)) => {
                    return Err(Error::new(
                        Code::ImportIdTaken,
                        format!("{p} exists and isn't this import's: the source would write it"),
                    )
                    .with("path", p.as_str()));
                }
                (_, None) => {}
            }
            continue;
        };
        let ours_untouched = n == Some(rh);
        let source_unmoved = sh.as_ref() == Some(rh);
        if ours_untouched {
            match &s {
                Some(t) if !source_unmoved => {
                    o.changed.push(p.clone());
                    o.writes.push((p.clone(), Some(t.clone())));
                }
                Some(_) => {}
                None => {
                    o.deleted.push(p.clone());
                    o.writes.push((p.clone(), None));
                }
            }
        } else if let (None, true, Some(t)) = (n, source_unmoved && take.names(p), &s) {
            // Gone here, or left out (`import::areas`), and asked for by
            // its path (ryueda 27.C).
            o.added.push(p.clone());
            o.writes.push((p.clone(), Some(t.clone())));
        } else if source_unmoved || (s.is_none() && n.is_none()) {
            o.kept.push(p.clone());
        } else if n.is_some() && n == sh.as_ref() {
            // Both moved alike.
        } else {
            let taken = take.covers(p);
            o.conflicts.push(
                Fault::warning(
                    Code::ImportConflict,
                    format!(
                        "{p} changed here and in the source: {}",
                        if taken {
                            "the source's taken"
                        } else {
                            "ours kept (`--take source` takes the source's)"
                        }
                    ),
                )
                .with("path", p.as_str())
                .with("base", rh.as_str())
                .with("ours", n.cloned())
                .with("source", sh.clone())
                .with("taken", taken),
            );
            if taken {
                o.writes.push((p.clone(), s.clone()));
            } else if s.is_none() {
                o.kept.push(p.clone());
            }
        }
    }
    Ok(o)
}

/// [`outcome_checked`] where nothing else holds a path (tests).
#[cfg(test)]
pub fn outcome(
    rec: &BTreeMap<String, String>,
    now: &BTreeMap<String, String>,
    src: &BTreeMap<String, Option<String>>,
    take: &Take,
) -> Outcome {
    outcome_checked(rec, now, src, take).expect("no path held by another")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(s: &str) -> String {
        hash(s)
    }

    fn run(
        rec: &[(&str, &str)],
        now: &[(&str, &str)],
        src: &[(&str, &str)],
        take: Take,
    ) -> Outcome {
        let rec = rec.iter().map(|(p, t)| (p.to_string(), h(t))).collect();
        let now = now.iter().map(|(p, t)| (p.to_string(), h(t))).collect();
        let src = src
            .iter()
            .map(|(p, t)| (p.to_string(), Some(t.to_string())))
            .collect();
        outcome(&rec, &now, &src, &take)
    }

    #[test]
    fn ours_untouched_takes_the_source() {
        let o = run(&[("a", "1")], &[("a", "1")], &[("a", "2")], Take::None);
        assert_eq!(o.writes, [("a".to_owned(), Some("2".to_owned()))]);
        assert_eq!(o.changed, ["a"]);
        assert_eq!(o.written["a"], h("2"));
    }

    #[test]
    fn nothing_moved_writes_nothing() {
        let o = run(&[("a", "1")], &[("a", "1")], &[("a", "1")], Take::None);
        assert!(o.writes.is_empty() && o.changed.is_empty() && o.kept.is_empty());
        assert_eq!(o.written["a"], h("1"));
    }

    #[test]
    fn ours_edited_and_the_source_still_is_kept() {
        let o = run(&[("a", "1")], &[("a", "x")], &[("a", "1")], Take::None);
        assert!(o.writes.is_empty());
        assert_eq!(o.kept, ["a"]);
        assert_eq!(o.written["a"], h("1"));
    }

    #[test]
    fn both_moved_is_a_conflict_kept_unless_taken() {
        let o = run(&[("a", "1")], &[("a", "x")], &[("a", "2")], Take::None);
        assert!(o.writes.is_empty());
        assert_eq!(o.conflicts.len(), 1);
        assert_eq!(o.conflicts[0].error.code, Code::ImportConflict);
        assert_eq!(o.conflicts[0].error.details["taken"], false);
        assert_eq!(
            o.written["a"],
            h("2"),
            "the source's version is the next base"
        );
        let o = run(
            &[("a", "1")],
            &[("a", "x")],
            &[("a", "2")],
            Take::Paths(["a".to_owned()].into()),
        );
        assert_eq!(o.writes, [("a".to_owned(), Some("2".to_owned()))]);
        assert_eq!(o.conflicts[0].error.details["taken"], true);
        let o = run(&[("a", "1")], &[("a", "x")], &[("a", "2")], Take::All);
        assert_eq!(o.writes, [("a".to_owned(), Some("2".to_owned()))]);
    }

    #[test]
    fn both_moved_alike_is_nothing() {
        let o = run(&[("a", "1")], &[("a", "2")], &[("a", "2")], Take::None);
        assert!(o.writes.is_empty() && o.conflicts.is_empty() && o.kept.is_empty());
    }

    #[test]
    fn gone_from_the_source_is_deleted_when_ours_is_untouched_else_kept_as_ours() {
        let o = run(
            &[("a", "1"), ("b", "1")],
            &[("a", "1"), ("b", "x")],
            &[],
            Take::None,
        );
        assert_eq!(o.writes, [("a".to_owned(), None)]);
        assert_eq!(o.deleted, ["a"]);
        assert_eq!(o.conflicts.len(), 1, "b: edited here, dropped there");
        assert_eq!(o.kept, ["b"]);
        assert!(o.written.is_empty(), "neither is the import's any more");
    }

    #[test]
    fn new_in_the_source_is_added_and_a_stranger_there_is_taken() {
        let o = run(&[], &[], &[("a", "1")], Take::None);
        assert_eq!(o.added, ["a"]);
        assert_eq!(o.writes, [("a".to_owned(), Some("1".to_owned()))]);
        let e = outcome_checked(
            &BTreeMap::new(),
            &[("a".to_owned(), h("z"))].into(),
            &[("a".to_owned(), Some("1".to_owned()))].into(),
            &Take::None,
        )
        .unwrap_err();
        assert_eq!(e.code, Code::ImportIdTaken);
        // The same bytes there already are no stranger.
        let o = outcome(
            &BTreeMap::new(),
            &[("a".to_owned(), h("1"))].into(),
            &[("a".to_owned(), Some("1".to_owned()))].into(),
            &Take::None,
        );
        assert!(o.writes.is_empty());
    }

    #[test]
    fn a_file_we_deleted_stays_deleted_while_the_source_hasnt_moved() {
        let o = run(&[("a", "1")], &[], &[("a", "1")], Take::None);
        assert!(o.writes.is_empty());
        assert_eq!(o.kept, ["a"]);
    }

    #[test]
    fn a_file_we_deleted_that_the_source_changed_is_a_conflict() {
        let o = run(&[("a", "1")], &[], &[("a", "2")], Take::None);
        assert!(o.writes.is_empty());
        assert_eq!(o.conflicts.len(), 1);
        assert!(o.conflicts[0].error.details["ours"].is_null());
    }
}
