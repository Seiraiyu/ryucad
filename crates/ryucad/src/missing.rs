//! What a model shown lacks: the failing features a solid would have been
//! made or changed by, in its part and in every part it inserts, at any
//! depth. An insert shows its source as far as it built and doesn't fail
//! (`insert_source_failed` warns), so an answer that must be whole, a flat
//! (#2246) or an export
//! (#2256), looks here, not only at its own part's failures.

use crate::doc::assembly::Rev;
use crate::doc::files::Feature;
use crate::doc::id::Id;
use crate::doc::project::Part;
use crate::error::Result;
use crate::rebuild::PartResult;
use crate::session::Session;
use crate::solid::Solids;
use serde_json::Value;
use std::collections::BTreeSet;

/// A part at a revision, and the one solid of it to look at (`None`: all
/// it holds).
type At = (Id, Rev, Option<Id>);

/// A failing feature: its part, that part's revision, and its ID.
pub(crate) type Failed = (Id, Rev, Id);

/// The failing features solid `solid` of `part`, as `s` shows it, is
/// missing, as an export's `failing` lists them: its part's in list order,
/// then each inserted part's, by that part and the revision its insert
/// names. Those of its chain and of what its chain reads, any other that
/// names it, and one whose file says nothing of what it acts on. What
/// fails in a solid it reads nothing of isn't among them.
pub(crate) fn from_solid(s: &mut Session, part: &Id, solid: &Id) -> Result<Vec<Value>> {
    let from = (part.clone(), Rev::Working, Some(solid.clone()));
    Ok(walk(s, from)?.into_iter().map(|(_, row)| row).collect())
}

/// The failing features of the parts `part` at `rev` inserts, at any
/// depth, and `part`'s own: everything its solids would have been made or
/// changed by. Each with its part, revision and feature.
pub(crate) fn from_part(s: &mut Session, part: &Id, rev: &Rev) -> Result<Vec<(Failed, Value)>> {
    walk(s, (part.clone(), rev.clone(), None))
}

fn walk(s: &mut Session, from: At) -> Result<Vec<(Failed, Value)>> {
    let (mut out, mut listed) = (Vec::new(), BTreeSet::new());
    let mut seen: BTreeSet<At> = BTreeSet::from([from.clone()]);
    let mut todo = std::collections::VecDeque::from([from]);
    while let Some((part, rev, solid)) = todo.pop_front() {
        let (p, r, _) = s.node(&part, &rev)?;
        let (failing, inserted) = here(&p, &r, solid.as_ref());
        for f in failing {
            let at = (part.clone(), rev.clone(), f.clone());
            if listed.insert(at.clone())
                && let Some((_, Err(e))) = r.features.iter().find(|(x, _)| *x == f)
            {
                out.push((at, crate::export::failing(&part, &rev.to_json(), &f, e)));
            }
        }
        for at in inserted {
            if seen.insert(at.clone()) {
                todo.push_back(at);
            }
        }
    }
    Ok(out)
}

/// The failing features of `p` that `solid` (else the whole part) is
/// missing, in list order, and the parts it takes solids from by inserts
/// that built, each with the solid taken.
fn here(p: &Part, r: &PartResult, solid: Option<&Id>) -> (Vec<Id>, BTreeSet<At>) {
    let solids = Solids::of(p);
    let mut inserted = BTreeSet::new();
    let mut todo: Vec<Id> = Vec::new();
    // Solid `key` as `reader` sees it, else as the part shows it: the
    // features of its chain so far, and the source of an inserted one.
    let mut solid_of = |key: &Id, reader: Option<&Id>, todo: &mut Vec<Id>| {
        let founder = key.founder();
        if let Some(Ok(Feature::Insert(i))) = p.features.get(&founder)
            && r.output(&founder).is_some()
        {
            inserted.insert((i.part.clone(), i.rev.clone(), key.rest()));
        }
        let chain = solids.chain(key).unwrap_or_default();
        let upto = match reader.and_then(|x| solids.view(key, x)) {
            Some(last) => chain.iter().position(|f| f == last).map_or(0, |i| i + 1),
            None => chain.len(),
        };
        todo.push(founder);
        todo.extend(chain[..upto].iter().cloned());
    };
    match solid {
        Some(x) => solid_of(x, None, &mut todo),
        None => {
            for f in p.order() {
                solid_of(f, None, &mut todo);
            }
        }
    }
    let mut read: BTreeSet<Id> = BTreeSet::new();
    while let Some(f) = todo.pop() {
        if !read.insert(f.clone()) {
            continue;
        }
        if let Some(Ok(x)) = p.features.get(&f) {
            for input in crate::graph::inputs(x) {
                solid_of(input, Some(&f), &mut todo);
            }
        }
    }
    let names = |f: &Id| match (solid, p.features.get(f)) {
        (None, _) => true,
        (Some(s), Some(Ok(x))) => x.targets().contains(&s),
        (Some(s), _) => p.acts.get(f).is_none_or(|a| a.acts_on.contains(s)),
    };
    let failing = r
        .features
        .iter()
        .filter(|(f, o)| o.is_err() && (read.contains(f) || names(f)))
        .map(|(f, _)| f.clone())
        .collect();
    (failing, inserted)
}
