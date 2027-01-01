//! Many places, one cause: a bolt pattern's 72 deep holes are one finding.

use crate::finding::{Finding, Level, Raw, Severity};
use crate::verdict::{ALLOWANCE, Bound, Verdict};
use ryukei::interval::Interval;
use std::cmp::Ordering;

/// The findings of a part's results, worst first; clear results give none.
///
/// Faults are one finding when they share the rule, the features, the limit
/// and, within the resolution, what was measured. Answers that can't be
/// given are one when they share the rule and the reason. The order the
/// results come in changes nothing.
pub fn fold(mut raws: Vec<Raw>) -> Vec<Finding> {
    raws.retain(|r| r.verdict != Verdict::Clear);
    for r in &mut raws {
        for names in [&mut r.features, &mut r.members] {
            names.sort();
            names.dedup();
        }
    }
    raws.sort_by(|a, b| cause(a, b).then_with(|| place(a, b)));
    let mut out = Vec::new();
    for same in raws.chunk_by(|a, b| cause(a, b).is_eq()) {
        // Each is held to its group's first place, never to the last one
        // in, so a chain of tiny steps can't join two sizes.
        let mut groups: Vec<Vec<&Raw>> = Vec::new();
        for r in same {
            match groups.iter_mut().find(|g| alike(g[0], r)) {
                Some(g) => g.push(r),
                None => groups.push(vec![r]),
            }
        }
        out.extend(groups.iter().map(|g| finding(g)));
    }
    out.sort_by(|a, b| {
        (a.severity, a.verdict, a.rule, &a.features, &a.members).cmp(&(
            b.severity,
            b.verdict,
            b.rule,
            &b.features,
            &b.members,
        ))
    });
    out
}

/// Whether they could be one finding, sizes aside.
fn cause(a: &Raw, b: &Raw) -> Ordering {
    let index = |r: &Raw| r.limit.map(|l| l.index);
    a.verdict
        .cmp(&b.verdict)
        .then(a.rule.cmp(b.rule))
        .then(b.impossible.cmp(&a.impossible))
        .then_with(|| match a.verdict {
            Verdict::CannotSay => a.reason.cmp(&b.reason),
            _ => a.features.cmp(&b.features).then(index(a).cmp(&index(b))),
        })
}

/// A fixed order of places: by name, then by size and position, for places
/// that share a name.
fn place(a: &Raw, b: &Raw) -> Ordering {
    let numbers = |r: &Raw| {
        let sizes = r.measured.iter().map(|(_, m)| *m);
        sizes
            .chain(r.limit.map(|l| l.value))
            .flat_map(|i| [i.lo(), i.hi()])
            .chain(r.at.into_iter().flatten())
            .collect::<Vec<f64>>()
    };
    a.members
        .cmp(&b.members)
        .then_with(|| a.features.cmp(&b.features))
        .then_with(|| {
            let (x, y) = (numbers(a), numbers(b));
            x.len().cmp(&y.len()).then_with(|| {
                let mut each = x.iter().zip(&y).map(|(x, y)| x.total_cmp(y));
                each.find(|o| o.is_ne()).unwrap_or(Ordering::Equal)
            })
        })
}

/// Whether they measure the same, within the resolution.
fn alike(a: &Raw, b: &Raw) -> bool {
    let near = |x: Interval, y: Interval| {
        (x.lo() - y.lo()).abs() <= ALLOWANCE && (x.hi() - y.hi()).abs() <= ALLOWANCE
    };
    a.verdict == Verdict::CannotSay
        || a.each_side == b.each_side
            && a.measured.len() == b.measured.len()
            && a.measured
                .iter()
                .zip(&b.measured)
                .all(|(x, y)| x.0 == y.0 && near(x.1, y.1))
            && match (a.limit, b.limit) {
                (Some(x), Some(y)) => near(x.value, y.value),
                (x, y) => x.is_none() && y.is_none(),
            }
}

/// How far past its limit a place is, at least.
pub(crate) fn short(r: &Raw) -> f64 {
    match (r.limit, r.measured.first()) {
        (Some(l), Some((_, m))) => match l.bound {
            Bound::Min => (l.value - *m).lo(),
            Bound::Max => (*m - l.value).lo(),
        },
        _ => f64::NEG_INFINITY,
    }
}

/// `group` is never empty, and in `place`'s order.
fn finding(group: &[&Raw]) -> Finding {
    let first = group[0];
    let union = |of: fn(&Raw) -> &Vec<String>| {
        let mut all: Vec<String> = group.iter().flat_map(|r| of(r)).cloned().collect();
        all.sort();
        all.dedup();
        all
    };
    let worst = group
        .iter()
        .fold(first, |w, r| if short(r) > short(w) { r } else { w });
    let least = first.limit.is_some_and(|l| l.level == Level::Least);
    let error = first.verdict == Verdict::Fault && (first.impossible || least);
    Finding {
        rule: first.rule,
        verdict: first.verdict,
        severity: if error {
            Severity::Error
        } else {
            Severity::Warning
        },
        reason: first.reason.clone(),
        features: union(|r| &r.features),
        count: group.len(),
        members: union(|r| &r.members),
        measured: worst.measured.clone(),
        limit: worst.limit,
        impossible: first.impossible,
        each_side: first.each_side && first.verdict == Verdict::Fault,
        at: first.at,
    }
}
