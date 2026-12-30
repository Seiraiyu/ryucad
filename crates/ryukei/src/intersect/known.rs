//! Known seams (design 551, plan 18.C, #652): two faces met along a curve
//! their surfaces are known to share, with no trace along it.
//!
//! The re-trim carries kept faces past their edges. Two kept faces that
//! were tangent along an edge of the input have surfaces that still hold
//! its curve (a carry extends a surface without changing it), so their
//! working faces meet tangentially along it, where no trace can certify
//! a crossing (FTC 07 and FTC 10: 2 to 26M units a pair, then
//! `Uncertain`). Here that curve is the faces' branch:
//!
//! - run on along its own parameter over the box the faces share (a
//!   line's whole stretch in it, a circle's or an ellipse's period),
//!   where both pcurves are lines in the parameter plane, so their affine
//!   maps still hold;
//! - certified within [`SEAM_SLACK`] times the edge's tolerance of both
//!   surfaces through its pcurves ([`pcurve_certified`]);
//! - with one face certified to keep off the other's surface outside a
//!   strip round it as wide as surfaces meeting tangentially stay within
//!   the touch rule's reach of each other, `sqrt(2 × size × reach)`
//!   ([`face_beside_rails`]): the self-intersection check's rule for faces
//!   tangent along an edge they share; or, failing that, each face on its
//!   own side of the seam's plane outside the strip ([`section_apart`]):
//!   the check's rule for blends across a section (design 642).
//!
//! The branch is then cut where the faces' edges meet the other surface
//! and placed in both, as a traced one is ([`placed`]). Anything else
//! withholds the rule: the caller traces the pair as before.

use super::Failure;
use super::beside::{
    face_beside_rails, face_beside_rails_near, face_boxes, opposite_sides, section_plane,
};
use super::face::{
    FaceMeet, NEARLY_TANGENT, edges, edges_together, face_box, max_tolerance, overlap, placed,
    shifted, surface_of,
};
use super::fit::{fit_pcurve, fit_pcurve_within, pcurve_certified};
use super::ss::Branch;
use crate::geom::{Box3, Curve, Curve2, Point3, Surface, Vector2};
use crate::tol::LINEAR_RESOLUTION;
use crate::topo::{Body, EdgeId, FaceId, FinId};
use crate::work::Meter;
use std::collections::BTreeMap;

/// Whether a seam's ends can move (design 642): a frontier seam (one face
/// outside the region) and a fixed one (every face round its ends stays
/// where it was) are the edge itself, never run on; a running seam (a
/// face round one of its ends deleted, moved or given a new surface) may
/// have to run on past that end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SeamKind {
    Frontier,
    Fixed,
    Running,
    /// A glue's (ryukei 37): fixed, its pcurves certified within its own
    /// tolerance where they can be, so a glued unite's edges are as tight
    /// as a traced union's; else within the slack, as a fixed seam's.
    Glued,
}

/// A curve two faces are known to meet along: an edge's curve over its
/// interval and its tolerance, and its pcurves on the first face's
/// surface and the second's, each with the affine map from the curve's
/// parameter to its own (as [`crate::topo::Pcurve`]).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Seam {
    pub(crate) curve: Curve,
    pub(crate) interval: [f64; 2],
    pub(crate) tolerance: f64,
    pub(crate) pcurves: [(Curve2, [f64; 2]); 2],
    /// Whether its ends can move.
    pub(crate) kind: SeamKind,
    /// Whether the pair is met in a stopped build (plan 19.B, Decision
    /// 1): the section plane then leaves out parts apart from the other
    /// face's box.
    pub(crate) stopped: bool,
    /// Whether it is certified to the tolerance cap (plan 24.D): its
    /// pcurves within no more than [`crate::tol::TOLERANCE_CAP`], not
    /// only [`SEAM_SLACK`] edge tolerances. Set only in the cap's one
    /// retry, for the held seams a refused result names.
    pub(crate) capped: bool,
    /// Whether the faces are tangent all along it (plan 26.A): a pair
    /// whose seams all are, withheld, is not traced whole
    /// (`boolean::table::build_capped`).
    pub(crate) smooth: bool,
}

/// Known seams by pair of one body's faces, each pair and each seam's
/// pcurves in face order.
pub(crate) type Seams = BTreeMap<(FaceId, FaceId), Vec<Seam>>;

/// Faces of the target (operand 0) and of one tool that coincide: the
/// caller's hint that their edges are shared, so the faces either side
/// of them meet along those edges (ryukei 37, design 1739, #1541). A
/// hint only: every seam made from it is certified by [`known_seam`].
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Glue {
    /// The tool's operand index (1 for the first tool).
    pub(crate) tool: usize,
    pub(crate) target_faces: Vec<FaceId>,
    pub(crate) tool_faces: Vec<FaceId>,
}

/// Seams between faces of different operands, keyed by `((op, face),
/// (op, face))`, the lesser first.
pub(crate) type Glued = BTreeMap<((usize, FaceId), (usize, FaceId)), Vec<Seam>>;

