//! What a model shown lacks: the failing features a solid would have been
//! made or changed by, in its part and in every part it inserts, at any
//! depth. An insert shows its source as far as it built and doesn't fail
//! (`insert_source_failed` warns), so an answer that must be whole, a flat
//! (#2246) or an export
//! (#2256), looks here, not only at its own part's failures. An answer that
//! shows the last good shape instead warns of them ([`warnings`], #2255).

use crate::doc::assembly::Rev;
use crate::doc::files::{Feature, PartKind};
use crate::doc::id::Id;
use crate::doc::project::Part;
use crate::error::{Error, Result};
use crate::rebuild::{Output, PartResult};
use crate::session::Session;
use crate::solid::Solids;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// A part at a revision, and the one solid of it to look at (`None`: all
/// it holds).
type At = (Id, Rev, Option<Id>);

/// A failing feature: its part, that part's revision, and its ID, or
/// `None` where the part's own file can't be read, so none of its features
/// are known.
pub(crate) type Failed = (Id, Rev, Option<Id>);

/// One, and why it fails.
pub(crate) type Failure = (Failed, Error);

/// The failing features solid `solid` of `part`, as `s` shows it, is
/// missing, as an export's `failing` lists them: its part's in list order,
/// then each inserted part's, by that part and the revision its insert
/// names. Those of its chain and of what its chain reads, any other that
/// names it, and one whose file says nothing of what it acts on. What
/// fails in a solid it reads nothing of isn't among them.
pub(crate) fn from_solid(s: &mut Session, part: &Id, solid: &Id) -> Result<Vec<Value>> {
    Ok(of_solid(s, part, solid)?.iter().map(row).collect())
}

/// [`from_solid`]'s, each with its error.
pub(crate) fn of_solid(s: &mut Session, part: &Id, solid: &Id) -> Result<Vec<Failure>> {
    walk(s, (part.clone(), Rev::Working, Some(solid.clone())))
}

/// `failure` as an export's `failing` lists it.
fn row(((part, rev, f), e): &Failure) -> Value {
    crate::export::failing(part, &rev.to_json(), f.as_ref(), e)
}

/// The failing features of the parts `part` at `rev` inserts, at any
/// depth, and `part`'s own: everything its solids would have been made or
/// changed by. Each with its part, revision and feature.
pub(crate) fn from_part(s: &mut Session, part: &Id, rev: &Rev) -> Result<Vec<(Failed, Value)>> {
    let failures = of_part(s, part, rev)?;
    Ok(failures
        .into_iter()
        .map(|f| (f.0.clone(), row(&f)))
        .collect())
}

/// [`from_part`]'s, each with its error.
pub(crate) fn of_part(s: &mut Session, part: &Id, rev: &Rev) -> Result<Vec<Failure>> {
    walk(s, (part.clone(), rev.clone(), None))
}

/// The failing features of `part` at `rev` and of every part it places or
/// inserts, at any depth: what a view of it, a part or an assembly, is
/// missing, and those parts whose own file can't be read. Whether anything
/// fails in a part that reads no other is asked of its model: fetching the
/// rebuilds the budget had let go took longer than the answer, and held
/// them all (#2422).
pub(crate) fn of_model(s: &mut Session, part: &Id, rev: &Rev) -> Result<Vec<Failure>> {
    let (mut out, mut inserting) = (Vec::new(), Vec::new());
    let mut failing = Vec::new();
    s.each_node(part, rev, |r, at| {
        if r.leaf(&at.0, &at.1) {
            let fails = r.model(&at.0, &at.1)?.failing.is_some();
            if !fails && r.files(&at.0, &at.1)?.file.is_ok() {
                return Ok(());
            }
            failing.push(at.0.clone());
        }
        let (p, result) = r.seen(&at.0, &at.1)?;
        if let Err(e) = &p.file {
            out.push(((at.0.clone(), at.1.clone(), None), e.clone()));
        }
        let mut inserts = false;
        for (f, o) in &result.features {
            match o {
                Ok(o) => inserts |= o.inserted().is_some(),
                Err(e) => out.push(((at.0.clone(), at.1.clone(), Some(f.clone())), e.clone())),
            }
        }
        if inserts {
            inserting.push(at.clone());
        }
        Ok(())
    })?;
    // Explained from their rebuilds, which are held now: one just fetched
    // gives its errors bare.
    for ((id, rev, _), e) in &mut out {
        if *rev == Rev::Working && failing.contains(id) {
            *e = s.explain(id, e.clone());
        }
    }
    // The part asked for, then the others by name, each one's features as
    // it lists them.
    out.sort_by(|((a, x, _), _), ((b, y, _), _)| (a != part, a, x).cmp(&(b != part, b, y)));
    inserting.sort();
    for (id, rev) in inserting {
        out.extend(of_part(s, &id, &rev)?);
    }
    Ok(out)
}

