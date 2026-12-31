//! Cuts through a form's flat floor (#2244): a hole or a slot in an
//! offset's raised plate, whose walls meet nothing of the sheet but that
//! form.
//!
//! Recognition sets a form's faces aside, so such walls are left joined to
//! no flange. They are the form's: a set of faces joined to each other and,
//! past their own edges, to planar faces of one form alone, all on two
//! parallel planes facing apart, each wall lying between the two. The rest
//! of the sheet is never one: it holds its flanges' sides, and they don't
//! lie between a form's two planes. A cut that reaches a ramp or stops
//! inside the floor isn't one either, and is refused as before.

use super::cells::Verdict;
use super::flanges::{depth, same};
use super::shape::{self, Flat, across, edges_of, flat};
use super::slab::{self, Slab};
use crate::geom::UnitVector3;
use crate::topo::{Body, FaceId};
use std::collections::{BTreeMap, BTreeSet};

/// A cut through a form's floor.
pub(super) struct Cut {
    /// The form, by its place in what [`cuts`] was given.
    pub(super) form: usize,
    pub(super) walls: BTreeSet<FaceId>,
    /// The floor's normal, either way.
    pub(super) normal: UnitVector3,
}

/// The cuts through the floors of `forms`, each given as its faces.
/// `scale` is the body's size, for angles from lengths.
pub(super) fn cuts(b: &Body, forms: &[BTreeSet<FaceId>], tol: f64, scale: f64) -> Vec<Cut> {
    if forms.is_empty() {
        return Vec::new();
    }
    let owner: BTreeMap<FaceId, usize> = forms
        .iter()
        .enumerate()
        .flat_map(|(i, fs)| fs.iter().map(move |&f| (f, i)))
        .collect();
    let mut seen: BTreeSet<FaceId> = BTreeSet::new();
    let mut out = Vec::new();
    for start in b.faces() {
        if owner.contains_key(&start) || !seen.insert(start) {
            continue;
        }
        // The faces joined to it without crossing a form, and the forms'
        // faces round them.
        let mut walls = BTreeSet::from([start]);
        let mut round = BTreeSet::new();
        let mut next = vec![start];
        while let Some(f) = next.pop() {
            for e in edges_of(b, f) {
                let Some(g) = across(b, e, f) else { continue };
                if owner.contains_key(&g) {
                    round.insert(g);
                } else if walls.insert(g) {
                    seen.insert(g);
                    next.push(g);
                }
            }
        }
        let Some(&form) = round.first().map(|f| &owner[f]) else {
            continue;
        };
        if round.iter().any(|f| owner[f] != form) {
            continue;
        }
        if let Some(normal) = through(b, &walls, &round, tol, scale) {
            out.push(Cut {
                form,
                walls,
                normal,
            });
        }
    }
    out
}

/// The normal of the floor `walls` cut through, where the faces `round`
/// them lie on two parallel planes facing apart and every wall certainly
/// lies between those.
fn through(
    b: &Body,
    walls: &BTreeSet<FaceId>,
    round: &BTreeSet<FaceId>,
    tol: f64,
    scale: f64,
) -> Option<UnitVector3> {
    let planes: Vec<Flat> = round.iter().map(|&f| flat(b, f)).collect::<Option<_>>()?;
    let eps = tol
        + round
            .iter()
            .map(|&f| shape::face_tolerance(b, f))
            .fold(0.0, f64::max);
    let (near, far): (Vec<Flat>, Vec<Flat>) = planes
        .iter()
        .copied()
        .partition(|p| same(&planes[0], p, eps, scale));
    let (first, other) = (near.first()?, far.first()?);
    let t = depth(first, other, eps, scale)?;
    if !far.iter().all(|p| same(other, p, eps, scale)) {
        return None;
    }
    let slab = Slab::behind(first, t);
    walls
        .iter()
        .all(|&w| slab::face_within(b, w, &slab, tol) == Verdict::Yes)
        .then_some(first.normal)
}