/// The seams `glue` names: each boundary edge of the target's glued
/// faces paired with one of the tool's lying along it end to end
/// ([`edges_together`]), the faces across both from the glued ones
/// keeping a seam along it where they are tangent there (`along_rims`'
/// rule). Its pcurves are both faces' own, the tool's carried onto the
/// target edge's parameter where both edges lie on one line or circle,
/// else fitted. Edges with no partner (a crown arc the cap's two half
/// faces split) make none: their faces are traced as ever.
pub(crate) fn glued_seams(ops: &[Body], glue: &[Glue], m: &Meter) -> Result<Glued, Failure> {
    let mut out = Glued::new();
    for g in glue {
        let (Some(ta), Some(tb)) = (ops.first(), ops.get(g.tool)) else {
            continue;
        };
        let boundary = |b: &Body, faces: &[FaceId]| -> Vec<EdgeId> {
            let mut e: Vec<EdgeId> = faces.iter().flat_map(|&f| edges((b, f))).collect();
            e.sort_unstable();
            e.dedup();
            e
        };
        let (eas, ebs) = (boundary(ta, &g.target_faces), boundary(tb, &g.tool_faces));
        let stop = || m.poll().is_err();
        for &ea in &eas {
            for &eb in &ebs {
                m.charge(1)?;
                // One line or circle over one stretch needs no reach
                // search (its pcurves are certified after); anything
                // else, `along_rims`' pairing.
                if !same_stretch((ta, ea), (tb, eb))
                    && edges_together((ta, ea), (tb, eb), &stop).is_none()
                {
                    continue;
                }
                let across = |b: &Body, e: EdgeId, glued: &[FaceId]| {
                    b.edge_fins(e).find_map(|fin| {
                        let face = b.loops[b.fins[fin].loop_].face;
                        (!glued.contains(&face)).then_some((fin, face))
                    })
                };
                let (Some((fa_fin, fa)), Some((fb_fin, fb))) = (
                    across(ta, ea, &g.target_faces),
                    across(tb, eb, &g.tool_faces),
                ) else {
                    continue;
                };
                if let Some(seam) = glued_seam((ta, ea, fa_fin, fa), (tb, eb, fb_fin, fb), m) {
                    let key = ((0, fa), (g.tool, fb));
                    out.entry(key).or_default().push(seam);
                }
            }
        }
    }
    Ok(out)
}

/// The seam along `ea` between `fa` and `fb`, where they are tangent at
/// its middle; `None` where they aren't, or a pcurve is missing.
fn glued_seam(
    (ta, ea, fa_fin, fa): (&Body, EdgeId, FinId, FaceId),
    (tb, eb, fb_fin, fb): (&Body, EdgeId, FinId, FaceId),
    m: &Meter,
) -> Option<Seam> {
    let (sa, sb) = (surface_of((ta, fa)).ok()?, surface_of((tb, fb)).ok()?);
    // Planes in one plane are coincident faces, which the table meets as
    // such (`coincide::planes_within`), never as a seam.
    if matches!((sa, sb), (Surface::Plane(_), Surface::Plane(_))) {
        return None;
    }
    let (x, y) = (&ta.edges[ea], &tb.edges[eb]);
    let (ca, cb) = (&ta.curves[x.curve], &tb.curves[y.curve]);
    let p = ca.point(0.5 * (x.interval[0] + x.interval[1]));
    let normal = |s: &Surface| {
        let (u, v) = s.project(p).param;
        s.normal(u, v)
    };
    let (na, nb) = (normal(sa)?, normal(sb)?);
    if na.get().cross(nb.get()).length() > NEARLY_TANGENT {
        return None;
    }
    let pcurve = |b: &Body, fin: FinId| {
        b.fins[fin]
            .pcurve
            .map(|pc| (b.curves2[pc.curve].clone(), pc.map))
    };
    let pa = pcurve(ta, fa_fin)?;
    // The edges' own tolerances, not the reach they were paired within:
    // `branch` certifies both pcurves against their surfaces after.
    let mut tolerance = x.tolerance.get().max(y.tolerance.get());
    let pb = match (pcurve(tb, fb_fin), reparam(ca, cb, x.interval, y.interval)) {
        (Some((c2, [m0, m1])), Some((c, s))) => (c2, [m0 + m1 * c, m1 * s]),
        _ => {
            let (n, bound) = fit_pcurve(sb, ca, x.interval, m).ok()?;
            tolerance = tolerance.max(bound);
            (Curve2::Nurbs2(std::sync::Arc::new(n)), [0.0, 1.0])
        }
    };
    Some(Seam {
        curve: ca.clone(),
        interval: x.interval,
        tolerance,
        pcurves: [pa, pb],
        kind: SeamKind::Glued,
        stopped: false,
        capped: false,
        smooth: true,
    })
}

/// Whether two edges lie on one line or one circle ([`reparam`]) over
/// one stretch: `a`'s ends carried onto `b`'s parameter land on `b`'s
/// ends, within the touch reach of their tolerances. A float filter:
/// the seam's pcurves are certified after.
fn same_stretch((ba, ea): (&Body, EdgeId), (bb, eb): (&Body, EdgeId)) -> bool {
    let (x, y) = (&ba.edges[ea], &bb.edges[eb]);
    let (ca, cb) = (&ba.curves[x.curve], &bb.curves[y.curve]);
    let Some((c, s)) = reparam(ca, cb, x.interval, y.interval) else {
        return false;
    };
    let reach = crate::tol::touch_reach(x.tolerance.get().max(y.tolerance.get()));
    let ends = x.interval.map(|t| cb.point(c + s * t));
    let want = [y.interval[0], y.interval[1]].map(|t| cb.point(t));
    let near = |p: Point3, q: Point3| p.distance(q) <= reach;
    (near(ends[0], want[0]) && near(ends[1], want[1]))
        || (near(ends[0], want[1]) && near(ends[1], want[0]))
}