/// [`of_model`] of what `reference` names: a part or an assembly, an
/// occurrence (`<asm>/<path>`), or a solid of either.
pub(crate) fn of_reference(s: &mut Session, reference: &str) -> Result<Vec<Failure>> {
    let mut steps = reference.split('/');
    let mut part = crate::part::part_id(steps.next().unwrap_or_default())?;
    let mut rev = Rev::Working;
    let steps: Vec<&str> = steps.collect();
    let mut rest = &steps[..];
    while !rest.is_empty() {
        let (p, r, _) = s.node(&part, &rev)?;
        if crate::part::part_kind(&p) != PartKind::Assembly {
            let solid = Id::solid_key(&rest.join("/"), "feature")?;
            return walk(s, (part, rev, Some(solid)));
        }
        // An instance's step, or a pattern's copy's and its seed's.
        let placed = r.features.iter().find_map(|(f, o)| match o.as_ref().ok()? {
            Output::Instance(x) if rest[0] == f.as_str() => {
                Some((1, x.part.clone(), x.rev.clone()))
            }
            Output::Copies(c) => c
                .copies
                .iter()
                .find(|x| {
                    rest.get(1) == Some(&x.seed.as_str()) && rest[0] == Id::copy(f, &x.key).as_str()
                })
                .map(|x| (2, x.placed.part.clone(), x.placed.rev.clone())),
            _ => None,
        });
        let Some((took, to, at)) = placed else {
            return Ok(Vec::new());
        };
        (part, rev, rest) = (to, at, &rest[took..]);
    }
    of_model(s, &part, &rev)
}

/// The failures that say why a part doesn't build, each with those that
/// fail only because of it: `list` is features failing in one part, in its
/// order, each with the feature its error blames ([`blamed`]). A failure
/// blaming one not in the list is its own reason.
fn roots(list: &[(&str, Option<&str>)]) -> Vec<(usize, Vec<usize>)> {
    let mut out: Vec<(usize, Vec<usize>)> = Vec::new();
    // Where in `out` each feature's reason is. A feature reads only those
    // before it.
    let mut at: BTreeMap<&str, usize> = BTreeMap::new();
    for (i, (feature, blames)) in list.iter().enumerate() {
        // An inserted solid's key blames its insert.
        let of = blames.and_then(|b| at.get(b.split('/').next().unwrap_or(b)));
        let k = match of {
            Some(&k) => {
                out[k].1.push(i);
                k
            }
            None => {
                out.push((i, Vec::new()));
                out.len() - 1
            }
        };
        at.insert(feature, k);
    }
    out
}

/// The feature a `dependency_failed` (as an answer gives it) blames.
fn blamed(e: &Value) -> Option<&str> {
    (e["code"] == "dependency_failed")
        .then(|| e["details"]["dependency"].as_str())
        .flatten()
}

/// Features failing in one part, in its order, each with its error as an
/// answer gives it.
pub(crate) type Fails<'a> = Vec<(&'a str, Value)>;

/// Keeps of `fails`, features failing in one part in its order after a
/// write to `written`, what the write's answer warns of, given what failed
/// `before` it: `written` itself, what built before, what failed before
/// only because of another and now fails for its own reason (mending that
/// one shows it), and what fails because of any of these.
pub(crate) fn news(fails: &mut Fails, written: &str, before: &Fails) {
    let mut kept: BTreeSet<&str> = BTreeSet::new();
    fails.retain(|(f, e)| {
        let new = *f == written
            || match before.iter().find(|(x, _)| x == f) {
                None => true,
                Some((_, was)) => match blamed(e) {
                    None => blamed(was).is_some(),
                    Some(b) => kept.contains(b.split('/').next().unwrap_or(b)),
                },
            };
        if new {
            kept.insert(*f);
        }
        new
    });
}

