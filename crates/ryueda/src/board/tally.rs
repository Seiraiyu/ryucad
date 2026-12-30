//! What stopped the places a search looked at (ryueda 27.D, #1914):
//! `find-site`'s `blocked`.

use serde_json::{Value, json};

use crate::error::Code;

/// The references one code lists at most.
const REFS: usize = 3;

/// Each place turned down, counted once under the first thing that
/// stopped it: its finding's code, and what it met there.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tally {
    by: Vec<(Code, usize, Vec<String>)>,
}

impl Tally {
    /// A place turned down for `code` by `refs`, the nearest places first:
    /// the first [`REFS`] references met are kept.
    pub fn add<S: Into<String>>(&mut self, code: Code, refs: impl IntoIterator<Item = S>) {
        let i = match self.by.iter().position(|(c, ..)| *c == code) {
            Some(i) => i,
            None => {
                self.by.push((code, 0, Vec::new()));
                self.by.len() - 1
            }
        };
        let (_, n, kept) = &mut self.by[i];
        *n += 1;
        for r in refs {
            if kept.len() >= REFS {
                break;
            }
            let r = r.into();
            if !kept.contains(&r) {
                kept.push(r);
            }
        }
    }

    /// How many places were turned down.
    pub fn count(&self) -> usize {
        self.by.iter().map(|(_, n, _)| n).sum()
    }

    /// The codes, most frequent first, then the one met first.
    fn ordered(&self) -> Vec<(Code, usize, &[String])> {
        let mut v: Vec<_> = (self.by.iter())
            .map(|(c, n, r)| (*c, *n, r.as_slice()))
            .collect();
        v.sort_by_key(|(_, n, _)| std::cmp::Reverse(*n));
        v
    }

    /// `[{code, count, refs}]`, most frequent first.
    pub fn json(&self) -> Value {
        self.ordered()
            .into_iter()
            .map(|(code, count, refs)| json!({"code": code, "count": count, "refs": refs}))
            .collect()
    }

    /// Every reference kept, in the same order, each once.
    pub fn refs(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for r in self.ordered().into_iter().flat_map(|(_, _, r)| r) {
            if !out.contains(r) {
                out.push(r.clone());
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_most_frequent_comes_first_with_three_references() {
        let mut t = Tally::default();
        t.add(Code::DrcEdgeClearance, ["b:edge"]);
        for r in ["b:R1", "b:R2", "b:R1", "b:R3", "b:R4"] {
            t.add(Code::DrcCourtyardOverlap, [r]);
        }
        assert_eq!(t.count(), 6);
        assert_eq!(
            t.json(),
            json!([
                {"code": "drc_courtyard_overlap", "count": 5, "refs": ["b:R1", "b:R2", "b:R3"]},
                {"code": "drc_edge_clearance", "count": 1, "refs": ["b:edge"]},
            ])
        );
        assert_eq!(t.refs(), ["b:R1", "b:R2", "b:R3", "b:edge"]);
    }
}