/// The affine map `t_b = c + s t_a` from `a`'s parameter to `b`'s where
/// both are one line or one circle (`s = ±1`), chosen so `a`'s
/// interval's middle maps into `b`'s interval; `None` for anything else.
/// Floats propose it: the seam's pcurves are certified after.
fn reparam(a: &Curve, b: &Curve, ia: [f64; 2], ib: [f64; 2]) -> Option<(f64, f64)> {
    const PARALLEL: f64 = 1.0 - 1e-12;
    match (a, b) {
        (Curve::Line(la), Curve::Line(lb)) => {
            let s = la.dir().get().dot(lb.dir().get());
            if s.abs() < PARALLEL {
                return None;
            }
            if b.project(la.origin()).distance > LINEAR_RESOLUTION {
                return None;
            }
            let s = s.signum();
            Some((b.project(la.origin()).param, s))
        }
        (Curve::Circle(ka), Curve::Circle(kb)) => {
            let (fa, fb) = (ka.frame(), kb.frame());
            if (ka.radius() - kb.radius()).abs() > LINEAR_RESOLUTION
                || fa.origin().distance(fb.origin()) > LINEAR_RESOLUTION
            {
                return None;
            }
            let s = fa.z().get().dot(fb.z().get());
            if s.abs() < PARALLEL {
                return None;
            }
            let s = s.signum();
            let mut c = b.project(a.point(0.0)).param;
            // Whole turns, so the middle lands in `b`'s interval.
            let (mid_a, lo, hi) = (0.5 * (ia[0] + ia[1]), ib[0].min(ib[1]), ib[0].max(ib[1]));
            let turn = core::f64::consts::TAU;
            let mid_b = 0.5 * (lo + hi);
            c += turn * ((mid_b - (c + s * mid_a)) / turn).round();
            Some((c, s))
        }
        _ => None,
    }
}

/// The touch rule's reach, in tolerances (`check::intersect`'s `TOUCH`).
const TOUCH: f64 = 100.0;

/// How far a seam run on past its edge may stray from either surface, in
/// the edge's tolerances, for the rule to hold.
const SEAM_SLACK: f64 = 10.0;

/// What a seam's pcurves must be certified within: [`SEAM_SLACK`] times
/// its tolerance `tolerance`, and for a seam certified to the cap no more
/// than [`crate::tol::TOLERANCE_CAP`] (plan 24.D). A seam whose slack is
/// within the cap is certified as it always was.
fn seam_target(s: &Seam, tolerance: f64) -> f64 {
    let slack = SEAM_SLACK * tolerance;
    if s.capped {
        slack.min(crate::tol::TOLERANCE_CAP)
    } else {
        slack
    }
}

/// The part limits each face's search apart is tried under, the other's
/// between: the check's `apart_beside` ladder.
const LADDER: [usize; 3] = [1 << 9, 1 << 12, super::beside::CELLS];

/// The strip round a seam neither certificate looks inside:
/// `sqrt(2 × size × reach)`, the reach [`TOUCH`] tolerances. The
/// re-trim's stops leave half of it past a seam (design 642).
pub(crate) fn seam_strip(size: f64, tolerance: f64) -> f64 {
    crate::math::sqrt(2.0 * size * TOUCH * tolerance)
}

/// The second certificate (design 642): the seams lie on one planar
/// curve ([`section_plane`]), and each face is certified on its own side
/// of that plane outside the strip, on opposite sides
/// ([`opposite_sides`]), under the same ladder of part limits. A face
/// carried past the seam crosses the plane, so this holds only for faces
/// that end at it (an outside face, or a working face stopped there).
/// With `near` (a stopped pair, plan 19.B), each face's parts apart from
/// the other face's box are left out: `near[0]` for `a`'s, `near[1]` for
/// `b`'s.
#[allow(clippy::too_many_arguments)]
fn section_apart(
    a: (&Body, FaceId),
    b: (&Body, FaceId),
    surfaces: [&Surface; 2],
    seams: &[Seam],
    rails: [&[(&Curve2, [f64; 2])]; 2],
    strip: f64,
    near: Option<[Vec<Box3>; 2]>,
    m: &Meter,
) -> bool {
    let Some((first, rest)) = seams.split_first() else {
        return false;
    };
    if rest.iter().any(|s| s.curve != first.curve) {
        return false;
    }
    let Some(plane) = section_plane(
        &first.curve,
        first.interval,
        first.tolerance,
        surfaces[0],
        surfaces[1],
    ) else {
        return false;
    };
    LADDER.into_iter().any(|cells| {
        let side = |f: (&Body, FaceId), r: &[(&Curve2, [f64; 2])], n: Option<&[Box3]>| match n {
            Some(n) => face_beside_rails_near(f.0, f.1, &plane, n, r, strip, cells, m).ok(),
            None => face_beside_rails(f.0, f.1, &plane, r, strip, cells, m).ok(),
        };
        let (na, nb) = match &near {
            Some([x, y]) => (Some(&x[..]), Some(&y[..])),
            None => (None, None),
        };
        match (side(a, rails[0], na), side(b, rails[1], nb)) {
            (Some(x), Some(y)) => opposite_sides(x, y),
            _ => false,
        }
    })
}

/// [`known_seam_by`], reading the faces' loops for every point placed.
#[cfg(test)]
pub(crate) fn known_seam(
    a: (&Body, FaceId),
    b: (&Body, FaceId),
    seams: &[Seam],
    m: &Meter,
) -> Result<FaceMeet, Failure> {
    known_seam_by(a, b, seams, &super::face::by_loops([a, b]), m)
}