/// How many of the features failing because of another a warning names.
const NAMED: usize = 5;

/// `feature_failed` for `fails`, features of `part` failing with their
/// errors, in its order: one for each that fails for its own reason, with
/// `dependents`, how many fail because of it and the first few (#2265).
/// `text` says it, given the feature and its error's message.
pub(crate) fn once_each(
    part: &str,
    fails: &[(&str, Value)],
    text: impl Fn(&str, &str) -> String,
) -> Vec<Value> {
    let blames: Vec<_> = fails.iter().map(|(f, e)| (*f, blamed(e))).collect();
    roots(&blames)
        .into_iter()
        .map(|(i, because)| {
            let (f, e) = &fails[i];
            let mut message = text(f, e["message"].as_str().unwrap_or_default());
            let mut w = json!({"code": "feature_failed", "part": part, "feature": f, "error": e});
            let n = because.len();
            if n > 0 {
                let first: Vec<&str> = because.iter().take(NAMED).map(|k| fails[*k].0).collect();
                let rest = if n > first.len() { ", …" } else { "" };
                let fail = if n == 1 { "fails" } else { "fail" };
                message = format!(
                    "{message}; {n} more {fail} because of it: {}{rest}",
                    first.join(", ")
                );
                w["dependents"] = json!({"count": n, "first": first});
            }
            w["message"] = json!(message);
            w
        })
        .collect()
}

/// [`once_each`] for an answer that shows parts as far as they built
/// (#2255), each part's in turn, with `rev` for a part not read as it is
/// worked on. `so` says what a failure makes of the answer. A part whose
/// own file can't be read is `part_failed`.
pub(crate) fn warnings(failures: Vec<Failure>, so: impl Fn(&Id) -> String) -> Vec<Value> {
    let mut seen = BTreeSet::new();
    // Each part's, in the order the parts came.
    let mut parts: Vec<(&Id, &Rev, Option<&Error>, Fails)> = Vec::new();
    let mut index: BTreeMap<(&Id, &Rev), usize> = BTreeMap::new();
    for (at, e) in &failures {
        if !seen.insert(at) {
            continue;
        }
        let (part, rev, f) = at;
        let k = *index.entry((part, rev)).or_insert(parts.len());
        if k == parts.len() {
            parts.push((part, rev, None, Vec::new()));
        }
        match f {
            Some(f) => parts[k].3.push((f.as_str(), json!(e))),
            None => parts[k].2 = Some(e),
        }
    }
    let mut out = Vec::new();
    for (part, rev, unread, fails) in &parts {
        let at = rev.label().map(|l| format!(" at {l}")).unwrap_or_default();
        let mut said: Vec<Value> = unread
            .iter()
            .map(|e| {
                json!({"code": "part_failed", "part": part, "error": e,
                       "message": format!("part {part}{at} can't be read, so nothing of it is here: {}", e.message)})
            })
            .collect();
        said.extend(once_each(part.as_str(), fails, |f, why| {
            format!("part {part}{at}: feature {f} fails, {}: {why}", so(part))
        }));
        if **rev != Rev::Working {
            for w in &mut said {
                w["rev"] = rev.to_json();
            }
        }
        out.extend(said);
    }
    out
}

/// [`warnings`] of a view: what the features make isn't in it.
pub(crate) fn unseen(failures: Vec<Failure>) -> Vec<Value> {
    warnings(failures, |_| "so what it makes is missing here".to_owned())
}

/// Adds `more` to the warnings `answer` has.
pub(crate) fn warn(answer: &mut Value, more: Vec<Value>) {
    if more.is_empty() {
        return;
    }
    match answer.get_mut("warnings").and_then(Value::as_array_mut) {
        Some(list) => list.extend(more),
        None => answer["warnings"] = json!(more),
    }
}