/// How face `a.1` of body `a.0` and face `b.1` of body `b.0` meet, given
/// curves their surfaces are known to share (`seams`, each with its
/// pcurves on `a`'s surface first): met along those curves where one face
/// is certified to keep off the other's surface beside them, or each lies
/// on its own side of their plane ([`section_apart`]), charging
/// `m`. Points are placed
/// by `place`. Fails with `Uncertain` where it can't be.
pub(crate) fn known_seam_by(
    a: (&Body, FaceId),
    b: (&Body, FaceId),
    seams: &[Seam],
    place: super::Placer,
    m: &Meter,
) -> Result<FaceMeet, Failure> {
    m.charge(1)?;
    if seams.is_empty() {
        return Err(Failure::Uncertain);
    }
    let (sa, sb) = (surface_of(a)?, surface_of(b)?);
    let slack = max_tolerance(a).max(max_tolerance(b));
    let (ba, bb) = (face_box(a.0, a.1), face_box(b.0, b.1));
    let Some(region) = overlap(&ba, &bb, slack) else {
        return Ok(FaceMeet::apart());
    };
    let mut branches = Vec::with_capacity(seams.len());
    for s in seams {
        branches.push(branch(s, [sa, sb], &region, m).ok_or(Failure::Uncertain)?);
    }
    let tolerance = branches.iter().map(|br| br.tolerance).fold(slack, f64::max);
    let size = {
        let bx = ba.union(&bb);
        (bx.max() - bx.min()).length()
    };
    let strip = seam_strip(size, tolerance);
    let rails = |k: usize| -> Vec<(&Curve2, [f64; 2])> {
        branches
            .iter()
            .map(|br| {
                let (c2, map) = &br.pcurves[k];
                let [s0, s1] = br.range.map(|t| map[0] + map[1] * t);
                (c2, [s0.min(s1), s0.max(s1)])
            })
            .collect()
    };
    let (ra, rb) = (rails(0), rails(1));
    // A stopped pair's parts apart from the other face's box have no
    // say in the section plane (plan 19.B, Decision 1): its certified
    // boxes over a grid of its parameters, which a stop's rim past a
    // part-rim seam lies outside where `face_box` holds it.
    // Each face's box the tighter certified one where it has one.
    let near = seams.iter().any(|s| s.stopped).then(|| {
        let boxes = |f: (&Body, FaceId), loose: &Box3| -> Vec<Box3> {
            face_boxes(f.0, f.1, m)
                .unwrap_or_else(|| vec![*loose])
                .iter()
                .map(|x| x.grow(slack))
                .collect()
        };
        [boxes(b, &bb), boxes(a, &ba)]
    });
    let keeps_off = |f: (&Body, FaceId), other: &Surface, r: &[(&Curve2, [f64; 2])], cells| {
        face_beside_rails(f.0, f.1, other, r, strip, cells, m).is_ok()
    };
    // Keep-off first, each face's search under a growing part limit, the
    // other's between (the face that keeps off usually does in a few
    // parts); then the section plane.
    let apart = LADDER
        .into_iter()
        .any(|cells| keeps_off(a, sb, &ra, cells) || keeps_off(b, sa, &rb, cells))
        || section_apart(a, b, [sa, sb], seams, [&ra, &rb], strip, near, m);
    if !apart {
        return Err(Failure::Uncertain);
    }
    placed([a, b], [sa, sb], branches, Vec::new(), slack, place, m)
}

/// The seam as a tangent branch run on over `region` (see [`run_on`]),
/// its tolerance the edge's or what its pcurves are certified within,
/// whichever is more. `None` where a pcurve isn't certified within
/// [`SEAM_SLACK`] edge tolerances. A seam certified to the cap is
/// withheld past it ([`seam_target`]).
fn branch(s: &Seam, surfaces: [&Surface; 2], region: &Box3, m: &Meter) -> Option<Branch> {
    let range = run_on(s, region);
    let mut tolerance = s.tolerance.max(LINEAR_RESOLUTION);
    let target = seam_target(s, tolerance);
    let mut pcurves = s.pcurves.clone();
    for (k, surface) in surfaces.into_iter().enumerate() {
        let (c2, map) = &s.pcurves[k];
        let tight = (s.kind == SeamKind::Glued)
            .then(|| pcurve_certified(surface, &s.curve, range, c2, *map, tolerance, m))
            .flatten()
            .filter(|&b| b <= tolerance);
        let certified =
            tight.or_else(|| pcurve_certified(surface, &s.curve, range, c2, *map, target, m));
        let bound = match certified {
            Some(bound) => bound,
            // A conic or a rational pcurve isn't certified as it is (CTC
            // 02's closed ellipse, FTC 07's partly smooth one; plan 19.A,
            // census II): one fitted to the curve on the surface is.
            // Fitted to the edge's own tolerance, not the slack: the fit
            // reports at least what it is asked for, so asked for the
            // slack, the seam would take ten times its tolerance, and a
            // delete's next re-trim ten times that.
            None => {
                let own = s.tolerance.max(LINEAR_RESOLUTION);
                let (c, bound) = refit(surface, s, k, range, own, m)?;
                pcurves[k] = c;
                bound
            }
        };
        if bound > target {
            return None;
        }
        tolerance = tolerance.max(bound);
    }
    Some(Branch {
        curve: s.curve.clone(),
        range,
        tangent: true,
        tolerance,
        pcurves,
        unsampled: false,
    })
}

/// How many samples [`refit`] may take: a seam's curve on a surface that
/// holds it settles in far fewer.
const REFIT_SAMPLES: usize = 1 << 12;

/// The seam's `k`th pcurve fitted to its curve over `range` on `surface`
/// ([`fit_pcurve_within`], split until certified within `target`, failing
/// past ten times that), by the curve's own
/// parameter, and moved by whole periods so its middle lies where the
/// seam's own pcurve's does (its working face's parameter box): with the
/// fit's bound. `None` where the fit fails or the move can't be made.
fn refit(
    surface: &Surface,
    s: &Seam,
    k: usize,
    range: [f64; 2],
    target: f64,
    m: &Meter,
) -> Option<((Curve2, [f64; 2]), f64)> {
    let (n, bound) = fit_pcurve_within(surface, &s.curve, range, target, REFIT_SAMPLES, m).ok()?;
    let mid = 0.5 * (range[0] + range[1]);
    let (c2, map) = &s.pcurves[k];
    let want = c2.point(map[0] + map[1] * mid);
    let fitted = Curve2::Nurbs2(std::sync::Arc::new(n));
    let got = fitted.point(mid);
    let (pu, pv) = surface.periods();
    let shift = |p: Option<f64>, d: f64| p.map_or(0.0, |p| (d / p).round() * p);
    let d = Vector2::new(shift(pu, want.x - got.x), shift(pv, want.y - got.y));
    Some(((shifted(&fitted, d)?, [0.0, 1.0]), bound))
}

/// The seam's curve run on past its interval, for a running seam whose
/// pcurves are both lines in the parameter plane (unbounded, so their
/// affine maps hold):
/// a line over the stretch of it inside `region`, a circle or an ellipse
/// over a whole period from the interval's start. Anything else, or a
/// line missing the region, keeps the interval.
fn run_on(s: &Seam, region: &Box3) -> [f64; 2] {
    // A seam whose ends can't move is the edge itself (design 642).
    if s.kind != SeamKind::Running || !s.pcurves.iter().all(|(c, _)| matches!(c, Curve2::Line2(_)))
    {
        return s.interval;
    }
    match &s.curve {
        Curve::Line(l) => {
            let (o, d) = (l.origin(), l.dir().get());
            let (lo, hi) = (region.min(), region.max());
            let mut t = [f64::NEG_INFINITY, f64::INFINITY];
            for (p, q, a, b) in [
                (o.x, d.x, lo.x, hi.x),
                (o.y, d.y, lo.y, hi.y),
                (o.z, d.z, lo.z, hi.z),
            ] {
                // A direction square to this axis: the slab doesn't bound
                // the line's parameter.
                if q == 0.0 {
                    continue;
                }
                let (t0, t1) = ((a - p) / q, (b - p) / q);
                t = [t[0].max(t0.min(t1)), t[1].min(t0.max(t1))];
            }
            if !(t[0].is_finite() && t[1].is_finite()) || t[0] >= t[1] {
                return s.interval;
            }
            [t[0].min(s.interval[0]), t[1].max(s.interval[1])]
        }
        c => match c.period() {
            Some(p) => [s.interval[0], s.interval[0] + p],
            None => s.interval,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::{
        Circle, Cylinder, Frame, Line, Line2, Plane, Point2, Point3, Torus, UnitVector3, Vector2,
        Vector3,
    };
    use crate::name::OpKey;
    use crate::work::Meter;
    use core::f64::consts::PI;

    const MM: f64 = 1e-3;
    const K: OpKey = OpKey(0x18c4);

    fn sheet(s: &Surface, rect: [[f64; 2]; 2]) -> Body {
        crate::sheet::from_surface(K, s, rect).unwrap().0
    }

    fn only(b: &Body) -> FaceId {
        b.faces().next().unwrap()
    }

    fn line2(o: (f64, f64), d: (f64, f64)) -> Curve2 {
        Curve2::Line2(Line2::new(Point2::new(o.0, o.1), Vector2::new(d.0, d.1)).unwrap())
    }

    /// A plane through z = -r - `drop`, turned `tilt` about the x axis,
    /// as a sheet x, y ∈ [-2, 2] × [-1, 1] mm; a cylinder of radius r =
    /// 1 mm about the x axis as a sheet over the bottom of its tube, u ∈
    /// [π - 1, π + 1], x ∈ [-3, 3] mm; and the seam y = 0, z = -r over x
    /// ∈ [-0.5, 0.5] mm, with its pcurves (u = x on the plane; u = π, v =
    /// x on the cylinder), as a re-trim would record it.
    fn plane_and_cylinder(tilt: f64, drop: f64) -> (Body, Body, Seam) {
        let r = MM;
        let (s, c) = crate::math::sin_cos(tilt);
        let plane = Surface::Plane(Plane::new(
            Frame::new(
                Point3::new(0.0, 0.0, -r - drop),
                Vector3::new(0.0, -s, c),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        ));
        let axis = Frame::new(
            Point3::ORIGIN,
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
        )
        .unwrap();
        let cyl = Surface::Cylinder(Cylinder::new(axis, r).unwrap());
        let a = sheet(&plane, [[-2.0 * MM, 2.0 * MM], [-MM, MM]]);
        let b = sheet(&cyl, [[PI - 1.0, PI + 1.0], [-3.0 * MM, 3.0 * MM]]);
        let seam = Seam {
            curve: Curve::Line(Line::from_unit(Point3::new(0.0, 0.0, -r), UnitVector3::X).unwrap()),
            interval: [-0.5 * MM, 0.5 * MM],
            tolerance: LINEAR_RESOLUTION,
            pcurves: [
                (line2((0.0, 0.0), (1.0, 0.0)), [0.0, 1.0]),
                (line2((PI, 0.0), (0.0, 1.0)), [0.0, 1.0]),
            ],
            kind: SeamKind::Running,
            stopped: false,
            capped: false,
            smooth: false,
        };
        (a, b, seam)
    }

    #[test]
    fn a_cap_on_a_bent_sweep_gives_one_seam_per_tangent_pair() {
        for flat in [false, true] {
            let (sweep, cap, glue) = crate::sheet_metal::glue_fixture(flat);
            assert_eq!(glue.target_faces.len(), 1, "{flat}: the sweep's end face");
            assert_eq!(glue.tool_faces.len(), 2, "{flat}: the cap's half faces");
            let ops = [sweep, cap];
            let m = Meter::free(); // unmetered: a test
            let glued = glued_seams(&ops, &[glue], &m).unwrap();
            // Each bend's cylinders against its torus, drawn and offset,
            // left and right: four a bend a side, round (one bend a side)
            // or flat (two: the sheet's and the top's). Never the crown, which no edge pairs,
            // and never two planes, which are coincident faces.
            let bends = glued
                .keys()
                .filter(|&&((_, fa), (_, fb))| {
                    matches!(
                        (surface_of((&ops[0], fa)), surface_of((&ops[1], fb))),
                        (Ok(Surface::Cylinder(_)), Ok(Surface::Torus(_)))
                    )
                })
                .count();
            assert_eq!(bends, if flat { 8 } else { 4 }, "{flat}: {glued:?}");
            for (&((oa, fa), (ob, fb)), seams) in &glued {
                assert_eq!((oa, ob), (0, 1));
                let (sa, sb) = (
                    surface_of((&ops[0], fa)).unwrap(),
                    surface_of((&ops[1], fb)).unwrap(),
                );
                assert!(!matches!(sa, Surface::Plane(_)) || !matches!(sb, Surface::Plane(_)));
                for s in seams {
                    let region = face_box(&ops[0], fa).union(&face_box(&ops[1], fb));
                    let br = branch(s, [sa, sb], &region, &m).expect("certified");
                    assert!(br.tolerance <= 1e-8 * 1.0001, "{flat}: {}", br.tolerance);
                }
            }
        }
    }

    #[test]
    fn circles_reparameterize_either_way_round() {
        let f = |z: f64, x: Vector3| {
            Frame::new(Point3::new(1.0, 2.0, 3.0), Vector3::new(0.0, 0.0, z), x).unwrap()
        };
        let a = Curve::Circle(Circle::new(f(1.0, Vector3::new(1.0, 0.0, 0.0)), 0.5).unwrap());
        let b = Curve::Circle(Circle::new(f(-1.0, Vector3::new(0.0, 1.0, 0.0)), 0.5).unwrap());
        // `b`'s interval the arc's image a turn on, as an edge's may be.
        let ia = [0.2, 1.2];
        let at = |t: f64| b.project(a.point(t)).param + core::f64::consts::TAU;
        let ib = [at(1.2), at(0.2)];
        let (c, s) = reparam(&a, &b, ia, ib).unwrap();
        assert_eq!(s, -1.0);
        for t in [0.2, 0.7, 1.2] {
            let tb = c + s * t;
            assert!(a.point(t).distance(b.point(tb)) <= 1e-12, "{t}");
        }
        let mid = c + s * 0.7;
        assert!((ib[0]..=ib[1]).contains(&mid), "{mid}");
    }

    #[test]
    fn a_glue_of_faces_that_dont_meet_gives_nothing() {
        let block = |x: f64| {
            let at = crate::geom::Rigid::translation(Vector3::new(x, 0.0, 0.0));
            crate::primitive::block(OpKey(1), MM, MM, MM, &at)
                .unwrap()
                .0
        };
        let ops = [block(0.0), block(3.0 * MM)];
        let faces = |b: &Body| b.faces().collect::<Vec<_>>();
        let glue = Glue {
            tool: 1,
            target_faces: faces(&ops[0]),
            tool_faces: faces(&ops[1]),
        };
        let m = Meter::free(); // unmetered: a test
        assert!(glued_seams(&ops, &[glue], &m).unwrap().is_empty());
    }

    #[test]
    fn a_tangent_seam_is_met_along_its_line_to_the_faces_ends() {
        let (a, b, seam) = plane_and_cylinder(0.0, 0.0);
        let m = Meter::free(); // unmetered: a test
        let meet = known_seam((&a, only(&a)), (&b, only(&b)), &[seam], &m).unwrap();
        let FaceMeet::Meet {
            stretches,
            contacts,
            ..
        } = meet
        else {
            panic!("not coincident")
        };
        assert!(contacts.is_empty(), "{contacts:?}");
        assert_eq!(stretches.len(), 1, "{stretches:?}");
        let s = &stretches[0];
        assert!(s.tangent);
        // Run on to where the plane's face ends, x = ±2 mm.
        let [p0, p1] = s.range.map(|t| s.curve.point(t));
        assert!((p0.x.min(p1.x) + 2.0 * MM).abs() <= 1e-9, "{p0:?}");
        assert!((p0.x.max(p1.x) - 2.0 * MM).abs() <= 1e-9, "{p1:?}");
        // Against sampling: on both surfaces within its tolerance.
        for i in 0..=8 {
            let t = s.range[0] + (s.range[1] - s.range[0]) * f64::from(i) / 8.0;
            let p = s.curve.point(t);
            assert!((p.z + MM).abs() <= s.tolerance + 1e-15, "{p:?}");
            let rho = crate::math::sqrt(p.y * p.y + p.z * p.z);
            assert!((rho - MM).abs() <= s.tolerance + 1e-15, "{p:?}");
        }
        // And the faces meet nowhere else: the plane's points off the
        // line lie outside the tube.
        for i in 1..=10 {
            let y = 0.1 * MM * f64::from(i);
            let rho = crate::math::sqrt(y * y + MM * MM);
            assert!(rho > MM);
        }
    }

    #[test]
    fn a_seam_crossing_at_an_angle_is_withheld() {
        // Turned 0.3 rad about the line, the plane crosses the cylinder
        // along it and along a second line: no face keeps off the other.
        let (a, b, seam) = plane_and_cylinder(0.3, 0.0);
        let m = Meter::free(); // unmetered: a test
        assert!(known_seam((&a, only(&a)), (&b, only(&b)), &[seam], &m).is_err());
    }

    /// Plan 24.D: a seam certified to the cap asks its pcurves for no
    /// more than `TOLERANCE_CAP`. Its edge's tolerance is 5e-5 (slack
    /// 5e-4), and the plane lies 0.2 mm under the seam: certified within
    /// the slack, past the cap; certified to the cap, withheld.
    #[test]
    fn a_seam_certified_to_the_cap_is_within_it_or_withheld() {
        use crate::tol::TOLERANCE_CAP;
        let (a, b, mut seam) = plane_and_cylinder(0.0, 2e-4);
        seam.tolerance = 5e-5;
        let (sa, sb) = (
            surface_of((&a, only(&a))).unwrap(),
            surface_of((&b, only(&b))).unwrap(),
        );
        let region = face_box(&a, only(&a)).union(&face_box(&b, only(&b)));
        let m = Meter::free(); // unmetered: a test
        let loose = branch(&seam, [sa, sb], &region, &m).expect("within the slack");
        assert!(loose.tolerance > TOLERANCE_CAP, "{}", loose.tolerance);
        assert!(loose.tolerance <= SEAM_SLACK * 5e-5, "{}", loose.tolerance);
        seam.capped = true;
        assert!(branch(&seam, [sa, sb], &region, &m).is_none());
    }

    /// Plan 24.D: a seam whose slack is within the cap is certified as
    /// it always was, capped or not, bit for bit.
    #[test]
    fn a_seam_within_the_cap_is_certified_as_before() {
        let (a, b, mut seam) = plane_and_cylinder(0.0, 0.0);
        let (sa, sb) = (
            surface_of((&a, only(&a))).unwrap(),
            surface_of((&b, only(&b))).unwrap(),
        );
        let region = face_box(&a, only(&a)).union(&face_box(&b, only(&b)));
        let m = Meter::free(); // unmetered: a test
        let before = branch(&seam, [sa, sb], &region, &m).unwrap();
        seam.capped = true;
        assert_eq!(branch(&seam, [sa, sb], &region, &m).unwrap(), before);
        assert_eq!(
            seam_target(&seam, 1e-6).to_bits(),
            (SEAM_SLACK * 1e-6).to_bits()
        );
        assert_eq!(seam_target(&seam, 6.9e-5), crate::tol::TOLERANCE_CAP);
        seam.capped = false;
        assert_eq!(seam_target(&seam, 6.9e-5), SEAM_SLACK * 6.9e-5);
    }

    #[test]
    fn a_seam_off_a_surface_is_withheld() {
        // 10 µm up into the tube, the plane crosses the cylinder but
        // doesn't hold the seam: its pcurve is not certified within ten
        // tolerances. (10 µm under the tube, the faces' boxes would share
        // nothing and the faces would be apart.)
        let (a, b, seam) = plane_and_cylinder(0.0, -1e-5);
        let m = Meter::free(); // unmetered: a test
        assert!(known_seam((&a, only(&a)), (&b, only(&b)), &[seam], &m).is_err());
    }

    /// The meeting's bits, pinned in the crate (design 551's
    /// `known_seams` golden; `known_seam` isn't public, Decision 5): the
    /// plane and cylinder's stretches, their ranges, tolerances and
    /// places, FNV-1a over their bits. Unit tests run on every CI
    /// platform. After a deliberate change, set the constant to the value
    /// the failure prints, and review why it moved.
    #[test]
    fn known_seams_hash() {
        const KNOWN_SEAMS_HASH: u64 = 0x7c00_c46b_b666_9f22;
        let (a, b, seam) = plane_and_cylinder(0.0, 0.0);
        let m = Meter::free(); // unmetered: a test
        let FaceMeet::Meet {
            stretches,
            contacts,
            ..
        } = known_seam((&a, only(&a)), (&b, only(&b)), &[seam], &m).unwrap()
        else {
            panic!("not coincident")
        };
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let mut eat = |x: u64| {
            for byte in x.to_le_bytes() {
                h ^= u64::from(byte);
                h = h.wrapping_mul(0x0100_0000_01b3);
            }
        };
        eat(stretches.len() as u64);
        eat(contacts.len() as u64);
        for s in &stretches {
            eat(s.range[0].to_bits());
            eat(s.range[1].to_bits());
            eat(s.tolerance.to_bits());
            for p in &s.places {
                eat(u64::from(matches!(p, crate::intersect::Place::Inside)));
            }
        }
        assert_eq!(h, KNOWN_SEAMS_HASH, "known_seams hash: {h:#018x}");
    }

    /// FTC 07's kind (#652): a pipe-like round's straight run, a cylinder
    /// of radius 2 mm along y through (10, 0, 0) mm, carried past the
    /// circle where it meets its corner torus (major 10 mm, minor 2 mm,
    /// about z), which is carried back past it. Past the seam the
    /// cylinder enters the tube on the bend's inner side and leaves it on
    /// the outer, so the two cross along curves leaving the circle and
    /// neither keeps off the other: withheld (Decision 4).
    #[test]
    fn a_cylinder_carried_past_its_torus_seam_is_withheld() {
        let (big, small) = (10.0 * MM, 2.0 * MM);
        let torus = Surface::Torus(Torus::new(Frame::WORLD, big, small).unwrap());
        let cyl = Surface::Cylinder(
            Cylinder::new(
                Frame::new(
                    Point3::new(big, 0.0, 0.0),
                    Vector3::new(0.0, 1.0, 0.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .unwrap(),
                small,
            )
            .unwrap(),
        );
        let (td, cd) = (torus.domain(), cyl.domain());
        assert_eq!(cd[0], [0.0, 2.0 * PI], "the pcurve below assumes it");
        let a = sheet(&torus, [[-0.5, 0.5], td[1]]);
        let b = sheet(&cyl, [cd[0], [-6.0 * MM, 6.0 * MM]]);
        // The tube's circle at u = 0, on the torus's v: from +x towards +z.
        let circle = Circle::new(
            Frame::new(
                Point3::new(big, 0.0, 0.0),
                Vector3::new(0.0, -1.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
            small,
        )
        .unwrap();
        let seam = Seam {
            curve: Curve::Circle(circle),
            interval: [0.0, PI / 2.0],
            tolerance: LINEAR_RESOLUTION,
            pcurves: [
                (line2((0.0, 0.0), (0.0, 1.0)), [0.0, 1.0]),
                // On the cylinder, u = 2π - t.
                (line2((2.0 * PI, 0.0), (-1.0, 0.0)), [0.0, 1.0]),
            ],
            kind: SeamKind::Running,
            stopped: false,
            capped: false,
            smooth: false,
        };
        // Against sampling: 1 mm past the seam, the cylinder's outer
        // point lies outside the tube and its inner point inside.
        let off_tube = |p: Point3| {
            let rho = crate::math::sqrt(p.x * p.x + p.y * p.y);
            crate::math::sqrt((rho - big) * (rho - big) + p.z * p.z) - small
        };
        assert!(off_tube(Point3::new(big + small, MM, 0.0)) > 0.0);
        assert!(off_tube(Point3::new(big - small, MM, 0.0)) < 0.0);
        let m = Meter::free(); // unmetered: a test
        assert!(known_seam((&a, only(&a)), (&b, only(&b)), &[seam], &m).is_err());
    }

    #[test]
    fn a_seam_whose_ends_cant_move_is_met_along_its_edge_only() {
        // Design 642: a frontier or fixed seam is the edge itself, never
        // run on, whatever its pcurves; a running one with line pcurves
        // runs on over the region.
        let (a, b, mut seam) = plane_and_cylinder(0.0, 0.0);
        let region = Box3::new(
            Point3::new(-2.0 * MM, -MM, -2.0 * MM),
            Point3::new(2.0 * MM, MM, 0.0),
        );
        let ran = run_on(&seam, &region).map(|t| seam.curve.point(t).x);
        assert!((ran[0] + 2.0 * MM).abs() <= 1e-12 && (ran[1] - 2.0 * MM).abs() <= 1e-12);
        for kind in [SeamKind::Frontier, SeamKind::Fixed] {
            seam.kind = kind;
            assert_eq!(run_on(&seam, &region), seam.interval, "{kind:?}");
        }
        // These faces touch along the whole line, past the edge's ends,
        // so met along the edge alone neither keeps off the other there:
        // a frontier seam's faces end at it, and these don't.
        seam.kind = SeamKind::Frontier;
        let m = Meter::free(); // unmetered: a test
        assert!(known_seam((&a, only(&a)), (&b, only(&b)), &[seam], &m).is_err());
    }

    /// The pair of `a_cylinder_carried_past_its_torus_seam_is_withheld`
    /// with each face ending at the seam: the torus over u ∈ [0, 0.5]
    /// (y ≥ 0), the cylinder stopped just past it, over v ∈ [-6, 0.05] mm,
    /// the circle a fixed seam. Neither face keeps off the other's surface (the bend
    /// crosses the run's cylinder, the run's inner side the torus's tube
    /// past u = 0), but each lies on its own side of the circle's plane,
    /// y = 0: met along the circle by the section plane (design 642).
    #[test]
    fn a_cylinder_and_a_torus_ending_at_their_seam_are_met_across_its_plane() {
        let (big, small) = (10.0 * MM, 2.0 * MM);
        let torus = Surface::Torus(Torus::new(Frame::WORLD, big, small).unwrap());
        let cyl = Surface::Cylinder(
            Cylinder::new(
                Frame::new(
                    Point3::new(big, 0.0, 0.0),
                    Vector3::new(0.0, 1.0, 0.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .unwrap(),
                small,
            )
            .unwrap(),
        );
        let (td, cd) = (torus.domain(), cyl.domain());
        let a = sheet(&torus, [[0.0, 0.5], td[1]]);
        // Stopped as the re-trim stops a run: under half a strip past the
        // seam (the strip here is about 0.16 mm), so the circle lies
        // inside the run, and on the torus's edge.
        let b = sheet(&cyl, [cd[0], [-6.0 * MM, 0.05 * MM]]);
        let circle = Circle::new(
            Frame::new(
                Point3::new(big, 0.0, 0.0),
                Vector3::new(0.0, -1.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
            small,
        )
        .unwrap();
        let seam = Seam {
            curve: Curve::Circle(circle),
            interval: [0.0, 2.0 * PI],
            tolerance: LINEAR_RESOLUTION,
            pcurves: [
                (line2((0.0, 0.0), (0.0, 1.0)), [0.0, 1.0]),
                (line2((2.0 * PI, 0.0), (-1.0, 0.0)), [0.0, 1.0]),
            ],
            kind: SeamKind::Fixed,
            stopped: false,
            capped: false,
            smooth: false,
        };
        // Against sampling: 1 mm before the seam on the run, the inner
        // point lies inside the tube carried on past u = 0, the outer
        // outside, so no keep-off holds for the run either.
        let off_tube = |p: Point3| {
            let rho = crate::math::sqrt(p.x * p.x + p.y * p.y);
            crate::math::sqrt((rho - big) * (rho - big) + p.z * p.z) - small
        };
        assert!(off_tube(Point3::new(big - small, -MM, 0.0)) < 0.0);
        assert!(off_tube(Point3::new(big + small, -MM, 0.0)) > 0.0);
        let m = Meter::free(); // unmetered: a test
        let meet = known_seam((&a, only(&a)), (&b, only(&b)), &[seam], &m).unwrap();
        let FaceMeet::Meet {
            stretches,
            contacts,
            ..
        } = meet
        else {
            panic!("not coincident")
        };
        assert!(!stretches.is_empty(), "{contacts:?}");
        assert!(stretches.iter().all(|s| s.tangent));
    }
}