fn walk(s: &mut Session, from: At) -> Result<Vec<Failure>> {
    let (mut out, mut listed) = (Vec::new(), BTreeSet::new());
    let mut seen: BTreeSet<At> = BTreeSet::from([from.clone()]);
    let mut todo = std::collections::VecDeque::from([from]);
    while let Some((part, rev, solid)) = todo.pop_front() {
        let (p, r, _) = s.node(&part, &rev)?;
        let (failing, inserted) = here(&p, &r, solid.as_ref());
        for f in failing {
            let at = (part.clone(), rev.clone(), Some(f.clone()));
            if listed.insert(at.clone())
                && let Some((_, Err(e))) = r.features.iter().find(|(x, _)| *x == f)
            {
                out.push((at, e.clone()));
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

#[cfg(test)]
mod tests {
    use super::roots;

    #[test]
    fn a_failure_is_counted_under_the_one_that_caused_it() {
        let list = [
            ("r", None),
            ("c1", Some("r")),
            ("x", None),
            ("c2", Some("c1")),
            ("y", Some("x/u1")),
            // Blames one that isn't in the list: its own reason here.
            ("z", Some("gone")),
            ("c3", Some("c2")),
        ];
        assert_eq!(
            roots(&list),
            [(0, vec![1, 3, 6]), (2, vec![4]), (5, vec![])]
        );
        assert!(roots(&[]).is_empty());
    }

    /// #2422: what fails in the parts an assembly places is said the same
    /// whether their rebuilds are held or the budget let them go, and only
    /// those of the parts that fail come back.
    #[test]
    fn a_views_failing_parts_are_named_without_their_rebuilds() {
        use crate::testing::call;
        use serde_json::json;
        let (d, mut s) = crate::field::tests::beside_plain_parts();
        let mut must = |m: &str, p: serde_json::Value| {
            call(&mut s, m, p.clone()).unwrap_or_else(|e| panic!("{m} {p}: {e:?}"))
        };
        // q1's fillet can't be as large as its box; q2's second one names
        // the edge its first took, by a hand edit below.
        let mut edges = Vec::new();
        for (part, id, radius, nth) in [
            ("q1", "f", "50 mm", 0),
            ("q2", "f", "1 mm", 0),
            ("q2", "g", "1 mm", 1),
        ] {
            let v = must("inspect", json!({"part": part, "feature": "b"}));
            let edge = v["bodies"][0]["edges"][nth]["name"].as_str().unwrap();
            must(
                "feature.add",
                json!({"part": part, "type": "fillet", "id": id, "radius": radius,
                       "edges": [format!("{part}/b/{edge}")]}),
            );
            edges.push(edge.to_owned());
        }
        let g = d.path().join("parts/q2/features/g.json");
        let text = std::fs::read_to_string(&g).unwrap();
        std::fs::write(&g, text.replace(&edges[2], &edges[1])).unwrap();
        must("part.create", json!({"part": "ins"}));
        must(
            "feature.add",
            json!({"part": "ins", "type": "insert", "id": "i", "of": "q1", "rev": "working"}),
        );
        must(
            "feature.add",
            json!({"part": "a", "type": "instance", "id": "more", "of": "ins"}),
        );
        let asked = |s: &mut crate::session::Session, asm: &str| {
            let part = crate::doc::id::Id::parse(asm, "part").unwrap();
            super::of_model(s, &part, &crate::doc::assembly::Rev::Working).unwrap()
        };
        let plain = crate::field::tests::brings_back(&mut s, 2, |s| asked(s, "plain"));
        let a = crate::field::tests::brings_back(&mut s, 2, |s| asked(s, "a"));
        for (failures, want) in [
            (&plain, &["q1/f", "q2/g"][..]),
            (&a, &["q1/f", "q2/g", "q1/f"][..]),
        ] {
            let mut named = Vec::new();
            for ((part, _, f), e) in failures {
                let f = f.as_ref().unwrap();
                named.push(format!("{part}/{f}"));
                // As the part's own rebuild says it.
                let r = s.rebuilt(part).unwrap();
                let own = r.features.iter().find(|(x, _)| x == f).unwrap();
                assert_eq!(own.1.as_ref().err(), Some(e));
            }
            assert_eq!(named, want);
        }
        let g = &plain[1].1;
        assert_eq!(g.code, crate::error::Code::ReferenceUnresolved);
        assert_eq!(g.details["removed_by"], json!("f"), "{g:?}");
    }
}
