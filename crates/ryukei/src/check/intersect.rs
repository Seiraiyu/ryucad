//! The self-intersection check.
//!
//! Every pair of faces whose boxes overlap ([`BoxTree`] over
//! [`face_box`], grown by the faces' tolerances) is intersected
//! ([`face_face`]), in parallel. Faces may meet only along an edge they
//! both use or at a vertex they both have: a stretch where they meet must
//! lie on one shared edge, and a touching point on one shared vertex or
//! edge; by the touch rule, a stretch within 100 tolerances of a shared
//! vertex or of a shared edge along all its length is benign too (two
//! fits of one intersection curve may lie that far apart where the faces
//! meet at a shallow angle). Out of a vertex the faces share, a stretch
//! inside at most one of them (an edge of one lying on the other) is
//! benign for as long as surfaces meeting tangentially stay within that
//! reach, `sqrt(2 × size × reach)`: the tip of a tangent wedge. Anything
//! else is
//! [`Fault::FacesCross`]; faces on one surface
//! whose regions overlap in an area are [`Fault::FacesOverlap`]; a pair
//! that can't be intersected is [`Fault::CannotCheck`].
//!
//! Faces tangent along an edge they share (a fillet and its support, two
//! blends across a section) can't be traced there. They are certified
//! apart outside a strip round their shared edges as wide as that reach
//! allows a tangent wedge, `sqrt(2 × size × reach)` ([`face_beside`]), or
//! reported as [`Fault::CannotCheck`].
//!
//! Faces sharing a vertex but no edge whose trace fails in boxes beside
//! the vertex (a saddle contact there, its branches beside tolerant
//! edges: NIST CTC 02, #264) are covered over those boxes
//! ([`crate::intersect::face_cover`]): every common point is within the
//! touch reach of the vertex, within an edge's tolerance tube there, or
//! certified off one face's surface or region.
//!
//! [`check_overlaps`] is the part of the check that finds
//! [`Fault::FacesOverlap`] alone: only pairs on coincident surfaces are
//! intersected, which is cheap enough to run on every import.
//!
//! Faces on one surface whose boundaries lie on each other's all round
//! (two solids stacked face to face) leave no rim inside either; for
//! both checks a point inside one (the first of a grid over its pcurves'
//! parameter box that the face holds) inside the other is an overlap,
//! since on a closed surface two faces with one boundary may be each
//! other's complement.

use super::Fault;
use crate::geom::{Box3, Surface};
use crate::intersect::Cone;
use crate::intersect::broad::BoxTree;
use crate::intersect::coincide::coincident;
use crate::intersect::{
    BESIDE_CELLS, Ball, CONE_PARTS, FaceMeet, OFF_PARTS, Place, box_off_face, face_beside,
    face_beside_skipping, face_box, face_face_in, face_face_within, face_off_ball, face_within,
    faces_apart, normal_cones, point_in_face, sine_apart, sine_most,
};
use crate::tol::LINEAR_RESOLUTION;
use crate::topo::{Body, EdgeId, FaceId, VertexId};
use crate::work::{Meter, Work};

/// Edges that meet themselves, in edge order, flat faces whose outlines
/// cross themselves, in face order, then faces that cross, overlap or
/// can't be checked, by pair in face order, then faces that enclose no
/// area.
/// For a body that passes [`super::check`]. With none of these, also
/// `NotOutward` for a solid with a curved face wound inside out, which
/// `check` can't decide (#692).
pub fn check_intersections(body: &Body) -> Vec<Fault> {
    match check_intersections_with(body, &Work::unlimited()) {
        Ok(faults) => faults,
        Err(_) => unreachable!("no work, no cancel"),
    }
}

/// [`check_intersections`] under `work`: `Cancelled` or `BudgetExceeded`
/// instead of the faults when it stops.
pub fn check_intersections_with(body: &Body, work: &Work) -> Result<Vec<Fault>, crate::Error> {
    crate::work::run(work, |m| Ok(check_intersections_in(body, m)))
}

/// [`check_intersections`] with a meter.
fn check_intersections_in(body: &Body, m: &Meter) -> Vec<Fault> {
    let mut faults = edges_meeting_themselves(body, m);
    faults.extend(outlines_crossing_themselves(body, m));
    let folded = !faults.is_empty();
    faults.extend(if folded {
        check_pairs_in(body, m, |_, _| true)
    } else {
        check_faces_in(body, m)
    });
    faults.extend(super::no_area::faces(body));
    faults
}

/// [`check_intersections_in`] but for the edges that meet themselves and
/// the faces of no area: for
/// the offsets, which ask whether they made one ([`super::newly_folded`]),
/// and the self-union, which doesn't mend one.
pub(crate) fn check_faces_in(body: &Body, m: &Meter) -> Vec<Fault> {
    let faults = check_pairs_in(body, m, |_, _| true);
    // With no face crossing or overlapping another, a winding number
    // decides a curved solid's orientation (#692).
    if faults.is_empty() {
        return super::geometry::curved_orientation(body);
    }
    faults
}

/// [`check_intersections_in`]'s first fault, but for the faces of no area, for an operation that
/// refuses on the first (a loft, a sweep along a path): the same fault,
/// found without checking the pairs after it. The pairs go in chunks of
/// 4, 8, 16, … in pair order, each chunk in parallel, stopping after the
/// first chunk holding a fault: every pair before it is checked, so the
/// first fault is the one the whole check finds first, and the chunks
/// don't depend on the threads, so neither does the work charged (#934:
/// a loft refused for faces crossing in its first pairs checked a pair
/// far down the list for 12.6 s of its 15.7 s).
pub(crate) fn first_fault_in(body: &Body, m: &Meter) -> Option<Fault> {
    if let Some(fault) = edges_meeting_themselves(body, m).into_iter().next() {
        return Some(fault);
    }
    let pairs = candidate_pairs(body, |_, _| true);
    let faces: Vec<FaceId> = body.faces().collect();
    let (mut at, mut size) = (0, 4);
    while at < pairs.len() {
        let chunk = &pairs[at..(at + size).min(pairs.len())];
        let found = m
            .par_map(chunk, |m, &(i, j)| pair(body, faces[i], faces[j], m))
            .into_iter()
            .flatten()
            .next();
        if found.is_some() {
            return found;
        }
        at += chunk.len();
        size *= 2;
    }
    super::geometry::curved_orientation(body).into_iter().next()
}

/// Edges that meet themselves ([`super::meets_itself`]), in edge order;
/// one that can't be settled is `CannotCheck` of its faces.
fn edges_meeting_themselves(body: &Body, m: &Meter) -> Vec<Fault> {
    let edges: Vec<EdgeId> = body.edges().collect();
    m.par_map(&edges, |_, &e| {
        let x = body.edge(e)?;
        let reach = x.tolerance.get().max(LINEAR_RESOLUTION);
        match super::meets_itself(body.curve(x.curve)?, x.interval, x.start == x.end, reach) {
            Ok(at) => at.map(|at| Fault::EdgeMeetsItself { edge: e, at }),
            Err(super::Unsettled) => {
                let [a, b] = super::edge_faces(body, e)?;
                Some(Fault::CannotCheck { a, b })
            }
        }
    })
    .into_iter()
    .flatten()
    .collect()
}

/// Flat faces whose outlines cross themselves, in face order, each by the
/// first two edges that pass through each other
/// ([`super::outline_passes_through`]): intersecting pairs of faces never
/// compares one face's edges with each other (#2353). Only a crossing is a
/// fault. An outline that comes within its tolerance of itself is sound,
/// and one that can't be told is not reported.
fn outlines_crossing_themselves(body: &Body, m: &Meter) -> Vec<Fault> {
    let flat: Vec<FaceId> = body
        .faces()
        .filter(|&f| matches!(body.surfaces[body.faces[f].surface], Surface::Plane(_)))
        .collect();
    m.par_map(&flat, |m, &f| {
        let edges = super::outline_passes_through(body, f, m)?;
        Some(Fault::OutlineCrossesItself { face: f, edges })
    })
    .into_iter()
    .flatten()
    .collect()
}

/// The pairs of faces whose boxes meet that `wanted` keeps, as indices
/// into the body's faces in order: [`check_pairs_in`]'s order.
fn candidate_pairs(body: &Body, wanted: impl Fn(FaceId, FaceId) -> bool) -> Vec<(usize, usize)> {
    let faces: Vec<FaceId> = body.faces().collect();
    let boxes: Vec<_> = faces
        .iter()
        .enumerate()
        .map(|(i, &f)| (face_box(body, f).grow(slack(body, f)), i))
        .collect();
    BoxTree::new(boxes)
        .self_pairs()
        .into_iter()
        .filter(|&(i, j)| wanted(faces[i], faces[j]))
        .collect()
}

/// [`check_intersections_in`] over only the pairs of faces `wanted`
/// says may meet wrongly (sheet metal's unfold and refold leave out
/// pairs that moved rigidly together).
pub(crate) fn check_pairs_in(
    body: &Body,
    m: &Meter,
    wanted: impl Fn(FaceId, FaceId) -> bool,
) -> Vec<Fault> {
    let faces: Vec<FaceId> = body.faces().collect();
    let pairs = candidate_pairs(body, wanted);
    m.par_map(&pairs, |m, &(i, j)| pair(body, faces[i], faces[j], m))
        .into_iter()
        .flatten()
        .collect()
}

/// Faces on coincident surfaces that overlap in an area, by pair in face
/// order: the [`Fault::FacesOverlap`] faults [`check_intersections`]
/// finds, intersecting no other pair. For a body that passes
/// [`super::check_topology`].
pub fn check_overlaps(body: &Body) -> Vec<Fault> {
    // unmetered: the public function takes no work
    check_overlaps_in(body, &Meter::free())
}

/// [`check_overlaps`] charging `m`, for healing.
pub(crate) fn check_overlaps_in(body: &Body, m: &Meter) -> Vec<Fault> {
    let faces: Vec<FaceId> = body.faces().collect();
    let boxes: Vec<_> = faces
        .iter()
        .enumerate()
        .map(|(i, &f)| (face_box(body, f).grow(slack(body, f)), i))
        .collect();
    let surface = |f: FaceId| &body.surfaces[body.faces[f].surface];
    let pairs: Vec<(usize, usize)> = BoxTree::new(boxes)
        .self_pairs()
        .into_iter()
        .filter(|&(i, j)| coincident(surface(faces[i]), surface(faces[j])).is_some())
        .collect();
    m.par_map(&pairs, |m, &(i, j)| {
        let (a, b) = (faces[i], faces[j]);
        match face_face_in((body, a), (body, b), m) {
            Ok(meet @ FaceMeet::Coincident { .. }) => overlap(body, a, b, &meet),
            _ => None,
        }
    })
    .into_iter()
    .flatten()
    .collect()
}

/// Whether two faces on one surface overlap in an area: a rim inside the
/// other face, or neither has a boundary, or a point inside one lies
/// inside the other.
fn overlap(body: &Body, a: FaceId, b: FaceId, meet: &FaceMeet) -> Option<Fault> {
    fault(a, b, meet).or_else(|| {
        (inside_other(body, a, b) || inside_other(body, b, a))
            .then_some(Fault::FacesOverlap { a, b })
    })
}

/// Points of a grid in each direction over a face's parameter box when
/// looking for a point inside it.
const PROBES: usize = 16;

/// Whether a point inside face `a` (the first of a grid over its
/// pcurves' parameter box that it holds) lies inside face `b`, on a
/// coincident surface.
fn inside_other(body: &Body, a: FaceId, b: FaceId) -> bool {
    let mut lo = [f64::INFINITY; 2];
    let mut hi = [f64::NEG_INFINITY; 2];
    for l in body.face_loops(a) {
        for fin in body.loop_fins(l) {
            let e = &body.edges[body.fins[fin].edge];
            for k in 0..=16 {
                let t = e.interval[0] + (e.interval[1] - e.interval[0]) * k as f64 / 16.0;
                if let Some(q) = body.fin_uv(fin, t) {
                    lo = [lo[0].min(q.x), lo[1].min(q.y)];
                    hi = [hi[0].max(q.x), hi[1].max(q.y)];
                }
            }
        }
    }
    if !(lo[0] < hi[0] && lo[1] < hi[1]) {
        return false;
    }
    let (sa, sb) = (
        &body.surfaces[body.faces[a].surface],
        &body.surfaces[body.faces[b].surface],
    );
    for i in 0..PROBES {
        for j in 0..PROBES {
            let uv = crate::geom::Point2::new(
                lo[0] + (hi[0] - lo[0]) * (i as f64 + 0.5) / PROBES as f64,
                lo[1] + (hi[1] - lo[1]) * (j as f64 + 0.5) / PROBES as f64,
            );
            if point_in_face(body, a, uv) != Ok(Place::Inside) {
                continue;
            }
            let (u, v) = sb.project(sa.point(uv.x, uv.y)).param;
            return point_in_face(body, b, crate::geom::Point2::new(u, v)) == Ok(Place::Inside);
        }
    }
    false
}

/// The fault two faces of a body make, if any.
pub(super) fn pair(body: &Body, a: FaceId, b: FaceId, m: &Meter) -> Option<Fault> {
    // Faces tangent along an edge they share can't be traced there: they
    // are certified apart beside it, and only traced if that fails.
    let shared = shared_edges(body, a, b);
    // Faces sharing no edge are first certified apart over their own
    // parameter boxes under a small budget: most pairs whose boxes overlap
    // are apart, and a trace that can't settle them fails only after its
    // whole cap (ctc_05: 99.6 s for one pair that `faces_apart` then
    // certified in a unit, #302). A pair certified apart has no stretch
    // inside either face, so the verdict is the trace's. Faces that share
    // a vertex touch there, unless its tolerance is all that joins them,
    // so theirs is asked last of the early tries, below.
    let touching = shared.is_empty() && !shared_vertices(body, a, b).is_empty();
    if shared.is_empty() && !touching && faces_apart((body, a), (body, b), EARLY_APART, m) {
        return None;
    }
    // One face running along the other's surface on its own edges is
    // certified apart cheaply before any trace (#302's CP_Radial: 24 s of
    // failed traces, then this in a few thousand units). Under the early
    // part limit, so pairs it can't settle there cost little: the full
    // search runs after the traces (below). Before the balls: it answers
    // at once where no edge runs so, and where one does it settles pairs
    // the balls spend their whole limit on (#2449: 72 of 104 in the ramp
    // of a formed offset).
    if touching && apart_by_own_edges(body, a, b, EARLY_VERTICES, m) {
        return None;
    }
    // Faces sharing vertices but no edge are first tried apart outside the
    // balls round those vertices under a small part limit, before any
    // trace: a trace near such a vertex can run for minutes and fail
    // (ctc_02's AP242 edition: a NURBS against a cone, 450 s, then this
    // in a second). Apart outside the balls, no crossing lies outside
    // them, and a trace's touches inside them are pruned: the verdict is
    // the trace's.
    if touching && apart_at_vertices(body, a, b, EARLY_VERTICES, m) {
        return None;
    }
    if touching && faces_apart((body, a), (body, b), EARLY_APART, m) {
        return None;
    }
    // Faces tangent along an edge they share are tried apart beside it
    // under the ladder's smaller limits, then traced under
    // [`TANGENT_TRACE_FIRST`] units, then apart under its largest limit and
    // across a section plane: ctc_05's fillet torus and the cylinders it
    // runs on failed every search apart, 140,288 units and 10 s a pair on
    // a Xeon E5-2650, and then the trace settled each in under a hundred
    // (#302). A pair settled either way is settled as before.
    let tangent = tangent(body, a, b, &shared);
    let mut traced = None;
    if tangent {
        // The section plane first, under a small part limit: a pair it
        // parts settles in a few dozen units (#303's OKI-78SR). Such a
        // pair is apart by the late call's plane too, after every search:
        // only what is spent before the verdict changes.
        if apart_beside_by(body, a, b, &shared, &[], true, m) {
            return None;
        }
        if apart_beside_by(body, a, b, &shared, &LADDER[..2], false, m) {
            return None;
        }
        match m.capped_by(TANGENT_TRACE_FIRST, || {
            face_face_in((body, a), (body, b), m)
        }) {
            Ok(meet) => traced = Some(meet),
            Err(_) => {
                if apart_beside_by(body, a, b, &shared, &LADDER[2..], true, m) {
                    return None;
                }
            }
        }
    }
    // Faces touching at a vertex they share touch at a corner of both
    // boxes, where the region's sides cut the trace: again with the
    // region reaching an eighth of the smaller face's size past it.
    //
    // Faces sharing vertices but no edge are first tried apart outside the
    // balls round those vertices, which is cheap, before the wider trace,
    // which can run for minutes and fail (ctc_02's AP242 edition: a NURBS
    // and a cone, 284 s, then `apart_at_vertices` in 4 s). Apart outside
    // the balls, no crossing lies outside them, and the trace's touches
    // inside them are pruned: the verdict is the trace's.
    //
    // The wider trace is tried first under [`WITHIN_FIRST`] units: most
    // such pairs (a fillet torus and the cylinder it rounds, touching at
    // the corners they share) settle there in a few thousand, where the
    // full search apart fails after its whole budget (NIST FTC 10: ten
    // pairs, 65,536 units and 2.5 s each on a Xeon E5-2650, then the trace
    // in 19,000 units, #303). Either succeeding settles the pair, as
    // before; only the order changed, and the trace that ran minutes runs
    // only after the search apart has failed.
    // Faces crossing at edges they share are traced under a first cap;
    // failing that, each piece of the edges is certified crossing or
    // touching before any longer trace (#303: the pairs whose traces fail
    // turn tangent along part of the edge, and traced minutes before
    // `apart_beside` accepted them). A trace under the cap gives what it
    // gives uncapped. Past the certificate, today's ladder runs as it did.
    // Two analytic faces' cap is larger (#1840): their trace is the cheap
    // analytic one.
    if !tangent && !shared.is_empty() {
        let analytic = [a, b].iter().all(|&f| {
            crate::intersect::implicit::Implicit::of(&body.surfaces[body.faces[f].surface])
                .is_some()
        });
        let first = if analytic {
            SHARED_ANALYTIC_FIRST
        } else {
            SHARED_TRACE_FIRST
        };
        match m.capped_by(first, || face_face_in((body, a), (body, b), m)) {
            Ok(meet) => traced = Some(meet),
            Err(_) => {
                if let Some(verdict) = crossing_beside(body, a, b, &shared, m) {
                    return verdict;
                }
            }
        }
    }
    let mut vertices_tried = false;
    let meet = traced
        .map_or_else(|| face_face_in((body, a), (body, b), m), Ok)
        .or_else(|e| {
            if shared_vertices(body, a, b).is_empty() {
                return Err(e);
            }
            let size = |f: FaceId| {
                let x = face_box(body, f);
                (x.max() - x.min()).length()
            };
            let within = || face_face_within((body, a), (body, b), size(a).min(size(b)) / 8.0, m);
            if shared.is_empty() {
                vertices_tried = true;
                if let Ok(meet) = m.capped_by(WITHIN_FIRST, within) {
                    return Ok(meet);
                }
                // The last certificate, asked before the search apart
                // spends its whole budget: a near-tangency at the vertex
                // fails that search in seconds and this settles it in
                // milliseconds (#2449: five pairs, 4 s each). Only where
                // it clears the pair, under [`CLEAR_FIRST`] units; anything
                // else is left to the tries that always answered it.
                if m.capped_by(CLEAR_FIRST, || clear_outside_vertices(body, a, b, m)) {
                    return Ok(FaceMeet::apart());
                }
                if apart_at_vertices(body, a, b, BESIDE_CELLS, m) {
                    return Ok(FaceMeet::apart());
                }
            }
            // The grown trace's last try is capped too: a pipe and a torus
            // touching where two offset fills meet (#416) traced 1.5M units
            // more, after its capped try and the search apart had failed,
            // and a KiCad disc capacitor's cylinder tangent to a revolution
            // 834,000 (13 s on a Xeon E5-2650), both to end `CannotCheck`
            // all the same. A pair it can't settle under the cap can't be
            // checked, the conservative verdict.
            m.capped_by(WITHIN_LAST, within)
        });
    match meet {
        Ok(meet @ FaceMeet::Coincident { .. }) => overlap(body, a, b, &meet),
        Ok(meet) => fault(a, b, &prune(body, a, b, meet, m)),
        // Faces crossing at an edge they share where it can't be traced (a
        // pipe cut off at its spine's end), or touching at vertices they
        // share, apart beside them all the same.
        Err(_) if !tangent && !shared.is_empty() && apart_beside(body, a, b, &shared, m) => None,
        // Else the pair can't be checked: the certificate was tried after
        // the capped trace and gave no verdict.
        Err(_) if !tangent && !shared.is_empty() => Some(Fault::CannotCheck { a, b }),
        Err(_)
            if shared.is_empty()
                && !vertices_tried
                && apart_at_vertices(body, a, b, BESIDE_CELLS, m) =>
        {
            None
        }
        // Faces sharing vertices whose every trace failed, one running
        // along the other's surface on edges of its own (#302).
        Err(_) if shared.is_empty() && apart_by_own_edges(body, a, b, BESIDE_CELLS, m) => None,
        // Else traced outside cubes round the vertices they share, within
        // the touch reach, where a near-tangency stops the trace (#264),
        // and covered where a box's trace fails (design 1454: a saddle
        // contact at the vertex, its branches beside tolerant edges).
        Err(_) if shared.is_empty() => match met_outside_vertices(body, a, b, m) {
            Some(meet) => fault(a, b, &prune(body, a, b, meet, m)),
            None => Some(Fault::CannotCheck { a, b }),
        },
        Err(_) => Some(Fault::CannotCheck { a, b }),
    }
}

/// [`pair`]'s verdict on faces sharing an edge from their meeting over
/// `region`, which holds all they can share: `None` where that settles
/// nothing (no edge shared, faces on one surface, a trace that failed) and
/// `pair` must.
pub(super) fn pair_over(
    body: &Body,
    a: FaceId,
    b: FaceId,
    region: &Box3,
    m: &Meter,
) -> Option<Option<Fault>> {
    let shared = shared_edges(body, a, b);
    if shared.is_empty() || tangent(body, a, b, &shared) {
        return None;
    }
    match crate::intersect::face_face_over((body, a), (body, b), region, m) {
        Ok(meet @ FaceMeet::Meet { .. }) => Some(fault(a, b, &prune(body, a, b, meet, m))),
        _ => None,
    }
}

/// The edges of `f` whose curve lies within `reach` of `other` at a
/// quarter, a half and three quarters along: where the face may run along
/// the other's surface. Which edges are taken only chooses the strips;
/// [`apart_by_own_edges`] certifies them.
fn edges_on(body: &Body, f: FaceId, other: &Surface, reach: f64) -> Vec<EdgeId> {
    let mut out: Vec<EdgeId> = body
        .face_loops(f)
        .flat_map(|l| {
            body.loop_fins(l)
                .map(|fin| body.fins[fin].edge)
                .collect::<Vec<_>>()
        })
        .filter(|&e| {
            let x = &body.edges[e];
            let c = &body.curves[x.curve];
            (1..4).all(|k| {
                let t = x.interval[0] + (x.interval[1] - x.interval[0]) * f64::from(k) / 4.0;
                other.distance(c.point(t)) <= reach
            })
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

/// Whether face `f` keeps more than `strip` from every point of `edges`'
/// curves outside balls of radius `ball` round `points`: each edge's
/// range halved until its piece's box ([`crate::geom::Curve::piece_bounds`])
/// lies in a ball, or the ball round the box grown by `strip` and the
/// edge's tolerance is certified clear of the face ([`face_off_ball`]), 20
/// halvings at most. Certified, since each box holds its piece of the 3D
/// curve and the faces' pcurves lie within the edge's tolerance of it.
/// Each piece is charged a unit; a halt, a cap, or a face with a fin that
/// has no pcurve (which [`face_off_ball`] can't search) answers `false`.
fn face_off_edges(
    body: &Body,
    f: FaceId,
    edges: &[EdgeId],
    points: &[crate::geom::Point3],
    strip: f64,
    ball: f64,
    m: &Meter,
) -> bool {
    let unbounded = body
        .face_loops(f)
        .any(|l| body.loop_fins(l).any(|fin| body.fins[fin].pcurve.is_none()));
    if unbounded {
        return false;
    }
    let middle = |bx: &crate::geom::Box3| bx.min() + (bx.max() - bx.min()) * 0.5;
    let half = |bx: &crate::geom::Box3| (bx.max() - bx.min()).length() / 2.0;
    for &e in edges {
        let x = &body.edges[e];
        let curve = &body.curves[x.curve];
        let grow = strip + x.tolerance.get();
        let mut stack = vec![(x.interval, 0u32)];
        while let Some((iv, depth)) = stack.pop() {
            if m.charge(1).is_err() {
                return false;
            }
            let bx = curve.piece_bounds(iv);
            let (c, r) = (middle(&bx), half(&bx));
            if points.iter().any(|p| c.distance(*p) + r <= ball) {
                continue;
            }
            match face_off_ball(body, f, c, r + grow, m) {
                Ok(true) => continue,
                Err(_) if m.halted() => return false,
                _ => {}
            }
            if depth >= 20 {
                return false;
            }
            let mid = (iv[0] + iv[1]) / 2.0;
            stack.push(([iv[0], mid], depth + 1));
            stack.push(([mid, iv[1]], depth + 1));
        }
    }
    true
}

/// Whether faces sharing vertices but no edge, one of which runs along
/// the other's surface on edges of its own, are certified to meet only
/// near the vertices: a can's rim tangent to its wall along the rim's
/// edge with a third face, the wall's own edge running on from the vertex
/// the other way (#302's CP_Radial, design 444). That face keeps off the
/// other's surface outside strips round those edges and the vertices'
/// balls ([`face_beside`], under `cells` parts; [`Ball`]: the touch
/// reach, and within the strip the parts the other face itself keeps
/// out of), and the other face keeps off the strips outside balls of two
/// strips ([`face_off_edges`]). A point of both within a strip of an
/// edge inside those balls is within three strips of the vertex, and
/// there a part along an edge is left out only past the touch reach
/// where the other face itself keeps out of it ([`Ball::rails`], #1697,
/// design 1763). The faces' common points then lie within the touch
/// reach of a vertex, where tangent wedges touch.
fn apart_by_own_edges(body: &Body, a: FaceId, b: FaceId, cells: usize, m: &Meter) -> bool {
    let vertices = shared_vertices(body, a, b);
    if vertices.is_empty() {
        return false;
    }
    let reach = TOUCH * slack(body, a).max(slack(body, b));
    let size = {
        let bx = face_box(body, a).union(&face_box(body, b));
        (bx.max() - bx.min()).length()
    };
    let strip = (2.0 * size * reach).sqrt();
    let surface = |f: FaceId| &body.surfaces[body.faces[f].surface];
    let points: Vec<_> = vertices.iter().map(|&v| body.vertices[v].point).collect();
    let off = |y: FaceId| off_face(body, y, m);
    let (off_a, off_b) = (off(a), off(b));
    let ball = |y: FaceId| Ball {
        reach,
        off: Some(if y == a { &off_a } else { &off_b }),
        // The edges' pcurves lie within the reach of their curves.
        rails: 3.0 * strip + reach,
    };
    [(a, b), (b, a)].into_iter().any(|(x, y)| {
        let ex = edges_on(body, x, surface(y), reach);
        !ex.is_empty()
            && face_beside(
                body,
                x,
                surface(y),
                &ex,
                &vertices,
                strip,
                ball(y),
                cells,
                m,
            )
            .is_ok()
            && face_off_edges(body, y, &ex, &points, strip, 2.0 * strip, m)
    })
}

/// [`outside_vertices`], where every box it leaves is traced or covered
/// ([`tangent_vertex_cover`]).
fn met_outside_vertices(body: &Body, a: FaceId, b: FaceId, m: &Meter) -> Option<FaceMeet> {
    let (meet, failed) = outside_vertices(body, a, b, m)?;
    (failed.is_empty() || tangent_vertex_cover(body, a, b, &failed, m)).then_some(meet)
}

/// Whether [`met_outside_vertices`] certifies the faces meet nowhere but
/// at the vertices they share.
fn clear_outside_vertices(body: &Body, a: FaceId, b: FaceId, m: &Meter) -> bool {
    met_outside_vertices(body, a, b, m)
        .is_some_and(|meet| fault(a, b, &prune(body, a, b, meet, m)).is_none())
}

/// How faces sharing vertices but no edge meet outside cubes round those
/// vertices, half the touch reach wide, so a cube's corner is within
/// `0.87` of the reach and whatever the faces share inside is a touch by
/// [`TOUCH`] (the rule [`prune`] applies): the region less the cubes,
/// traced box by box, each under [`WITHIN_LAST`] units, so no cell lies
/// on a near-tangency at a vertex (#264: planes tangent to fillet tori at
/// saddles of their tubes, at the vertex each pair shares). What the
/// boxes that trace share, and the boxes whose traces fail
/// ([`trace_boxes_keeping`]); `None` where a box meets coincident faces
/// or the meter halts.
fn outside_vertices(body: &Body, a: FaceId, b: FaceId, m: &Meter) -> Option<(FaceMeet, Vec<Box3>)> {
    let shared = shared_vertices(body, a, b);
    if shared.is_empty() {
        return None;
    }
    let tol = slack(body, a).max(slack(body, b));
    let half = 0.5 * TOUCH * tol;
    let (x, y) = (face_box(body, a).grow(tol), face_box(body, b).grow(tol));
    if !x.intersects(&y) {
        return Some((FaceMeet::apart(), Vec::new()));
    }
    let region = Box3::new(x.min().max(y.min()), x.max().min(y.max()));
    let points: Vec<_> = shared.iter().map(|&v| body.vertices[v].point).collect();
    trace_boxes_keeping(
        body,
        a,
        b,
        crate::intersect::region_outside(&region, &points, half),
        m,
    )
}

/// What two faces' surfaces share over `boxes`, each traced under
/// [`WITHIN_LAST`] units: `None` where any box's trace fails or meets
/// coincident faces.
fn trace_boxes(body: &Body, a: FaceId, b: FaceId, boxes: Vec<Box3>, m: &Meter) -> Option<FaceMeet> {
    let (mut stretches, mut contacts) = (Vec::new(), Vec::new());
    for bx in boxes {
        let traced = m.capped_by(WITHIN_LAST, || {
            crate::intersect::face_face_over((body, a), (body, b), &bx, m)
        });
        let Ok(FaceMeet::Meet {
            stretches: s,
            contacts: c,
        }) = traced
        else {
            return None;
        };
        stretches.extend(s);
        contacts.extend(c);
    }
    Some(FaceMeet::Meet {
        stretches,
        contacts,
    })
}

/// What two faces' surfaces share over the boxes whose traces settle,
/// each traced under [`WITHIN_LAST`] units, and the boxes whose traces
/// fail, for [`tangent_vertex_cover`]: `None` where a box meets
/// coincident faces or the meter halts.
fn trace_boxes_keeping(
    body: &Body,
    a: FaceId,
    b: FaceId,
    boxes: Vec<Box3>,
    m: &Meter,
) -> Option<(FaceMeet, Vec<Box3>)> {
    let (mut stretches, mut contacts, mut failed) = (Vec::new(), Vec::new(), Vec::new());
    for bx in boxes {
        let traced = m.capped_by(WITHIN_LAST, || {
            crate::intersect::face_face_over((body, a), (body, b), &bx, m)
        });
        match traced {
            Ok(FaceMeet::Meet {
                stretches: s,
                contacts: c,
            }) => {
                stretches.extend(s);
                contacts.extend(c);
            }
            Ok(FaceMeet::Coincident { .. }) => return None,
            Err(_) if m.halted() => return None,
            Err(_) => failed.push(bx),
        }
    }
    Some((
        FaceMeet::Meet {
            stretches,
            contacts,
        },
        failed,
    ))
}

/// Whether faces sharing vertices but no edge are covered over the boxes
/// whose traces failed ([`crate::intersect::face_cover`], design 1454):
/// every common point there lies within the touch reach of a shared
/// vertex or within an edge's tolerance tube at one. Tried with each
/// face's parameters in turn, the other's implicit form signing the
/// parts (a face whose other has none, an `Offset` against a cylinder
/// fill in #1688, is tried the other way), each under [`COVER_UNITS`].
fn tangent_vertex_cover(body: &Body, a: FaceId, b: FaceId, failed: &[Box3], m: &Meter) -> bool {
    let vertices = shared_vertices(body, a, b);
    let reach = TOUCH * slack(body, a).max(slack(body, b));
    [(a, b), (b, a)].into_iter().any(|(x, y)| {
        m.capped_by(COVER_UNITS, || {
            crate::intersect::face_cover(
                body,
                x,
                y,
                failed,
                &vertices,
                reach,
                crate::intersect::COVER_CELLS,
                m,
            )
        })
        .is_ok()
    })
}

/// The fault faces crossing at edges they share make, if any, certified
/// beside those edges (#698: a flat-sided thread's swept sides, crossing
/// at 48° along their three-turn helical edge; #303: KiCad's NURBS faces
/// crossing at an edge and turning tangent along part of it).
///
/// **Inside the strips**, each piece of the edges is crossing or
/// touching ([`piece_verdict`], [`crossing_pieces`]): within `2 (w +
/// tol)` of it the faces meet only along the edge, or stay within the
/// touch reach of each other. The strips start at `sqrt(2 × size ×
/// reach)` and are quartered where a piece is neither, so the pieces'
/// boxes have different sizes, each grown by half its own strip. For a
/// crossing piece of strip `w`: take `p` in both faces near an
/// edge, and `x` the nearest point to it of the curve the surfaces share
/// there, within the edge's tolerance of the edge, at `d = |p - x|`.
/// Within the pieces' grown boxes each face bends away from
/// its tangent plane at `x` by at most `K d²`, so `p - x` lies within an
/// angle whose sine is `K d` of both tangent planes. It is also square to
/// the shared curve, whose tangent is along `n_a × n_b`, so it lies in the
/// plane of the two normals. A unit vector in that plane within that
/// angle of both tangent planes needs `sin θ ≤ 2 K d`, where `θ` is the
/// angle between the normals. With `4 K (w + tol) ≤ sin θ`, then, no
/// common `p` has `0 < d < 2 (w + tol)`: the pieces' boxes grown by
/// `3 w + 2 tol` hold the ball of that radius round every such `x`, since
/// `tol ≤ w / 4`.
///
/// **Outside the strip**, either face keeping off the other's surface
/// outside the narrowest strip and the pieces' boxes
/// ([`face_beside_skipping`], the ladder's limits in turn) settles the
/// pair as apart. Failing that,
/// the pair is traced over its region less the pieces' boxes, each
/// grown by `w / 2` ([`trace_boxes`]), and judged as a trace is. Two
/// regions are left out: the final strip, within `w` of the shared
/// edges' rails, ends included, which the searches skip, and the pieces'
/// boxes grown by `w / 2`, which the trace skips. The rails are the
/// pcurves' images, within `tol` of the edge's curve the pieces' boxes
/// enclose, so the strip reaches `w + tol` from the edge. Each must lie where
/// some piece's certificate covers it. A cone piece's covers the ball of
/// `2 (w_i + tol)` round it, `w_i` its own strip: a point of its box
/// grown by `w_i / 2` on each axis is within `w_i √3 / 2` of the box,
/// which is no wider than `w_i`, so within `(1 + √3 / 2) w_i ≈ 1.87 w_i
/// < 2 w_i` of the edge, and the final strip, within `w_i + tol` of it,
/// lies within that ball too. Grown by `w_i`, a corner would be `(1 + √3) w_i
/// ≈ 2.73 w_i` away, and a crossing there neither certified nor traced.
/// A vertex piece's covers only the touch reach of its vertex, so
/// [`reach_box`] takes it only where its box grown by its whole strip
/// and `tol`, which holds both its trace box and every later strip, lies
/// within that reach.
///
/// `w` starts at `sqrt(2 × size × reach)`, the width the touch rule
/// already allows a tangent wedge at a shared vertex, so nothing new is
/// accepted where a shared edge ends. It is quartered, for the pieces
/// that are neither, up to [`CROSSING_ROUNDS`] strips.
/// `None`, which leaves the pair to the check's other steps, where the
/// certificate is withheld, the search outside fails and the trace
/// would cut more than [`TRACED_PIECES`] boxes, or the meter halts.
/// `Some(fault)` is the verdict.
fn crossing_beside(
    body: &Body,
    a: FaceId,
    b: FaceId,
    shared: &[EdgeId],
    m: &Meter,
) -> Option<Option<Fault>> {
    if shared.is_empty() {
        return None;
    }
    let tol = slack(body, a).max(slack(body, b));
    let reach = TOUCH * tol;
    let size = {
        let bx = face_box(body, a).union(&face_box(body, b));
        (bx.max() - bx.min()).length()
    };
    let w0 = (2.0 * size * reach).sqrt();
    let (pieces, w) = crossing_pieces(body, a, b, shared, w0, tol, m)?;
    // Each face's search under a growing part limit, the other's between,
    // as `apart_beside_by` climbs: the face that keeps off the other's
    // surface usually does in a few parts, while the other runs on to the
    // limit. Parts inside the pieces' boxes are certified already, and
    // left out, so the search resolves no strip narrower than its piece's
    // (DirectFET_ST 39 s to 21 s, #303).
    let surface = |f: FaceId| &body.surfaces[body.faces[f].surface];
    for cells in LADDER {
        for (x, y) in [(a, b), (b, a)] {
            if face_beside_skipping(
                body,
                x,
                surface(y),
                shared,
                &[],
                &pieces,
                w,
                Ball::NONE,
                false,
                cells,
                m,
            )
            .is_ok()
            {
                return Some(None);
            }
            if m.halted() {
                return None;
            }
        }
    }
    if pieces.len() > TRACED_PIECES {
        return None;
    }
    let (x, y) = (face_box(body, a).grow(tol), face_box(body, b).grow(tol));
    if !x.intersects(&y) {
        return Some(None);
    }
    let region = Box3::new(x.min().max(y.min()), x.max().min(y.max()));
    let boxes = crate::intersect::region_outside_boxes(&region, &pieces);
    let meet = trace_boxes(body, a, b, boxes, m)?;
    Some(fault(a, b, &prune(body, a, b, meet, m)))
}

/// A piece's box grown by half its strip `w`, if the box grown by the
/// whole strip and `tol` lies wholly within `reach` of one of `vertices`:
/// there whatever two faces sharing the vertex share is a touch
/// (`prune`'s rule), so the piece needs no cone. The box grown by `w / 2`
/// is left out of the trace, and the final strip, never wider than `w`,
/// out of the searches outside the strips ([`face_beside_skipping`]).
/// That strip is measured from the rails, the pcurves' images, which lie
/// within `tol` of the edge's curve the piece's box encloses, so it
/// reaches `w + tol` from the box. The box grown by `w + tol` holds both,
/// so every point left out near the piece is within the reach (#1553's
/// review, rounds 2 and 3). `None` where any corner of it is farther.
fn reach_box(
    bx: &Box3,
    w: f64,
    tol: f64,
    vertices: &[crate::geom::Point3],
    reach: f64,
) -> Option<Box3> {
    let strip = bx.grow(w + tol);
    let (lo, hi) = (strip.min(), strip.max());
    let far = |l: f64, h: f64, c: f64| (c - l).abs().max((h - c).abs());
    vertices
        .iter()
        .any(|q| {
            let (dx, dy, dz) = (
                far(lo.x, hi.x, q.x),
                far(lo.y, hi.y, q.y),
                far(lo.z, hi.z, q.z),
            );
            crate::math::sqrt(dx * dx + dy * dy + dz * dz) <= reach
        })
        .then(|| bx.grow(w / 2.0))
}

/// What a piece of a shared edge is ([`piece_verdict`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Piece {
    /// Within `2 (w + tol)` of the piece the faces meet only along the
    /// edge.
    Crossing,
    /// Within `2 (w + tol)` of the piece the faces stay within the touch
    /// reach of each other: a touch, as faces tangent along an edge are
    /// taken to touch within their strip.
    Touching,
    /// Neither can be certified at this strip.
    Neither,
}

/// A piece of a shared edge no wider than `w`, given both faces' cones
/// over its box grown by `3 w + 2 tol` ([`normal_cones`]).
///
/// **Crossing** when `4 K (w + tol) ≤ sin θ_lo` ([`crossing_beside`]'s
/// argument: no common point within `2 (w + tol)` of the edge but the
/// edge's own).
///
/// **Touching** when `sin θ_hi D + K D² ≤ reach`, `D = 2 (w + tol)`, the
/// reach `TOUCH × tol`. Take `p` on one face within `D` of `x`, the point
/// of the shared curve nearest it. `p - x` leaves that face's tangent
/// plane at `x` by at most `K |p - x|`, so `p` lies within `|p - x| (sin θ
/// + K |p - x|)` of the other's tangent plane, and the other face lies
/// within `K D² / 2` of its tangent plane there: `p` is within `sin θ_hi D
/// + K D²` of the other face. So the faces are within the touch reach of
/// each other all through that ball, the rule `apart_beside`'s strip
/// takes for faces tangent along an edge, here with the faces' own bend
/// instead of the strip's `1 / size`.
fn piece_verdict(ca: &Cone, cb: &Cone, w: f64, tol: f64) -> Piece {
    let bend = ca.k.max(cb.k);
    let d = w + tol;
    let low = sine_apart(&ca.n, &cb.n);
    if low > 0.0 && 4.0 * bend * d <= low {
        return Piece::Crossing;
    }
    let far = 2.0 * d;
    if sine_most(&ca.n, &cb.n) * far + bend * far * far <= TOUCH * tol {
        return Piece::Touching;
    }
    Piece::Neither
}

/// The boxes of pieces of `shared`'s curves within which the faces are
/// certified to meet only along those edges or to touch
/// ([`piece_verdict`]), each grown by half its own strip, and the
/// narrowest strip used. Each edge's range is cut into pieces no wider
/// than `w` (halved, 20 times at most), starting at `w0`. A piece whose
/// box grown by its whole strip and `tol` lies within the touch reach of
/// a vertex both faces share is a touch ([`reach_box`]). Each other piece is judged
/// by both faces' cones over its box grown by `3 w + 2 tol`: a cone
/// covers every part of the face meeting that box, or there is none
/// ([`normal_cones`]), so the bend bound holds all through the ball the
/// verdict speaks for. The pieces
/// that are neither are cut again at a quarter of the strip, up to
/// [`CROSSING_ROUNDS`] strips. A piece certified at a wider strip covers
/// the narrower ones its range would be cut into. `None` where a piece is
/// still uncertified after the last round, the strip falls under `4 tol`,
/// a piece is still wider than its strip after 20 halvings, more than
/// [`CROSSING_PIECES`] pieces are needed, or the meter halts.
fn crossing_pieces(
    body: &Body,
    a: FaceId,
    b: FaceId,
    shared: &[EdgeId],
    w0: f64,
    tol: f64,
    m: &Meter,
) -> Option<(Vec<Box3>, f64)> {
    // Within the touch reach of a vertex both faces share, whatever the
    // faces share is a touch (`prune`'s rule, which `outside_vertices`'
    // cube also rests on). A piece whose box grown by its whole strip and
    // `tol` (the rails the strip is measured from lie within `tol` of the
    // edge) lies wholly within that reach needs no cone, and its box grown
    // by half the strip, all of it within the reach, is what the trace
    // leaves out; the final strip, no wider, stays within the reach too.
    // Near such a vertex a face's parameter square may collapse, where its
    // cones can't be bounded (#303's DirectFETs).
    let reach = TOUCH * tol;
    let vertices: Vec<crate::geom::Point3> = shared_vertices(body, a, b)
        .into_iter()
        .map(|v| body.vertices[v].point)
        .collect();
    let mut done: Vec<Box3> = Vec::new();
    let mut todo: Vec<(EdgeId, [f64; 2])> = shared
        .iter()
        .map(|&e| (e, body.edges[e].interval))
        .collect();
    let mut w = w0;
    for _ in 0..CROSSING_ROUNDS {
        if w < 4.0 * tol || m.halted() {
            return None;
        }
        let mut open: Vec<(EdgeId, [f64; 2], Box3)> = Vec::new();
        for &(e, range) in &todo {
            let curve = &body.curves[body.edges[e].curve];
            let mut stack = vec![(range, 0u32)];
            while let Some((iv, depth)) = stack.pop() {
                let bx = curve.piece_bounds(iv);
                if (bx.max() - bx.min()).length() > w {
                    // A piece still wider than `w` after 20 halvings would
                    // break the bound the cut boxes rely on (within `2 w`
                    // of the curve): withhold the certificate instead.
                    if depth >= 20 {
                        return None;
                    }
                    let mid = (iv[0] + iv[1]) / 2.0;
                    stack.push(([iv[0], mid], depth + 1));
                    stack.push(([mid, iv[1]], depth + 1));
                    continue;
                }
                if let Some(touch) = reach_box(&bx, w, tol, &vertices, reach) {
                    done.push(touch);
                } else {
                    open.push((e, iv, bx));
                }
                if done.len() + open.len() > CROSSING_PIECES {
                    return None;
                }
            }
        }
        // Both faces' cones over every open piece at once
        // ([`normal_cones`]): one search a face, not one a piece. A face
        // whose search fails leaves every piece to the next strip.
        let nears: Vec<Box3> = open
            .iter()
            .map(|(_, _, bx)| bx.grow(3.0 * w + 2.0 * tol))
            .collect();
        let parts = CONE_PARTS.saturating_mul(nears.len().max(1));
        let cones = |f: FaceId| normal_cones(body, f, &nears, parts, m).ok();
        let (ca, cb) = match (cones(a), cones(b)) {
            (Some(x), Some(y)) => (x, y),
            _ => (vec![None; open.len()], vec![None; open.len()]),
        };
        let mut failed = Vec::new();
        for ((e, iv, bx), (ca, cb)) in open.into_iter().zip(ca.into_iter().zip(cb)) {
            let certified = match (ca, cb) {
                (Some(ca), Some(cb)) => piece_verdict(&ca, &cb, w, tol) != Piece::Neither,
                _ => false,
            };
            if certified {
                done.push(bx.grow(w / 2.0));
            } else {
                failed.push((e, iv));
            }
        }
        if failed.is_empty() {
            return Some((done, w));
        }
        todo = failed;
        w /= 4.0;
    }
    None
}

/// The edges two faces both use, each once.
fn shared_edges(body: &Body, a: FaceId, b: FaceId) -> Vec<EdgeId> {
    let edges = |f: FaceId| -> Vec<EdgeId> {
        body.face_loops(f)
            .flat_map(|l| {
                body.loop_fins(l)
                    .map(|fin| body.fins[fin].edge)
                    .collect::<Vec<_>>()
            })
            .collect()
    };
    let eb = edges(b);
    let mut out: Vec<EdgeId> = edges(a).into_iter().filter(|e| eb.contains(e)).collect();
    out.sort();
    out.dedup();
    out
}

/// How far apart two faces' normals may be at an edge they share for them
/// to be certified apart beside it before being traced: a hundredth of a
/// radian. Surfaces meeting at a crease that slight (a sweep twisted
/// across a joint where its path's curvature jumps) are as hard to trace
/// as tangent ones, and as easy to keep apart.
const NEARLY_TANGENT: f64 = 1e-2;

/// Whether two faces meet tangentially, or nearly, along an edge they
/// share: their surfaces' normals are parallel, within
/// [`NEARLY_TANGENT`], at the middle of one of them. This only chooses how
/// the pair is checked; both ways are certified.
fn tangent(body: &Body, a: FaceId, b: FaceId, shared: &[EdgeId]) -> bool {
    shared.iter().any(|&e| {
        let x = &body.edges[e];
        let p = body.curves[x.curve].point((x.interval[0] + x.interval[1]) / 2.0);
        let normal = |f: FaceId| {
            let s = &body.surfaces[body.faces[f].surface];
            let (u, v) = s.project(p).param;
            s.normal(u, v)
        };
        match (normal(a), normal(b)) {
            (Some(na), Some(nb)) => na.get().cross(nb.get()).length() <= NEARLY_TANGENT,
            _ => false,
        }
    })
}

/// Whether two faces tangent along the edges they share are certified to
/// meet nowhere else, outside a strip round those edges as wide as
/// surfaces meeting tangentially stay within the touch rule's reach of
/// each other, `sqrt(2 × size × reach)`: one face keeps off the other's
/// surface there ([`face_beside`]), as a fillet does off the face it
/// rolls on, or the two lie on either side of the plane of a planar edge
/// they share, as blends do across a section.
fn apart_beside(body: &Body, a: FaceId, b: FaceId, shared: &[EdgeId], m: &Meter) -> bool {
    apart_beside_by(body, a, b, shared, &LADDER, true, m)
}

/// [`apart_beside`] under the part limits `rungs` only, and the section
/// plane only when `plane` says. With no `rungs`, only the section plane
/// is tried, under [`PLANE_FIRST_CELLS`].
fn apart_beside_by(
    body: &Body,
    a: FaceId,
    b: FaceId,
    shared: &[EdgeId],
    rungs: &[usize],
    plane: bool,
    m: &Meter,
) -> bool {
    let reach = TOUCH * slack(body, a).max(slack(body, b));
    let size = {
        let bx = face_box(body, a).union(&face_box(body, b));
        (bx.max() - bx.min()).length()
    };
    let strip = (2.0 * size * reach).sqrt();
    let surface = |f: FaceId| &body.surfaces[body.faces[f].surface];
    let side = |x: FaceId, of: &Surface, cells: usize| {
        face_beside(body, x, of, shared, &[], strip, Ball::NONE, cells, m).ok()
    };
    // The more curved face first: a fillet keeps off the surface of the
    // face it rolls on, while that face may well run on past the fillet's
    // surface.
    let (x, y) = if rank(surface(a)) >= rank(surface(b)) {
        (a, b)
    } else {
        (b, a)
    };
    // Faces on one surface can't keep off each other's surface: every
    // part of one lies on the other, so each search would only exhaust its
    // budget (issue #160: seconds a pair for a straight sweep's sides
    // across its joints). Only a section plane can part them; failing
    // that, they are intersected as coincident faces.
    let same = coincident(surface(a), surface(b)).is_some();
    // Each face's search under a growing part limit, the other's between:
    // the face that keeps off the other's surface usually does in a few
    // parts, while the other runs on and exhausts any limit (#301). A
    // search that ends within a limit gives what it gives under a larger
    // one, so the verdict is the full searches'.
    if !same {
        for &cells in rungs {
            if side(x, surface(y), cells).is_some() || side(y, surface(x), cells).is_some() {
                return true;
            }
        }
    }
    if !plane {
        return false;
    }
    let Some(plane) = section_plane(body, a, b, shared) else {
        return false;
    };
    // Every edge of either face on the section's curve lies on its plane,
    // not only the shared ones: a lead's end circle cut where its bend's
    // circle crosses the axis gives its lune two pieces and its lens the
    // third (#316). Each gets the shared edges' strip, by the same rule.
    let curves: Vec<&crate::geom::Curve> = shared
        .iter()
        .map(|&e| &body.curves[body.edges[e].curve])
        .collect();
    let mut rails: Vec<EdgeId> = [a, b]
        .into_iter()
        .flat_map(|f| body.face_loops(f).flat_map(|l| body.loop_fins(l)))
        .map(|fin| body.fins[fin].edge)
        .filter(|&e| curves.contains(&&body.curves[body.edges[e].curve]))
        .collect();
    rails.sort();
    rails.dedup();
    let cells = if rungs.is_empty() {
        PLANE_FIRST_CELLS
    } else {
        BESIDE_CELLS
    };
    // A face on both sides of the plane fails the test below as one that
    // can't be signed does, so its search ends there: a torus sector of
    // most of a turn crosses its section's plane again on the far side,
    // and spent every part on that crossing (KiCad's CP_Radial_D12.5mm).
    let on_plane = |x: FaceId| {
        let ball = Ball::NONE;
        face_beside_skipping(
            body,
            x,
            &plane,
            &rails,
            &[],
            &[],
            strip,
            ball,
            true,
            cells,
            m,
        )
        .ok()
    };
    match (on_plane(a), on_plane(b)) {
        (Some(sa), Some(sb)) => crate::intersect::opposite_sides(sa, sb),
        _ => false,
    }
}

/// The vertices two faces both have, each once.
fn shared_vertices(body: &Body, a: FaceId, b: FaceId) -> Vec<VertexId> {
    let vertices = |f: FaceId| -> Vec<VertexId> {
        body.face_loops(f)
            .flat_map(|l| {
                body.loop_fins(l)
                    .filter_map(|fin| body.fin_start(fin))
                    .collect::<Vec<_>>()
            })
            .collect()
    };
    let vb = vertices(b);
    let mut shared: Vec<VertexId> = vertices(a).into_iter().filter(|v| vb.contains(v)).collect();
    shared.sort();
    shared.dedup();
    shared
}

/// Whether two faces sharing vertices but no edge, which may touch at
/// those vertices as tangent wedges do, are certified apart outside
/// balls round them ([`face_beside`]), one face keeping off the other's
/// surface there. Each ball is a tangent wedge's tip,
/// `sqrt(2 × size × reach)` wide, but of it only the touch reach and the
/// parts the other face itself keeps out of are left out ([`Ball`]):
/// the whole ball was, until a crossing inside both faces past the reach
/// was found excused in it (#1697, design 1763), and the touch reach
/// alone left a sound pedestal's wedges uncertified. The other face's
/// surface alone can't tell the two apart.
fn apart_at_vertices(body: &Body, a: FaceId, b: FaceId, cells: usize, m: &Meter) -> bool {
    let shared = shared_vertices(body, a, b);
    if shared.is_empty() {
        return false;
    }
    let reach = TOUCH * slack(body, a).max(slack(body, b));
    let size = {
        let bx = face_box(body, a).union(&face_box(body, b));
        (bx.max() - bx.min()).length()
    };
    let strip = (2.0 * size * reach).sqrt();
    let surface = |f: FaceId| &body.surfaces[body.faces[f].surface];
    let (off_a, off_b) = (off_face(body, a, m), off_face(body, b, m));
    let (ball_a, ball_b) = (
        Ball {
            reach,
            off: Some(&off_a),
            rails: 0.0,
        },
        Ball {
            reach,
            off: Some(&off_b),
            rails: 0.0,
        },
    );
    face_beside(body, a, surface(b), &[], &shared, strip, ball_b, cells, m).is_ok()
        || face_beside(body, b, surface(a), &[], &shared, strip, ball_a, cells, m).is_ok()
}

/// Whether no point of face `y` lies in a box grown by its widest
/// tolerance ([`box_off_face`]): what a vertex's [`Ball`] asks of the
/// other face within the strip (#1697).
fn off_face<'a>(
    body: &'a Body,
    y: FaceId,
    m: &'a Meter,
) -> impl Fn(&crate::geom::Box3) -> bool + 'a {
    let grow = slack(body, y);
    let parts = core::cell::Cell::new(OFF_PARTS);
    move |bx| box_off_face(body, y, &bx.grow(grow), &parts, m)
}

/// How curved a surface is, by kind: a plane least, a pipe most.
fn rank(s: &Surface) -> u8 {
    match s {
        Surface::Plane(_) => 0,
        Surface::Cylinder(_) | Surface::Cone(_) => 1,
        Surface::Sphere(_) => 2,
        Surface::Torus(_) => 3,
        _ => 4,
    }
}

/// The plane of a lone shared edge that is planar: a circle's or an
/// ellipse's, or the plane through three of a NURBS's control points
/// (spread as far apart as they go) when every control point lies within
/// the edge's tolerance of it (so the curve does, inside their hull).
/// For a straight edge, the plane through it square to the faces' common
/// tangent plane at its middle (neighbouring legs of a sweep tangent
/// along a section, #260): faces tangent along the line lie either side
/// of it where each leaves the line its own way. The plane only
/// separates the faces, both certified there by `face_beside`, so a
/// wrong plane only fails; the strip round the edge covers how far the
/// edge lies from it.
fn section_plane(body: &Body, a: FaceId, b: FaceId, shared: &[EdgeId]) -> Option<Surface> {
    // Several shared edges on one curve are pieces of one section (a
    // circle the faces meet along cut at vertices both have: a lead's end
    // and the lune of its bend, split where the bend's circle crosses its
    // axis, issue #316): its plane, as for one edge.
    let (e, rest) = shared.split_first()?;
    let curve = &body.curves[body.edges[*e].curve];
    if rest
        .iter()
        .any(|x| &body.curves[body.edges[*x].curve] != curve)
    {
        return lines_plane(body, shared);
    }
    let x = &body.edges[*e];
    let surface = |f: FaceId| &body.surfaces[body.faces[f].surface];
    crate::intersect::section_plane(curve, x.interval, x.tolerance.get(), surface(a), surface(b))
}

/// The plane of several shared straight edges on different lines (a
/// cone's two halves split along two generators in one plane: NIST CTC
/// 02's AP242 edition, #264): through the first and the end of the others
/// farthest from its line, when every edge's ends lie within its
/// tolerance of it (so the edge does). `None` otherwise. It only
/// separates faces, each certified on its side by `face_beside`.
fn lines_plane(body: &Body, shared: &[EdgeId]) -> Option<Surface> {
    use crate::geom::{Curve, Frame, Plane, Point3};
    if shared
        .iter()
        .any(|&e| !matches!(body.curves[body.edges[e].curve], Curve::Line(_)))
    {
        return None;
    }
    let ends = |e: EdgeId| {
        let x = &body.edges[e];
        let c = &body.curves[x.curve];
        [c.point(x.interval[0]), c.point(x.interval[1])]
    };
    let [p0, p1] = ends(shared[0]);
    let d = p1 - p0;
    let off_line = |p: &Point3| (*p - p0).cross(d).length();
    let far = shared[1..]
        .iter()
        .flat_map(|&e| ends(e))
        .max_by(|p, q| off_line(p).total_cmp(&off_line(q)))?;
    let frame = Frame::new(p0, d.cross(far - p0), d).ok()?;
    let off = |p: Point3| (p - p0).dot(frame.z().get()).abs();
    shared
        .iter()
        .all(|&e| {
            ends(e)
                .iter()
                .all(|&p| off(p) <= body.edges[e].tolerance.get())
        })
        .then_some(Surface::Plane(Plane::new(frame)))
}

/// The largest tolerance on a face's boundary.
pub(super) fn slack(body: &Body, f: FaceId) -> f64 {
    let mut t = LINEAR_RESOLUTION;
    for l in body.face_loops(f) {
        for fin in body.loop_fins(l) {
            let e = &body.edges[body.fins[fin].edge];
            t = t
                .max(e.tolerance.get())
                .max(body.vertices[e.start].tolerance.get())
                .max(body.vertices[e.end].tolerance.get());
        }
    }
    t
}

/// A stretch no longer than this many tolerances, all within as many of
/// a vertex both faces have, touches at the vertex: the touch rule of
/// [`crate::intersect::curve_surface`].
const TOUCH: f64 = 100.0;

/// The part limits [`apart_beside`] tries each face's search under, the
/// last [`BESIDE_CELLS`].
const LADDER: [usize; 3] = [1 << 9, 1 << 12, BESIDE_CELLS];

/// The most pairs of parts `faces_apart` tests before a pair sharing no
/// edge is traced.
const EARLY_APART: usize = 1 << 12;

/// The most parts each face's search examines in [`apart_at_vertices`]
/// before a pair sharing vertices but no edge is traced.
const EARLY_VERTICES: usize = 1 << 9;

/// The units a trace of faces tangent along an edge they share is first
/// given, between the beside ladder's smaller limits and its largest.
const TANGENT_TRACE_FIRST: u64 = 1 << 14;

/// The units the wider trace of faces sharing vertices but no edge is
/// first given, before the search apart outside the vertices' balls: that
/// search's own budget, two faces of [`BESIDE_CELLS`] parts.
const WITHIN_FIRST: u64 = 1 << 16;

/// The units the wider trace of faces sharing vertices is given last, once
/// the trace in the faces' own region (and, for faces sharing no edge,
/// the capped wider trace and the search apart) has failed. No pinned or
/// committed body's check reaches it.
const WITHIN_LAST: u64 = 1 << 18;

/// The units a pair crossing at edges it shares (not tangent) is first
/// traced under, before its edges' pieces are certified (#303): most such
/// pairs trace in a few thousand; NIST CTC 05's three slowest that settle
/// by a trace take 65,965, so a cap of `1 << 16` traced them twice.
/// Pairs whose trace runs longer either fail (DirectFET_ST: up to 25 M
/// units, then `apart_beside`) or are settled cheaper by the certificate
/// (a DIP socket's carried traces, 300,000 units each).
const SHARED_TRACE_FIRST: u64 = 1 << 17;

/// [`SHARED_TRACE_FIRST`] for two faces whose surfaces both have implicit
/// forms, which the analytic tracer settles (#1840): a fillet's cylinder
/// ending across a corner arc's cylinder, sharing its end curve, traces in
/// 141,646 to 273,108 units (37 to 95 ms), where under the smaller cap the
/// certificate then took 9.6 to 20 s. The pairs whose traces fail after
/// millions of units, which the smaller cap protects (DirectFET's,
/// CP_Radial_Tantal's), are NURBS or carried surfaces.
const SHARED_ANALYTIC_FIRST: u64 = 1 << 19;

/// The parts each face's search against the section plane gets when the
/// plane is tried first, for faces tangent along an edge they share: a
/// pair the plane parts settles in a few dozen units, where each face's
/// search apart can take seconds (#303: Murata's OKI-78SR, six cylinder
/// and torus pairs, 3.5 to 7 s each). Larger, it costs pairs the plane
/// doesn't part (NIST CTC 05, 1.46 M to 2.19 M units at the full 32,768).
const PLANE_FIRST_CELLS: usize = 1 << 9;

/// How many strips, each a quarter of the last, [`crossing_pieces`]
/// tries before it withholds the certificate (six: DirectFET_ST's
/// cylinder and NURBS pairs, #303, are certified at the sixth).
const CROSSING_ROUNDS: usize = 6;

/// The most pieces of shared edges [`crossing_pieces`] certifies.
const CROSSING_PIECES: usize = 1 << 12;

/// The units [`clear_outside_vertices`] is given before the search apart
/// outside the vertices' balls. An offset's near-tangent corners settle
/// within it (#2449); uncapped, it spent 4.5 M units more on NIST CTC 04,
/// changing no verdict.
const CLEAR_FIRST: u64 = 1 << 14;

/// The units each face's [`tangent_vertex_cover`] is given. The covers
/// that settle take 262 (CTC 02, #264) to about 6,000 (#1688's corners);
/// one that can't settle ran 0.9 M to 2.4 M units uncapped (CTC 02's
/// cylinder turned 180° to 255°, plan 30.A), now 65,536 a face.
const COVER_UNITS: u64 = 1 << 16;

/// The most boxes [`crossing_beside`] cuts out of the region it traces.
const TRACED_PIECES: usize = 64;

/// Drops the stretches and contacts that, by the touch rule, are only the
/// faces touching at a vertex they share.
fn prune(body: &Body, a: FaceId, b: FaceId, meet: FaceMeet, m: &Meter) -> FaceMeet {
    let FaceMeet::Meet {
        stretches,
        contacts,
    } = meet
    else {
        return meet;
    };
    let vertices = |f: FaceId| -> Vec<crate::topo::VertexId> {
        let mut out = Vec::new();
        for l in body.face_loops(f) {
            if let Some(v) = body.loop_(l).and_then(|l| l.vertex) {
                out.push(v);
            }
            for fin in body.loop_fins(l) {
                out.extend(body.fin_start(fin));
            }
        }
        out
    };
    let (va, vb) = (vertices(a), vertices(b));
    let shared: Vec<crate::geom::Point3> = va
        .iter()
        .filter(|v| vb.contains(v))
        .map(|&v| body.vertices[v].point)
        .collect();
    let at_shared = |pts: &[crate::geom::Point3], reach: f64| {
        shared
            .iter()
            .any(|q| pts.iter().all(|p| p.distance(*q) <= reach))
    };
    // Edges both faces use: a stretch fitted to the same curve as one of
    // them may lie farther from it than both tolerances where the faces
    // meet at a shallow angle, but within the touch rule's reach.
    let edges = |f: FaceId| -> Vec<crate::topo::EdgeId> {
        body.face_loops(f)
            .flat_map(|l| {
                body.loop_fins(l)
                    .map(|fin| body.fins[fin].edge)
                    .collect::<Vec<_>>()
            })
            .collect()
    };
    let (ea, eb) = (edges(a), edges(b));
    let shared_edges: Vec<crate::topo::EdgeId> =
        ea.iter().copied().filter(|e| eb.contains(e)).collect();
    let along_shared = |pts: &[crate::geom::Point3], reach: f64| {
        shared_edges.iter().any(|&e| {
            let x = &body.edges[e];
            let c = &body.curves[x.curve];
            pts.iter().all(|&p| {
                let foot = c.project(p);
                let t = foot.param;
                let inside = match c.period() {
                    Some(per) => {
                        let t = x.interval[0] + (t - x.interval[0]).rem_euclid(per);
                        t <= x.interval[1]
                    }
                    None => t >= x.interval[0] && t <= x.interval[1],
                };
                (inside && foot.distance <= reach)
                    || c.point(x.interval[0]).distance(p) <= reach
                    || c.point(x.interval[1]).distance(p) <= reach
            })
        })
    };
    let tol = slack(body, a).max(slack(body, b));
    let size = {
        let bx = face_box(body, a).union(&face_box(body, b));
        (bx.max() - bx.min()).length()
    };
    let kept = |s: &crate::intersect::Stretch| {
        let reach = TOUCH * s.tolerance.max(tol);
        let pts: Vec<_> = (0..=8)
            .map(|k| {
                s.curve
                    .point(s.range[0] + (s.range[1] - s.range[0]) * f64::from(k) / 8.0)
            })
            .collect();
        // Out of a tangent wedge's tip at a vertex the faces share: an
        // edge of one lying on the other (or both edges running
        // together) within the reach, for no longer than surfaces
        // meeting tangentially stay that close.
        let length: f64 = pts.windows(2).map(|w| w[0].distance(w[1])).sum();
        let from_shared = !s.places.iter().all(|p| *p == Place::Inside)
            && length <= (2.0 * size * reach).sqrt()
            && shared
                .iter()
                .any(|q| pts[0].distance(*q) <= reach || pts[8].distance(*q) <= reach);
        !at_shared(&pts, reach) && !along_shared(&pts, reach) && !from_shared
    };
    let stretches = stretches
        .into_iter()
        .flat_map(|s| {
            let left: Vec<_> = left_where_it_leaves(body, [a, b], s.clone())
                .into_iter()
                .filter(&kept)
                .collect();
            if !left.is_empty() && shallow_lens(body, (a, b), &s, m) {
                #[cfg(test)]
                RV_HIT.with(|h| h.borrow_mut().push((a, b, (s.curve.point(s.range[0]), s.curve.point(s.range[1])))));
                return Vec::new();
            }
            left
        })
        .collect();
    let contacts = contacts
        .into_iter()
        .filter(|c| !at_shared(&[c.point], TOUCH * tol))
        .collect();
    FaceMeet::Meet {
        stretches,
        contacts,
    }
}

#[cfg(test)]
thread_local!(static RV_HIT: std::cell::RefCell<Vec<(FaceId, FaceId, (crate::geom::Point3, crate::geom::Point3))>> = const { std::cell::RefCell::new(Vec::new()) });

/// Whether a stretch and the faces' edges from its ends to a vertex they
/// share bound an overlap certified shallower than the resolution, which
/// no tolerance is under: a touch, whatever its length.
/// Two rims that touch a nanometre across each other overlap so, in a lens
/// a few micrometres wide: the touch rule's reach measures how far it
/// goes, not how deep it is (#2942).
///
/// - Each end of the stretch lies by an edge of each face that ends at the
///   vertex, within [`PAST_EDGE`] resolutions (a stretch is traced a
///   little past the edge it leaves by), and the edge from there to the
///   vertex lies in the stretch's box grown by the resolution. So the lens'
///   outline does.
/// - One of the faces bends too little for the lens to leave the box
///   anywhere else: with `k` a bound on its bend near there
///   ([`normal_cones`]) and `d` the box's diagonal, it rises from the
///   outline by at most `k d² / 8`, asked to be half the resolution, where
///   `k d` is at most a tenth, so that it runs on as one sheet.
/// - All of that face in the box is within the resolution of the other's
///   surface ([`face_within`]).
///
/// What any of these can't tell is not shallow.
fn shallow_lens(
    body: &Body,
    (a, b): (FaceId, FaceId),
    s: &crate::intersect::Stretch,
    m: &Meter,
) -> bool {
    let lens = s.curve.piece_bounds(s.range);
    let d = (lens.max() - lens.min()).length();
    let near = lens.grow(LINEAR_RESOLUTION);
    let holds = |p: crate::geom::Point3| {
        let (lo, hi) = (near.min(), near.max());
        (lo.x..=hi.x).contains(&p.x) && (lo.y..=hi.y).contains(&p.y) && (lo.z..=hi.z).contains(&p.z)
    };
    // The face's edge by `p`, from the vertex to there, in the box.
    let by_edge = |f: FaceId, v: VertexId, p: crate::geom::Point3| {
        body.face_loops(f)
            .flat_map(|l| body.loop_fins(l))
            .map(|fin| &body.edges[body.fins[fin].edge])
            .any(|e| {
                let c = &body.curves[e.curve];
                let foot = c.project(p);
                let [t0, t1] = e.interval;
                let mut t = foot.param;
                if let Some(turn) = c.period() {
                    t = t0 + (t - t0).rem_euclid(turn);
                }
                let inside = |r: [f64; 2]| {
                    let x = c.piece_bounds(r);
                    holds(x.min()) && holds(x.max())
                };
                foot.distance <= PAST_EDGE * LINEAR_RESOLUTION
                    && t0 <= t
                    && t <= t1
                    && (e.start == v && inside([t0, t]) || e.end == v && inside([t, t1]))
            })
    };
    let ends = s.range.map(|t| s.curve.point(t));
    let bounded = |&v: &VertexId| {
        holds(body.vertices[v].point)
            && ends
                .iter()
                .all(|&p| [a, b].into_iter().all(|f| by_edge(f, v, p)))
    };
    if !shared_vertices(body, a, b).iter().any(bounded) {
        return false;
    }
    [(a, b), (b, a)].into_iter().any(|(x, y)| {
        let other = &body.surfaces[body.faces[y].surface];
        let flat = |k: f64| k * d <= 0.1 && k * d * d <= 4.0 * LINEAR_RESOLUTION;
        normal_cones(body, x, &[lens.grow(d)], CONE_PARTS, m)
            .is_ok_and(|cones| cones[0].is_some_and(|c| flat(c.k)))
            && face_within(body, x, other, &near, LINEAR_RESOLUTION, m)
    })
}

/// How many resolutions past a face's edge a stretch leaving by it may be
/// traced, for [`shallow_lens`].
const PAST_EDGE: f64 = 4.0;

/// How many places along a stretch [`left_where_it_leaves`] samples.
const LEAVE_SAMPLES: u32 = 16;

/// A stretch cut where its pcurve leaves either face, and its parts
/// placed again, those outside a face dropped. A traced stretch is cut
/// only where an edge's hit on the other surface lies within reach of
/// it, and placed by its middle: where an edge grazes the other surface
/// (AAVID 573300's fillet corner, tangent to a plane at a vertex, #1428)
/// its hit lies microns from where the branch leaves the face, no cut
/// is made, and a middle in the face's sliver at that corner places the
/// whole stretch inside. Sampled at [`LEAVE_SAMPLES`] places; where two
/// neighbours lie on either side of a face's boundary, the crossing is
/// found by halving and the stretch cut there. Only cuts: a stretch with
/// no such pair, or any sample that can't be placed, is returned as it
/// was, bit for bit. Each part is placed as [`crate::intersect`] places
/// a piece, by its middle within its tolerance.
fn left_where_it_leaves(
    body: &Body,
    faces: [FaceId; 2],
    s: crate::intersect::Stretch,
) -> Vec<crate::intersect::Stretch> {
    let [r0, r1] = s.range;
    let out = |t: f64| -> Option<bool> {
        let mut outside = false;
        for (&face, (c2, map)) in faces.iter().zip(&s.pcurves) {
            let uv = c2.point(map[0] + map[1] * t);
            outside |= point_in_face(body, face, uv).ok()? == Place::Outside;
        }
        Some(outside)
    };
    let at = |k: u32| r0 + (r1 - r0) * f64::from(k) / f64::from(LEAVE_SAMPLES);
    let Some(sides) = (0..=LEAVE_SAMPLES)
        .map(|k| out(at(k)))
        .collect::<Option<Vec<bool>>>()
    else {
        return vec![s];
    };
    let mut cuts = Vec::new();
    for k in 0..LEAVE_SAMPLES as usize {
        if sides[k] == sides[k + 1] {
            continue;
        }
        let (mut lo, mut hi) = (at(k as u32), at(k as u32 + 1));
        for _ in 0..48 {
            let mid = 0.5 * (lo + hi);
            if mid <= lo || mid >= hi {
                break;
            }
            match out(mid) {
                Some(o) if o == sides[k] => lo = mid,
                Some(_) => hi = mid,
                None => return vec![s],
            }
        }
        cuts.push(0.5 * (lo + hi));
    }
    if cuts.is_empty() {
        return vec![s];
    }
    let mut ends = vec![r0];
    ends.extend(cuts);
    ends.push(r1);
    let n = ends.len() - 1;
    let mut parts = Vec::new();
    for (i, w) in ends.windows(2).enumerate() {
        let mid = 0.5 * (w[0] + w[1]);
        let mut places = [Place::Outside; 2];
        for ((place, &face), (c2, map)) in places.iter_mut().zip(&faces).zip(&s.pcurves) {
            let uv = c2.point(map[0] + map[1] * mid);
            match crate::intersect::point_in_face_near(
                body,
                face,
                uv,
                s.tolerance + crate::intersect::SLACK,
            ) {
                Ok(p) => *place = p,
                Err(_) => return vec![s],
            }
        }
        if places.contains(&Place::Outside) {
            continue;
        }
        let mut part = s.clone();
        part.range = [w[0], w[1]];
        part.places = places;
        part.ends = [
            if i == 0 { s.ends[0] } else { 0.0 },
            if i + 1 == n { s.ends[1] } else { 0.0 },
        ];
        parts.push(part);
    }
    parts
}

/// The fault two faces' meeting makes, if any.
fn fault(a: FaceId, b: FaceId, meet: &FaceMeet) -> Option<Fault> {
    match meet {
        FaceMeet::Coincident { rims, whole, .. } => (*whole
            || rims.iter().any(|r| r.place == Place::Inside))
        .then_some(Fault::FacesOverlap { a, b }),
        FaceMeet::Meet {
            stretches,
            contacts,
        } => {
            let shared_edge =
                |p: [Place; 2]| matches!(p, [Place::OnEdge(x), Place::OnEdge(y)] if x == y);
            let shared = |p: [Place; 2]| {
                shared_edge(p) || matches!(p, [Place::OnVertex(x), Place::OnVertex(y)] if x == y)
            };
            let bad = stretches.iter().any(|s| !shared_edge(s.places))
                || contacts.iter().any(|c| !shared(c.places));
            bad.then_some(Fault::FacesCross { a, b })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Rv(u64);
    impl Rv {
        fn n(&mut self, m: u64) -> u64 { self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17; (self.0 >> 20) % m }
        fn u(&mut self, a: f64, b: f64) -> f64 { a + (b - a) * self.n(1 << 40) as f64 / (1u64 << 40) as f64 }
        fn log(&mut self, a: f64, b: f64) -> f64 { crate::math::exp(self.u(crate::math::ln(a), crate::math::ln(b))) }
        fn dir(&mut self) -> Vector3 { loop { let v = Vector3::new(self.u(-1.0, 1.0), self.u(-1.0, 1.0), self.u(-1.0, 1.0)); let l = v.length(); if l < 1.0 && l > 0.1 { return v * (1.0 / l); } } }
    }
    /// The deepest sampled point of `x` under `y`'s outside, its foot inside `y`, near `v`: (within 20 um, within 1 mm).
    fn rv_depth(body: &Body, x: FaceId, y: FaceId, v: Point3, lens: f64, g: &mut Rv) -> [f64; 2] {
        let (sx, sy) = (&body.surfaces[body.faces[x].surface], &body.surfaces[body.faces[y].surface]);
        let mut deep = [0.0f64; 2];
        for i in 0..3000 {
            let r = if i % 3 == 0 { g.log(2e-5, 1e-3) } else { g.log(lens * 0.03, lens * 4.0) };
            let q = sx.project(v + g.dir() * r);
            let uv = |q: (f64, f64)| crate::geom::Point2::new(q.0, q.1);
            if point_in_face(body, x, uv(q.param)) != Ok(Place::Inside) { continue; }
            let f = sy.project(q.point);
            if f.distance > 0.2 * r.max(lens) { continue; }
            if point_in_face(body, y, uv(f.param)) != Ok(Place::Inside) { continue; }
            let Some(n) = sy.normal(f.param.0, f.param.1) else { continue };
            let side = (q.point - f.point).dot(n.get()) * if body.faces[y].sense == crate::topo::Sense::Forward { 1.0 } else { -1.0 };
            if side > 0.0 { let k = usize::from(i % 3 == 0); deep[k] = deep[k].max(side); }
        }
        deep
    }
    fn rv_one(seed: u64) -> Option<String> {
        use crate::boolean::{BooleanOp, Tool, ToolKey, boolean};
        use crate::geom::UnitVector3;
        let mut g = Rv(seed.wrapping_mul(0x9e3779b97f4a7c15) | 1); for _ in 0..4 { g.n(2); }
        let mm = 1e-3; let z = UnitVector3::exact(Vector3::new(0.0, 0.0, 1.0)).unwrap();
        let at = |x: f64, y: f64, zz: f64, s: f64| Rigid::translation(Vector3::new(x, y, zz)).then_after(&Rigid::rotation(z, s));
        let less = |body: &Body, tool: &Body, k: u128| boolean(OpKey(k), BooleanOp::Subtract, body, &[Tool { key: ToolKey(1), body: tool, place: Rigid::IDENTITY }]).ok().map(|b| b.0);
        let pi = core::f64::consts::PI;
        // A pocket whose rim on the top (z = 0) has radius `rim`, the seam toward `s`.
        let pocket = |g: &mut Rv, key: u128, x: f64, rim: f64, s: f64| -> Option<(Body, &'static str)> {
            let k = OpKey(key);
            Some(match g.n(4) {
                0 => (primitive::cylinder(k, rim, 3.0 * mm, &at(x, 0.0, -1.0 * mm, s)).ok()?.0, "cyl"),
                1 => { let c = *[0.25, -0.25, 1.0, -1.0, 3.0].get(g.n(5) as usize)?; let (lo, hi) = (rim - c * mm, rim + c * mm); if lo < 0.05 * mm || hi < 0.05 * mm { return None; } (primitive::frustum(k, lo, hi, 2.0 * mm, &at(x, 0.0, -1.0 * mm, s)).ok()?.0, "cone") }
                2 => { let h = g.u(-0.9, 0.9) * rim; (primitive::sphere(k, crate::math::sqrt(rim * rim + h * h), &at(x, 0.0, h, s)).ok()?.0, "ball") }
                _ => { let b = g.u(0.1, 0.6) * rim; (primitive::torus(k, rim - b, b, &at(x, 0.0, 0.0, s)).ok()?.0, "ring") }
            })
        };
        let slab = primitive::block(OpKey(1), 40.0 * mm, 40.0 * mm, 6.0 * mm, &at(-20.0 * mm, -20.0 * mm, -6.0 * mm, 0.0)).ok()?.0;
        let (r1, r2) = (g.log(0.2, 6.0) * mm, g.log(0.1, 6.0) * mm); let gap = g.log(2e-10, 9e-9);
        let (p1, n1) = pocket(&mut g, 2, 0.0, r1, 0.0)?; let turn = if g.n(2) == 0 { pi } else { 0.0 }; let (p2, n2) = pocket(&mut g, 3, r1 + r2 - gap, r2, turn)?;
        let mut body = less(&less(&slab, &p1, 8)?, &p2, 9)?;
        let near = Point3::new(r1, 0.0, 0.0);
        let v = body.vertices().min_by(|a, b| body.vertices[*a].point.distance(near).total_cmp(&body.vertices[*b].point.distance(near)))?;
        if body.vertices[v].point.distance(near) > 2e-6 { return None; }
        let round: Vec<FaceId> = body.faces().filter(|&f| !matches!(body.surfaces[body.faces[f].surface], Surface::Plane(_))).collect();
        let (mut a, mut b) = (None, None);
        for (i, &x) in round.iter().enumerate() { for &y in &round[i + 1..] { if shared_vertices(&body, x, y).contains(&v) { (a, b) = (Some(x), Some(y)); } } }
        let (mut a, mut b) = (a?, b?); if g.n(2) == 0 { core::mem::swap(&mut a, &mut b); }
        let mode = g.n(5); let (turn, shift) = match mode { 0 => (0.0, 0.0), 1 => (g.log(1e-6, 0.3), 0.0), 2 => (0.0, g.log(5e-10, 4e-8)), _ => (g.log(1e-5, 0.3), g.log(5e-10, 4e-8)) };
        if mode > 0 {
            let p = body.vertices[v].point.to_vector(); let axis = if g.n(3) == 0 { Vector3::new(0.0, if g.n(2) == 0 { 1.0 } else { -1.0 }, 0.0) } else { g.dir() };
            let moved = Rigid::translation(p + g.dir() * shift).then_after(&Rigid::rotation(axis.normalize()?, turn)).then_after(&Rigid::translation(-p));
            let s = body.faces[a].surface; body.surfaces[s] = body.surfaces[s].transformed(&moved);
            let edges: std::collections::BTreeSet<EdgeId> = body.face_loops(a).flat_map(|l| body.loop_fins(l)).map(|f| body.fins[f].edge).collect();
            let mut vs = std::collections::BTreeSet::new(); for e in edges { let c = body.edges[e].curve; body.curves[c] = body.curves[c].transformed(&moved); vs.extend([body.edges[e].start, body.edges[e].end]); }
            vs.remove(&v); for w in vs { body.vertices[w].point = moved.apply_point(body.vertices[w].point); }
        }
        RV_HIT.with(|h| h.borrow_mut().clear());
        // unmetered: a probe
        let m = Meter::free(); let found = pair(&body, a, b, &m); let hits = RV_HIT.with(|h| core::mem::take(&mut *h.borrow_mut()));
        let q = body.vertices[v].point; let excused = found.is_none() && !hits.is_empty();
        let lens = hits.first().map_or(2e-6, |h| h.2.0.distance(q).max(h.2.1.distance(q)).max(1e-7));
        let d = if excused || g.n(3) == 0 { let (x, y) = (rv_depth(&body, a, b, q, lens, &mut g), rv_depth(&body, b, a, q, lens, &mut g)); [x[0].max(y[0]), x[1].max(y[1])] } else { [-1e-9; 2] };
        let all = if excused { check_intersections(&body).len().to_string() } else { "-".into() };
        Some(format!("{} {seed} {n1}/{n2} mode{mode} r {:.2} {:.2} gap {:.1} turn {turn:.1e} shift {:.0} vtol {:.0} lens {:.2}um deep {:.1} far {:.1} all {all}", if excused { "EXCUSED" } else if found.is_none() { "clean" } else { "fault" }, r1 * 1e3, r2 * 1e3, gap * 1e9, shift * 1e9, body.vertices[v].tolerance.get() * 1e9, lens * 1e6, d[0] * 1e9, d[1] * 1e9))
    }
    #[test]
    fn rv_lens() {
        use rayon::prelude::*;
        std::panic::set_hook(Box::new(|_| {}));
        let v = |k: &str, d: u64| std::env::var(k).map_or(d, |v| v.parse().unwrap()); let (from, secs, t0) = (v("RV_FROM", 1), v("RV_SECS", 20), std::time::Instant::now()); let mut n = 0;
        for c in 0..100_000u64 { let r: Vec<String> = (0..400).into_par_iter().filter_map(|i| std::panic::catch_unwind(|| rv_one(from + c * 400 + i)).unwrap_or_else(|_| Some(format!("PANIC {}", from + c * 400 + i)))).collect(); n += r.len(); for l in r { if !l.starts_with("clean") || l.contains("PANIC") { println!("L {l}") }; } if t0.elapsed().as_secs() > secs { break; } }
        println!("{n} bodies");
    }

    use crate::check::marked;
    use crate::geom::{Point3, Rigid, Vector3};
    use crate::name::OpKey;
    use crate::primitive;
    use crate::topo::fixture::polyhedron;

    /// The caps on the traces tried before and after the costly searches
    /// apart (#302, #303, #416) stay below a trace's own scope, so each is
    /// a bound and the last grown trace never outspends the first.
    #[test]
    fn early_and_last_traces_are_capped_below_a_trace() {
        let trace = crate::work::Scope::Trace.limit();
        const { assert!(TANGENT_TRACE_FIRST < WITHIN_FIRST) };
        const { assert!(WITHIN_FIRST < WITHIN_LAST) };
        const { assert!(WITHIN_FIRST < SHARED_TRACE_FIRST) };
        const { assert!(SHARED_TRACE_FIRST < WITHIN_LAST) };
        assert!(SHARED_ANALYTIC_FIRST < trace / 64);
        assert!(WITHIN_LAST < trace / 64);
    }

    /// The three verdicts of a piece, and the fold the certificate must
    /// never accept (#303, design 1345): a plane crossing a cylinder of
    /// radius `r` at `θ` along a line meets it again along a second line
    /// `2 r sin θ` away. A piece is certified only where that second line
    /// lies beyond twice its strip.
    #[test]
    fn a_piece_is_crossing_touching_or_neither() {
        use crate::interval::Interval;
        let dir = |x: f64, y: f64| [Interval::point(x), Interval::point(y), Interval::point(0.0)];
        let tol = 1e-8;
        let (s, c) = crate::math::sin_cos(0.5);
        // Planes crossing at 0.5 rad: crossing at any strip.
        let plane = Cone {
            n: dir(0.0, 1.0),
            k: 0.0,
        };
        let tilted = Cone {
            n: dir(-s, c),
            k: 0.0,
        };
        assert_eq!(piece_verdict(&plane, &tilted, 1e-3, tol), Piece::Crossing);
        // Tangent planes: touching.
        assert_eq!(piece_verdict(&plane, &plane, 1e-6, tol), Piece::Touching);
        // The fold: a cylinder of radius 1e-4 crossing a plane at 0.5 rad
        // meets it again 2 r sin θ (9.6e-5) away. At a strip of 5e-5 the
        // piece is neither; at a strip under r sin θ / 4 it is crossing,
        // and the second line lies beyond the certified radius.
        let r = 1e-4;
        let cylinder = Cone {
            n: dir(-s, c),
            k: 1.0 / r,
        };
        assert_eq!(piece_verdict(&plane, &cylinder, 5e-5, tol), Piece::Neither);
        let w = r * s / 4.0 * 0.9;
        assert_eq!(piece_verdict(&plane, &cylinder, w, tol), Piece::Crossing);
        assert!(2.0 * (w + tol) < 2.0 * r * s);
        // A cone holding directions from the plane's to 0.5 rad off it:
        // its least angle is zero, so it isn't crossing, and its greatest
        // too large to be touching.
        let wide = Cone {
            n: [
                Interval::new(-s, 0.0).unwrap(),
                Interval::new(c, 1.0).unwrap(),
                Interval::point(0.0),
            ],
            k: 0.0,
        };
        assert_eq!(piece_verdict(&plane, &wide, 1e-4, tol), Piece::Neither);
        // At the touch reach's edge (100 tol = 1e-6): 0.03 rad off and a
        // bend of 1,200 a metre at a strip of 1e-5 part by 1.08e-6 within
        // twice the strip, just past the reach, and bend too much to cross.
        let (sp, cp) = crate::math::sin_cos(0.03);
        let bent = Cone {
            n: dir(-sp, cp),
            k: 1200.0,
        };
        assert_eq!(piece_verdict(&plane, &bent, 1e-5, tol), Piece::Neither);
    }

    /// The section plane's first try for tangent faces is a small search:
    /// it runs before every other search on such a pair (#303's OKI-78SR),
    /// so it must cost no more than the ladder's first rung.
    #[test]
    fn the_planes_first_try_is_small() {
        const { assert!(PLANE_FIRST_CELLS <= LADDER[0]) };
    }

    #[test]
    fn primitives_do_not_cross_themselves() {
        let t = Rigid::rotation(Vector3::new(1.0, 2.0, 0.5).normalize().unwrap(), 0.7);
        let k = OpKey(1);
        for b in [
            primitive::block(k, 1.0, 2.0, 3.0, &t).unwrap().0,
            primitive::cylinder(k, 1.0, 2.0, &t).unwrap().0,
            primitive::cone(k, 1.0, 2.0, &t).unwrap().0,
            primitive::frustum(k, 1.0, 0.3, 2.0, &t).unwrap().0,
            primitive::sphere(k, 1.0, &t).unwrap().0,
            primitive::torus(k, 2.0, 0.5, &t).unwrap().0,
        ] {
            assert_eq!(check_intersections(&b), []);
        }
    }

    /// A triangular bipyramid on the base (0,0,0), (2,0,0), (0,2,0), with
    /// apexes `d` and `e`.
    fn bipyramid(d: Point3, e: Point3) -> Body {
        let pts = [
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(2.0, 0.0, 0.0),
            Point3::new(0.0, 2.0, 0.0),
            d,
            e,
        ];
        polyhedron(
            &pts,
            &[
                &[3, 0, 1],
                &[3, 1, 2],
                &[3, 2, 0],
                &[4, 1, 0],
                &[4, 2, 1],
                &[4, 0, 2],
            ],
        )
    }

    #[test]
    fn a_folded_bipyramid_crosses_itself() {
        let sound = bipyramid(Point3::new(0.5, 0.5, 1.0), Point3::new(0.5, 0.5, -1.0));
        assert_eq!(check_intersections(&sound), []);
        // Both apexes above the base, one leaning across the other's
        // faces.
        let folded = bipyramid(Point3::new(0.5, 0.5, 1.0), Point3::new(1.5, 1.5, 2.0));
        let faults = check_intersections(&folded);
        assert!(!faults.is_empty());
        assert!(
            faults.iter().all(|f| matches!(f, Fault::FacesCross { .. })),
            "{faults:?}"
        );
    }

    /// A post on a quadrilateral, its corners in turn.
    /// A post over the outline `q`, counterclockwise, its first corner but
    /// one convex.
    fn post_on(q: &[[f64; 2]]) -> Body {
        let n = q.len();
        let at = |z: f64| q.iter().map(move |&[x, y]| Point3::new(x, y, z));
        let pts: Vec<Point3> = at(0.0).chain(at(1.0)).collect();
        let mut faces: Vec<Vec<usize>> = vec![
            (0..n).map(|i| (n + 2 - i) % n).collect(),
            (n..2 * n).collect(),
        ];
        faces.extend((0..n).map(|i| vec![i, (i + 1) % n, n + (i + 1) % n, n + i]));
        polyhedron(&pts, &faces.iter().map(Vec::as_slice).collect::<Vec<_>>())
    }

    /// Whether the wider rule booleans refuse by takes an outline.
    fn met_caps(q: &[[f64; 2]]) -> bool {
        let post = post_on(q);
        // unmetered: a test, its fixture small and bounded
        let m = Meter::free();
        let flat = |f| marked::outline_crosses(&post, f, false, &|_| vec![], &m).is_some();
        post.faces().take(2).all(flat)
    }

    fn crossed_caps(q: &[[f64; 2]]) -> usize {
        check_intersections(&post_on(q))
            .iter()
            .filter(|f| matches!(f, Fault::OutlineCrossesItself { .. }))
            .count()
    }

    /// An outline that only comes within its tolerance of itself, as one of
    /// KiCad's models does: two tabs joined by a strip a nanometre wide. The
    /// rule booleans refuse by takes it, but nothing of it crosses.
    #[test]
    fn an_outline_pinched_within_tolerance_does_not_cross() {
        const NM: f64 = 1e-9;
        let strip = [
            [-1.2 * NM, 0.5],
            [-0.2, 0.5],
            [-0.2, 0.4],
            [0.0, 0.4],
            [0.0, 3.6],
            [-0.2, 3.6],
            [-0.2, 3.5],
            [-1.2 * NM, 3.5],
        ];
        assert!(met_caps(&strip));
        assert_eq!(crossed_caps(&strip), 0);
        // The strip turned inside out by as little is within tolerance too.
        let turned = strip.map(|[x, y]| [if x == -1.2 * NM { -x } else { x }, y]);
        assert_eq!(crossed_caps(&turned), 0);
    }

    /// A corner through the side across from it: a crossing once it is
    /// past it by more than the two edges' tolerances, 10 nm each.
    #[test]
    fn a_corner_through_a_side_crosses_past_the_tolerances() {
        let through = |d: f64| crossed_caps(&[[0.0, 0.0], [2.0, 0.0], [2.0, 2.0], [1.0, -d]]);
        for d in [-1e-6, -5e-9, 0.0, 5e-9, 1.5e-8] {
            assert_eq!(through(d), 0, "{d}");
        }
        for d in [2.5e-8, 1e-7, 1e-6, 1e-3] {
            assert_eq!(through(d), 2, "{d}");
        }
    }

    /// #2353: a flat face whose outline crosses itself, which no pair of
    /// faces shows: here the walls cross too, and both caps are named with
    /// the two edges that do.
    #[test]
    fn an_outline_that_crosses_itself_is_reported() {
        let sound = post_on(&[[0.0, 0.0], [2.0, 0.0], [2.0, 2.0], [0.5, 0.5]]);
        assert_eq!(check_intersections(&sound), []);
        let bow = post_on(&[[0.0, 0.0], [2.0, 2.0], [2.0, 0.0], [0.0, 2.0]]);
        let faults = check_intersections(&bow);
        let caps: Vec<_> = faults
            .iter()
            .filter_map(|f| match f {
                Fault::OutlineCrossesItself { face, edges } => Some((*face, *edges)),
                _ => None,
            })
            .collect();
        assert_eq!(caps.len(), 2, "{faults:?}");
        for (f, edges) in caps {
            let mine: Vec<EdgeId> = bow
                .face_loops(f)
                .flat_map(|l| bow.loop_fins(l))
                .map(|fin| bow.fins[fin].edge)
                .collect();
            assert!(edges[0] != edges[1] && edges.iter().all(|e| mine.contains(e)));
            let ends = edges.map(|e| [bow.edges[e].start, bow.edges[e].end]);
            assert!(ends[0].iter().all(|v| !ends[1].contains(v)), "{faults:?}");
        }
    }

    /// #934: a loft refused for faces crossing in its first pairs checked
    /// every pair after them too. The first fault alone is the whole
    /// check's first, found for fewer units: the chunks after the one
    /// holding it are never checked.
    #[test]
    fn the_first_fault_is_the_whole_checks_first_for_fewer_units() {
        let folded = bipyramid(Point3::new(0.5, 0.5, 1.0), Point3::new(1.5, 1.5, 2.0));
        let spent = |f: &dyn Fn(&Meter) -> Option<Fault>| {
            let work = Work::unlimited();
            let r = crate::work::run(&work, |m| Ok(f(m))).unwrap();
            (r, work.spent())
        };
        let (all, all_units) = spent(&|m| check_intersections_in(&folded, m).first().cloned());
        let (first, first_units) = spent(&|m| first_fault_in(&folded, m));
        assert!(all.is_some());
        assert_eq!(first, all);
        assert!(candidate_pairs(&folded, |_, _| true).len() > 4);
        assert!(first_units < all_units, "{first_units} of {all_units}");
        // A sound body checks every pair, as the whole check does.
        let sound = bipyramid(Point3::new(0.5, 0.5, 1.0), Point3::new(0.5, 0.5, -1.0));
        let (none, sound_units) = spent(&|m| first_fault_in(&sound, m));
        let (_, whole) = spent(&|m| check_intersections_in(&sound, m).first().cloned());
        assert_eq!(none, None);
        assert_eq!(sound_units, whole);
    }

    #[test]
    fn a_flat_cones_side_meets_its_base_at_an_edge() {
        // Radius 82, height a millimetre: the side meets the base at
        // about 1e-5 rad, which is no tangency to be checked beside it.
        let t = Rigid::rotation(Vector3::new(0.2, -0.2, 1.0).normalize().unwrap(), 2.9);
        let b = primitive::cone(OpKey(1), 81.8, 0.001, &t).unwrap().0;
        assert_eq!(check_intersections(&b), []);
    }

    #[test]
    fn the_rules() {
        use crate::intersect::{Contact, Rim};
        use crate::topo::{EdgeId, Id, VertexId};
        let (a, b) = (FaceId::from_index(0), FaceId::from_index(1));
        let (e, f) = (EdgeId::from_index(0), EdgeId::from_index(1));
        let (v, w) = (VertexId::from_index(0), VertexId::from_index(1));
        let overlap = |place| FaceMeet::Coincident {
            same: true,
            rims: vec![Rim {
                of: 0,
                edge: e,
                range: [0.0, 1.0],
                place,
                ends: [0.0; 2],
            }],
            whole: false,
        };
        assert_eq!(
            fault(a, b, &overlap(Place::Inside)),
            Some(Fault::FacesOverlap { a, b })
        );
        assert_eq!(fault(a, b, &overlap(Place::OnEdge(f))), None);
        let touch = |places| FaceMeet::Meet {
            stretches: vec![],
            contacts: vec![Contact {
                point: Point3::ORIGIN,
                places,
                reach: 0.0,
            }],
        };
        assert_eq!(
            fault(a, b, &touch([Place::OnVertex(v), Place::OnVertex(v)])),
            None
        );
        assert_eq!(
            fault(a, b, &touch([Place::OnVertex(v), Place::OnVertex(w)])),
            Some(Fault::FacesCross { a, b })
        );
        assert_eq!(
            fault(a, b, &touch([Place::OnEdge(e), Place::Inside])),
            Some(Fault::FacesCross { a, b })
        );
    }

    /// A unit cube by [`polyhedron`], its faces bottom, top, then the
    /// sides, and its vertices in the order given.
    fn unit_cube() -> Body {
        let p = |x: f64, y: f64, z: f64| Point3::new(x, y, z);
        polyhedron(
            &[
                p(0.0, 0.0, 0.0),
                p(1.0, 0.0, 0.0),
                p(1.0, 1.0, 0.0),
                p(0.0, 1.0, 0.0),
                p(0.0, 0.0, 1.0),
                p(1.0, 0.0, 1.0),
                p(1.0, 1.0, 1.0),
                p(0.0, 1.0, 1.0),
            ],
            &[
                &[0, 3, 2, 1],
                &[4, 5, 6, 7],
                &[0, 1, 5, 4],
                &[1, 2, 6, 5],
                &[2, 3, 7, 6],
                &[3, 0, 4, 7],
            ],
        )
    }

    /// #1428: a stretch placed by its middle inside a face but running out
    /// of it uncut (AAVID 573300's grazing corner) is cut where it leaves,
    /// and only its part inside is kept; a stretch inside throughout comes
    /// back as it was.
    #[test]
    fn a_stretch_leaving_a_face_is_cut_where_it_leaves() {
        use crate::geom::{Curve, Curve2, Line, Line2, Point2};
        use crate::intersect::Stretch;
        let body = unit_cube();
        let top = body.faces().nth(1).unwrap();
        let surface = &body.surfaces[body.faces[top].surface];
        let uv = |p: Point3| {
            let (u, v) = surface.project(p).param;
            Point2::new(u, v)
        };
        let stretch = |x0: f64, x1: f64| {
            let o = Point3::new(0.0, 0.5, 1.0);
            let line = Line::new(o, Vector3::new(1.0, 0.0, 0.0)).unwrap();
            let pc =
                Curve2::Line2(Line2::new(uv(o), uv(Point3::new(1.0, 0.5, 1.0)) - uv(o)).unwrap());
            Stretch {
                curve: Curve::Line(line),
                range: [x0, x1],
                tangent: false,
                tolerance: 1e-9,
                pcurves: [(pc.clone(), [0.0, 1.0]), (pc, [0.0, 1.0])],
                places: [Place::Inside; 2],
                ends: [0.0; 2],
                unsampled: false,
            }
        };
        let inside = stretch(0.2, 0.8);
        assert_eq!(
            left_where_it_leaves(&body, [top, top], inside.clone()),
            vec![inside]
        );
        let parts = left_where_it_leaves(&body, [top, top], stretch(0.2, 1.1));
        assert_eq!(parts.len(), 1, "{parts:?}");
        // Within the edge's tolerance (1e-8) a point is on the edge, not outside.
        assert!(
            (parts[0].range[1] - 1.0).abs() <= 2e-8,
            "{:?}",
            parts[0].range
        );
        assert_eq!(parts[0].places, [Place::Inside; 2]);
    }

    /// Faces that share no vertex are never apart by their own edges: the
    /// certificate needs the vertices its balls are round, and leaves
    /// every other pair to the trace's verdict.
    #[test]
    fn faces_sharing_no_vertex_are_not_apart_by_their_own_edges() {
        let body = unit_cube();
        let faces: Vec<FaceId> = body.faces().collect();
        // unmetered: a test of a pair that settles at once
        let m = Meter::free();
        assert!(!apart_by_own_edges(
            &body,
            faces[0],
            faces[1],
            BESIDE_CELLS,
            &m
        ));
    }

    /// #699: a pair of NIST FTC 06 (public domain) sharing vertices but no
    /// edge, one running along the other's surface on edges of its own,
    /// cut out with its neighbours: certified apart by its own edges under
    /// the early part limit, as `pair` tries it before any trace. (The
    /// pair also settles without it, so only a direct call guards it.)
    #[test]
    fn ftc_06s_pair_is_apart_by_its_own_edges() {
        let bytes = include_bytes!("../../tests/data/nist_ftc_06_own_edges.body");
        let body = crate::codec::decode_body(bytes).unwrap();
        let named = |x: u128| {
            body.faces()
                .find(|&f| body.faces[f].name == crate::name::Name::from_u128(x))
                .unwrap()
        };
        let a = named(0x7b2586879979b26530861000327e987d);
        let b = named(0xd55555ed5c3e772b47b10456d3f365d8);
        // unmetered: a test of one pair
        let m = Meter::free();
        assert!(apart_by_own_edges(&body, a, b, EARLY_VERTICES, &m));
        assert!(apart_by_own_edges(&body, b, a, EARLY_VERTICES, &m));
        assert_eq!(pair(&body, a, b, &m), None);
    }

    /// #2449: a formed offset's ramp, its rounded corners of 3.9 mm on
    /// sides 8 mm apart leaving 0.2 mm between them. Its rings of narrow
    /// faces meet at vertices they share, near tangent there: each pair
    /// is settled by the cheap certificates (the faces' own edges, the
    /// cubes round their vertices) before the searches apart that fail on
    /// them after their whole limits. The verdict is the same either way;
    /// the units are not.
    #[test]
    #[cfg_attr(debug_assertions, ignore = "release only")]
    fn an_offsets_near_tangent_corners_are_settled_cheaply_first() {
        use crate::geom::{Circle2, Curve2, Frame, Frame2, Line2, Point2, Vector2};
        use crate::sheet_metal::{FormShape, FormSpec, form_tools};
        use crate::sweep::{Segment, SegmentKey};
        use core::f64::consts::FRAC_PI_2;
        let (w, h, r) = (25e-3, 8e-3, 3.9e-3);
        let line = |k: u128, a: Point2, b: Point2| Segment {
            key: SegmentKey(k),
            curve: Curve2::Line2(Line2::through(a, b).unwrap()),
            t0: 0.0,
            t1: a.distance(b),
        };
        let turn = |k: u128, c: Point2, x: f64, y: f64| Segment {
            key: SegmentKey(k),
            curve: Curve2::Circle2(
                Circle2::new(Frame2::new(c, Vector2::new(x, y), true).unwrap(), r).unwrap(),
            ),
            t0: 0.0,
            t1: FRAC_PI_2,
        };
        let p = Point2::new;
        let spec = FormSpec {
            key: crate::name::Name::from_u128(5),
            frame: Frame::new(
                Point3::new(0.0, 0.0, 0.8e-3),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
            up: false,
            shape: FormShape::Offset {
                height: 1e-3,
                run: 1e-3 / crate::math::tan(core::f64::consts::FRAC_PI_3),
            },
            radius: 0.5e-3,
            chain: vec![
                line(10, p(r, 0.0), p(w - r, 0.0)),
                turn(11, p(w - r, r), 0.0, -1.0),
                line(12, p(w, r), p(w, h - r)),
                turn(13, p(w - r, h - r), 1.0, 0.0),
                line(14, p(w - r, h), p(r, h)),
                turn(15, p(r, h - r), 0.0, 1.0),
                line(16, p(0.0, h - r), p(0.0, r)),
                turn(17, p(r, r), -1.0, 0.0),
            ],
            open: vec![],
        };
        let (piece, _, _) = form_tools(&spec, 0.8e-3).unwrap();
        let work = crate::work::Work::unlimited();
        let faults = crate::check::check_intersections_with(&piece, &work).unwrap();
        assert_eq!(faults, vec![]);
        // 319,319; 738,425 with the searches first.
        assert!(work.spent() < 400_000, "{} units", work.spent());
    }

    /// The bottom's edges kept off the top face: certified under no limit,
    /// and stopped at once by a cancel or a spent budget, with no piece
    /// searched past the halt.
    #[test]
    fn a_halt_stops_the_search_along_edges() {
        use crate::work::Work;
        use std::sync::atomic::AtomicBool;
        let body = unit_cube();
        let on = |f: FaceId, z: f64| {
            body.face_loops(f).all(|l| {
                body.loop_fins(l).all(|fin| {
                    let e = &body.edges[body.fins[fin].edge];
                    (body.vertices[e.start].point.z - z).abs() < 1e-12
                })
            })
        };
        let top = body.faces().find(|&f| on(f, 1.0)).unwrap();
        let bottom = body.faces().find(|&f| on(f, 0.0)).unwrap();
        let edges: Vec<EdgeId> = body
            .face_loops(bottom)
            .flat_map(|l| {
                body.loop_fins(l)
                    .map(|fin| body.fins[fin].edge)
                    .collect::<Vec<_>>()
            })
            .collect();
        let w = Work::unlimited();
        let m = Meter::new(&w);
        assert!(face_off_edges(&body, top, &edges, &[], 0.1, 0.2, &m));
        let full = m.spent();
        assert!(full >= edges.len() as u64, "{full}");
        // Cancelled before it starts.
        let flag = AtomicBool::new(true);
        let w = Work::unlimited().with_cancel(&flag);
        let m = Meter::new(&w);
        assert!(!face_off_edges(&body, top, &edges, &[], 0.1, 0.2, &m));
        assert!(m.halted());
        assert_eq!(m.spent(), 1);
        // A budget of one piece.
        let w = Work::unlimited().with_budget(1);
        let m = Meter::new(&w);
        assert!(!face_off_edges(&body, top, &edges, &[], 0.1, 0.2, &m));
        assert!(m.halted());
        assert!(m.spent() < full, "{} of {full}", m.spent());
    }

    /// Several shared straight edges in one plane give its section plane
    /// (a cone's halves split along two generators, NIST CTC 02's AP242
    /// edition, #264); skew ones give none.
    #[test]
    fn coplanar_shared_lines_give_their_plane() {
        let body = unit_cube();
        // The edge between the cube's corners `p` and `q`.
        let edge = |p: [f64; 3], q: [f64; 3]| {
            let at = |v: VertexId, c: [f64; 3]| {
                body.vertices[v]
                    .point
                    .distance(Point3::new(c[0], c[1], c[2]))
                    < 1e-12
            };
            body.edges()
                .find(|&e| {
                    let x = &body.edges[e];
                    (at(x.start, p) && at(x.end, q)) || (at(x.start, q) && at(x.end, p))
                })
                .unwrap()
        };
        // The bottom's edges y = 0 and y = 1 lie in z = 0.
        let bottom = [
            edge([0.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
            edge([1.0, 1.0, 0.0], [0.0, 1.0, 0.0]),
        ];
        let plane = lines_plane(&body, &bottom).expect("a plane");
        let Surface::Plane(_) = &plane else {
            panic!("{plane:?}")
        };
        let f = plane.frame().unwrap();
        assert!(f.z().get().z.abs() > 1.0 - 1e-12);
        // The bottom's y = 0 edge and the top's x = 1 edge are skew.
        let skew = [
            edge([0.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
            edge([1.0, 0.0, 1.0], [1.0, 1.0, 1.0]),
        ];
        assert!(lines_plane(&body, &skew).is_none());
    }

    /// A prism over the triangle `(0, 0)`, `(1, 0)`, `(cos α, sin α)`, one
    /// tall: its two long sides from the apex cross at `α` along the apex
    /// edge.
    fn prism(angle: f64) -> Body {
        let (s, c) = crate::math::sin_cos(angle);
        let p = |x: f64, y: f64, z: f64| Point3::new(x, y, z);
        polyhedron(
            &[
                p(0.0, 0.0, 0.0),
                p(1.0, 0.0, 0.0),
                p(c, s, 0.0),
                p(0.0, 0.0, 1.0),
                p(1.0, 0.0, 1.0),
                p(c, s, 1.0),
            ],
            &[
                &[0, 2, 1],
                &[3, 4, 5],
                &[0, 1, 4, 3],
                &[1, 2, 5, 4],
                &[2, 0, 3, 5],
            ],
        )
    }

    /// Every pair of a prism's faces sharing an edge is certified by the
    /// crossing certificate at 90° and at 10° (#303): planes don't bend,
    /// so any angle above zero gives a strip.
    #[test]
    fn faces_crossing_at_an_edge_are_certified_beside_it() {
        // unmetered: a test, its fixtures small and bounded
        let m = Meter::free();
        for deg in [90.0f64, 10.0] {
            let body = prism(deg * core::f64::consts::PI / 180.0);
            let faces: Vec<FaceId> = body.faces().collect();
            let mut tried = 0;
            for (i, &a) in faces.iter().enumerate() {
                for &b in &faces[i + 1..] {
                    let shared = shared_edges(&body, a, b);
                    if shared.is_empty() {
                        continue;
                    }
                    tried += 1;
                    assert_eq!(
                        crossing_beside(&body, a, b, &shared, &m),
                        Some(None),
                        "{deg}°: {a:?} {b:?}"
                    );
                }
            }
            assert_eq!(tried, 9);
        }
    }

    /// `body` with every edge's tolerance loosened to `t`, so that
    /// [`crossing_beside`]'s strip, `sqrt(2 × size × 100 t)`, is wide and
    /// its edges need few pieces.
    fn loosened(mut body: Body, t: f64) -> Body {
        let t = crate::tol::Tolerance::new(t).unwrap();
        let edges: Vec<EdgeId> = body.edges().collect();
        for e in edges {
            body.edges[e].tolerance = t;
        }
        body
    }

    /// A curved face and a plane crossing at 90° along the circle they
    /// share, a cylinder's side and each cap, are certified beside it: the
    /// side's normal cones bend at `1 / r`, well under `sin θ / (4 (w +
    /// tol))`, and outside the strip the cap keeps off the cylinder.
    #[test]
    fn a_curved_face_crossing_at_an_edge_is_certified_beside_it() {
        // unmetered: a test, its fixtures small and bounded
        let m = Meter::free();
        let k = OpKey(1);
        let body = loosened(
            primitive::cylinder(k, 1.0, 2.0, &Rigid::IDENTITY)
                .unwrap()
                .0,
            1e-5,
        );
        let side = body
            .faces()
            .find(|&f| matches!(body.surfaces[body.faces[f].surface], Surface::Cylinder(_)))
            .unwrap();
        let mut tried = 0;
        for cap in body.faces().filter(|&f| f != side) {
            let shared = shared_edges(&body, side, cap);
            assert!(!shared.is_empty());
            tried += 1;
            assert_eq!(
                crossing_beside(&body, side, cap, &shared, &m),
                Some(None),
                "{cap:?}"
            );
        }
        assert_eq!(tried, 2);
    }

    /// A piece is certified by both faces' cones unless it lies within
    /// the touch reach of a shared vertex: a cylinder's side and cap
    /// (radius 1, bend 1, crossing at 90°) can't be certified at a strip
    /// of 0.5 (`4 K (w + tol) > sin θ`), so the edge is cut again until
    /// its pieces are (at 0.03125: the cones are hulls over boxes grown by
    /// `3 w`). Only the pieces round the seam's one vertex, within its
    /// reach, skip the cones.
    #[test]
    fn pieces_outside_the_reach_are_cut_until_certified() {
        // unmetered: a test, its fixtures small and bounded
        let m = Meter::free();
        let body = loosened(
            primitive::cylinder(OpKey(1), 1.0, 2.0, &Rigid::IDENTITY)
                .unwrap()
                .0,
            1e-5,
        );
        let side = body
            .faces()
            .find(|&f| matches!(body.surfaces[body.faces[f].surface], Surface::Cylinder(_)))
            .unwrap();
        let cap = body.faces().find(|&f| f != side).unwrap();
        let shared = shared_edges(&body, side, cap);
        let tol = slack(&body, side).max(slack(&body, cap));
        let (pieces, w) = crossing_pieces(&body, side, cap, &shared, 0.5, tol, &m).unwrap();
        assert!(w < 0.5, "{w}");
        assert!(pieces.len() > 8, "{}", pieces.len());
    }

    /// A piece is taken as a touch only when its box grown by its whole
    /// strip lies wholly within the touch reach of a shared vertex: the
    /// trace leaves out its box grown by half the strip, and the searches
    /// the final strip, no wider, so never a region reaching past the
    /// reach, where nothing certifies it (#1553's review, rounds 1 and 2).
    /// A piece well inside the cube of half the reach, as
    /// `outside_vertices` takes it, but on a wide strip, would reach past.
    #[test]
    fn a_vertex_piece_is_left_out_only_within_reach() {
        let q = Point3::new(1.0, 2.0, 3.0);
        let reach = 1e-6;
        let tol = reach / TOUCH;
        let at = |d: f64, s: f64| {
            Box3::new(
                Point3::new(q.x + d - s, q.y - s, q.z - s),
                Point3::new(q.x + d + s, q.y + s, q.z + s),
            )
        };
        // Inside the half-reach cube, strip a tenth of the reach: within.
        let small = reach_box(&at(0.0, 0.1 * reach), 0.1 * reach, tol, &[q], reach).unwrap();
        assert_eq!(small, at(0.0, 0.1 * reach).grow(0.05 * reach));
        // Inside the half-reach cube, but a strip of the reach itself: the
        // grown box reaches past, so no touch.
        assert_eq!(
            reach_box(&at(0.0, 0.2 * reach), reach, tol, &[q], reach),
            None
        );
        // A point box at the vertex, strip 1.1 reach: grown by half the
        // strip it lies within the reach (√3 × 0.55 ≈ 0.95), but the strip
        // runs to 1.1 reach from the vertex along an axis, past it.
        assert_eq!(
            reach_box(&at(0.0, 0.0), 1.1 * reach, tol, &[q], reach),
            None
        );
        // A point box at the vertex, strip just under reach / √3: grown by
        // the strip alone its corners are within the reach, but the rails
        // the strip is measured from lie up to `tol` off the edge, so the
        // strip runs to `√3 (w + tol)`, past it (round 3).
        let w = 0.999 * reach / 3f64.sqrt();
        assert!(at(0.0, 0.0).grow(w).max().distance(q) <= reach);
        assert_eq!(reach_box(&at(0.0, 0.0), w, tol, &[q], reach), None);
        // Far from the vertex: no touch.
        assert_eq!(
            reach_box(&at(3.0 * reach, 0.1 * reach), 0.1 * reach, tol, &[q], reach),
            None
        );
        // Whatever it gives lies within the reach, every corner.
        for k in 0..40 {
            let d = reach * f64::from(k) / 40.0;
            for w in [0.01, 0.1, 0.5].map(|f| f * reach) {
                if let Some(b) = reach_box(&at(d, w / 2.0), w, tol, &[q], reach) {
                    assert_eq!(b, at(d, w / 2.0).grow(w / 2.0));
                    let strip = at(d, w / 2.0).grow(w + tol);
                    let (lo, hi) = (strip.min(), strip.max());
                    for c in [lo.x, hi.x] {
                        for e in [lo.y, hi.y] {
                            for f in [lo.z, hi.z] {
                                assert!(Point3::new(c, e, f).distance(q) <= reach);
                            }
                        }
                    }
                }
            }
        }
    }

    /// Faces sharing an edge that also cross well outside the strip: two
    /// notched planar faces, one in `z = 0` and one in `y = 0`, sharing
    /// the edge from `(0, 0, 0)` to `(1, 0, 0)` and both holding the line
    /// past their notches, from `x = 2` to `3`, where they cross. The
    /// certificate holds beside the edge (planes don't bend) and
    /// `face_beside` fails, so the pair is traced over its region less the
    /// pieces' boxes, which finds the crossing: `FacesCross`, never clean.
    #[test]
    fn a_crossing_outside_the_strip_is_traced() {
        // unmetered: a test, its fixtures small and bounded
        let m = Meter::free();
        let p = |x: f64, y: f64, z: f64| Point3::new(x, y, z);
        let body = loosened(
            polyhedron(
                &[
                    p(0.0, 0.0, 0.0),
                    p(1.0, 0.0, 0.0),
                    // The face in z = 0.
                    p(1.0, 0.5, 0.0),
                    p(2.0, 0.5, 0.0),
                    p(2.0, -1.0, 0.0),
                    p(3.0, -1.0, 0.0),
                    p(3.0, 1.0, 0.0),
                    p(0.0, 1.0, 0.0),
                    // The face in y = 0.
                    p(0.0, 0.0, 1.0),
                    p(3.0, 0.0, 1.0),
                    p(3.0, 0.0, -1.0),
                    p(2.0, 0.0, -1.0),
                    p(2.0, 0.0, 0.5),
                    p(1.0, 0.0, 0.5),
                ],
                &[&[0, 1, 2, 3, 4, 5, 6, 7], &[1, 0, 8, 9, 10, 11, 12, 13]],
            ),
            1e-4,
        );
        let faces: Vec<FaceId> = body.faces().collect();
        let (a, b) = (faces[0], faces[1]);
        let shared = shared_edges(&body, a, b);
        assert_eq!(shared.len(), 1);
        let found = crossing_beside(&body, a, b, &shared, &m);
        assert!(
            matches!(found, Some(Some(Fault::FacesCross { .. }))),
            "{found:?}"
        );
    }

    /// #264: NIST CTC 02's AP242 cylinder and cone (public domain), tangent
    /// at the one vertex they share, cut out with their neighbours. The
    /// contact is a certified saddle at every radius from 1.4 mm down
    /// (ryukei 18.A found it so to 1.4 nm): the surfaces cross along two
    /// curves through the vertex, so design 551's certificate of a definite
    /// contact can't settle the pair. Ryukei 30.A's cover does
    /// (`the_cover_settles_ctc_02s_pair_under_its_cap`).
    #[test]
    fn ctc_02s_pair_is_a_saddle_tangent_contact() {
        use crate::intersect::{Tangency, tangency};
        let bytes = include_bytes!("../../tests/data/nist_ctc_02_tangent_vertex.body");
        let body = crate::codec::decode_body(bytes).unwrap();
        let named = |x: u128| {
            body.faces()
                .find(|&f| body.faces[f].name == crate::name::Name::from_u128(x))
                .unwrap()
        };
        let a = named(0x03fb1a8c5bb71be1bd31f756f6eb7ec3);
        let b = named(0xa6571fb65f4e1ff5d03edcaaa985a9bd);
        // unmetered: a test, its fixtures small and bounded
        let m = Meter::free();
        let v = shared_vertices(&body, a, b);
        assert_eq!(v.len(), 1);
        assert!(shared_edges(&body, a, b).is_empty());
        let p = body.vertices[v[0]].point;
        let surface = |f: FaceId| &body.surfaces[body.faces[f].surface];
        let size = {
            let bx = face_box(&body, a).union(&face_box(&body, b));
            (bx.max() - bx.min()).length()
        };
        // From 1.4 mm (size / 64) down, certified indefinite both ways.
        for k in 3..9u32 {
            let radius = size / f64::from(8u32 << k);
            let found =
                [(a, b), (b, a)].map(|(x, y)| tangency(surface(x), surface(y), p, radius, &m));
            assert_eq!(found, [Tangency::Saddle; 2], "radius {radius:e}");
        }
    }

    /// #1697's twin: CTC 02's tangent-vertex body with the cylinder face
    /// (its surface, its edges' curves and their vertices) turned by `deg`
    /// about the line through the shared vertex along the cone's normal
    /// there. The vertex stays put and the surfaces stay tangent at it;
    /// the cone and the turned cylinder then cross inside both faces from
    /// the reach (0.508 mm) out to 6.8 mm of the vertex. The body, the
    /// cone face and the cylinder face.
    fn turned_twin(deg: f64) -> (Body, FaceId, FaceId) {
        use crate::geom::Rigid;
        let bytes = include_bytes!("../../tests/data/nist_ctc_02_tangent_vertex.body");
        let mut body = crate::codec::decode_body(bytes).unwrap();
        let named = |b: &Body, x: u128| {
            b.faces()
                .find(|&f| b.faces[f].name == crate::name::Name::from_u128(x))
                .unwrap()
        };
        let a = named(&body, 0x03fb1a8c5bb71be1bd31f756f6eb7ec3);
        let b = named(&body, 0xa6571fb65f4e1ff5d03edcaaa985a9bd);
        let p = body.vertices[shared_vertices(&body, a, b)[0]].point;
        let sa = &body.surfaces[body.faces[a].surface];
        let (u, w) = sa.project(p).param;
        let n = sa.normal(u, w).unwrap();
        let angle = deg * core::f64::consts::PI / 180.0;
        let turn = Rigid::translation(p.to_vector())
            .then_after(&Rigid::rotation(n, angle))
            .then_after(&Rigid::translation(-p.to_vector()));
        let s = body.faces[b].surface;
        body.surfaces[s] = body.surfaces[s].transformed(&turn);
        let edges: Vec<_> = body
            .face_loops(b)
            .flat_map(|l| {
                body.loop_fins(l)
                    .map(|fin| body.fins[fin].edge)
                    .collect::<Vec<_>>()
            })
            .collect();
        let mut curves = std::collections::BTreeSet::new();
        let mut vertices = std::collections::BTreeSet::new();
        for &e in &edges {
            curves.insert(body.edges[e].curve);
            vertices.insert(body.edges[e].start);
            vertices.insert(body.edges[e].end);
        }
        for c in curves {
            body.curves[c] = body.curves[c].transformed(&turn);
        }
        for v in vertices {
            body.vertices[v].point = turn.apply_point(body.vertices[v].point);
        }
        (body, a, b)
    }

    /// A plate with half a torus sunk in its top, the groove 2 to 4 mm
    /// from its axis, and a bore `r` mm in radius beside it whose rim goes
    /// 1 nm over the groove's outer (or inner) rim at the groove's seam.
    /// Then the bore's side, with its edges and every vertex of theirs but
    /// the one the two rims touch at, moved by `turn` about that vertex and
    /// `deeper` metres further into the groove. The body and both faces.
    fn bore_by_groove(r: f64, outer: bool, turn: f64, deeper: f64) -> (Body, FaceId, FaceId) {
        use crate::boolean::{BooleanOp, Tool, ToolKey, boolean};
        use crate::geom::{Rigid, UnitVector3};
        let mm = 1e-3;
        let at = |x: f64, y: f64, z: f64| Rigid::translation(Vector3::new(x, y, z) * mm);
        let less = |body: &Body, tool: &Body| {
            let tool = Tool {
                key: ToolKey(1),
                body: tool,
                place: Rigid::IDENTITY,
            };
            let op = BooleanOp::Subtract;
            boolean(OpKey(9), op, body, &[tool]).unwrap().0
        };
        let corner = at(-12.0, -12.0, 0.0);
        let block = primitive::block(OpKey(1), 24.0 * mm, 24.0 * mm, 4.0 * mm, &corner);
        let ring = primitive::torus(OpKey(2), 3.0 * mm, mm, &at(0.0, 0.0, 4.0)).unwrap();
        let plate = less(&block.unwrap().0, &ring.0);
        let (rim, out) = if outer { (4.0, 1.0) } else { (2.0, -1.0) };
        let x = rim + out * (r - 1e-6);
        let rod = primitive::cylinder(OpKey(3), r * mm, 3.0 * mm, &at(x, 0.0, 3.0)).unwrap();
        let mut body = less(&plate, &rod.0);
        let of = |body: &Body, want: fn(&Surface) -> bool| {
            let mut all = body.faces();
            all.find(|&f| want(&body.surfaces[body.faces[f].surface]))
                .unwrap()
        };
        let side = of(&body, |s| matches!(s, Surface::Cylinder(_)));
        let groove = of(&body, |s| matches!(s, Surface::Torus(_)));
        let [v] = shared_vertices(&body, side, groove)[..] else {
            panic!("the rims touch at one vertex");
        };
        let p = body.vertices[v].point.to_vector();
        let tilt = Rigid::rotation(
            UnitVector3::exact(Vector3::new(0.0, 1.0, 0.0)).unwrap(),
            turn,
        );
        let moved = Rigid::translation(p + Vector3::new(-out * deeper, 0.0, 0.0))
            .then_after(&tilt)
            .then_after(&Rigid::translation(-p));
        let s = body.faces[side].surface;
        body.surfaces[s] = body.surfaces[s].transformed(&moved);
        let edges: std::collections::BTreeSet<EdgeId> = body
            .face_loops(side)
            .flat_map(|l| body.loop_fins(l))
            .map(|fin| body.fins[fin].edge)
            .collect();
        let mut vertices = std::collections::BTreeSet::new();
        for e in edges {
            let c = body.edges[e].curve;
            body.curves[c] = body.curves[c].transformed(&moved);
            vertices.extend([body.edges[e].start, body.edges[e].end]);
        }
        vertices.remove(&v);
        for v in vertices {
            body.vertices[v].point = moved.apply_point(body.vertices[v].point);
        }
        (body, side, groove)
    }

    /// Two rims touching a nanometre across each other overlap in a lens
    /// that goes further than the touch rule's reach but no deeper than the
    /// resolution: a touch (#2942). Moved deeper than the resolution, by as
    /// little as 2 nm, or turned about the touching point, it is reported.
    #[test]
    fn a_lens_at_a_shared_vertex_is_a_touch_up_to_the_resolution() {
        // unmetered: a test, its fixtures small and bounded
        let m = Meter::free();
        let nm = 1e-9;
        for (r, outer) in [
            (0.3, true),
            (0.5, true),
            (1.0, true),
            (0.3, false),
            (0.5, false),
        ] {
            let fault = |turn: f64, deeper: f64| {
                let (body, a, b) = bore_by_groove(r, outer, turn, deeper);
                pair(&body, a, b, &m)
            };
            let case = format!("{r} {outer}");
            for deeper in [0.0, 1.0 * nm, 2.0 * nm] {
                assert_eq!(fault(0.0, deeper), None, "{case}: {deeper:e} deeper");
            }
            for deeper in [10.0, 12.0, 20.0, 50.0, 1000.0] {
                let found = fault(0.0, deeper * nm);
                assert!(found.is_some(), "{case}: {deeper} nm deeper is clean");
            }
            // Turned the way that takes the side across the groove's wall,
            // which curves from the inner rim faster than a small turn.
            let turns: &[f64] = if outer {
                &[0.5, 2.0, 20.0]
            } else {
                &[-5.0, -20.0]
            };
            for deg in turns {
                let found = fault(deg * core::f64::consts::PI / 180.0, 0.0);
                assert!(found.is_some(), "{case}: turned {deg}° is clean");
            }
        }
    }

    /// The bound itself, either side of the resolution: a plate's top 9 nm
    /// over another's plane is within it, 11 nm is not.
    #[test]
    fn a_face_is_within_a_surface_by_its_distance() {
        use crate::geom::{Frame, Plane};
        // unmetered: a test, its fixtures small and bounded
        let m = Meter::free();
        let (block, _) = primitive::block(OpKey(1), 1e-2, 1e-2, 1e-2, &Rigid::IDENTITY).unwrap();
        let mut faces = block.faces();
        let top = faces.find(|&f| face_box(&block, f).min().z > 9e-3).unwrap();
        let bx = face_box(&block, top);
        let over = |h: f64| {
            let (x, z) = (Vector3::new(1.0, 0.0, 0.0), Vector3::new(0.0, 0.0, 1.0));
            let frame = Frame::new(Point3::new(0.0, 0.0, 1e-2 + h), z, x).unwrap();
            let plane = Surface::Plane(Plane::new(frame));
            face_within(&block, top, &plane, &bx, LINEAR_RESOLUTION, &m)
        };
        assert!(over(9e-9) && over(-9e-9));
        assert!(!over(1.1e-8) && !over(-1.1e-8));
    }

    /// #1697 (ryukei 38.A): a crossing inside both faces past the reach,
    /// within the tangent-wedge ball round their shared vertex, is no
    /// longer excused by the ball. At 120° to 165° the turned twin isn't
    /// clean (`FacesCross` or `CannotCheck`), and `apart_at_vertices`
    /// no longer certifies it; CTC 02 itself still checks clean.
    #[test]
    #[cfg_attr(debug_assertions, ignore = "release only")]
    fn a_crossing_inside_the_wedge_ball_is_not_excused() {
        let (body, a, b) = turned_twin(0.0);
        // unmetered: a test, its fixtures small and bounded
        let m = Meter::free();
        assert_eq!(pair(&body, a, b, &m), None, "CTC 02 itself");
        for deg in [120.0, 135.0, 150.0, 165.0] {
            let (body, a, b) = turned_twin(deg);
            assert!(
                !apart_at_vertices(&body, a, b, EARLY_VERTICES, &m),
                "{deg}°: apart by the wedge ball"
            );
            assert!(pair(&body, a, b, &m).is_some(), "{deg}°: clean");
        }
    }

    /// #1697's other side (ryukei 38.A, PR #2134): the pedestal of
    /// ryucad's `the_pedestals_sharp_opening_corners_take_a_uniform_pass`,
    /// the four faces round one vertex. Its bore's cylinder and a 1 mm
    /// fillet's pipe meet only there, opposite wedges with a face on each
    /// side between them, all four tangent to one plane at the vertex.
    /// The touch reach's ball alone leaves them uncertified either way;
    /// the strip's ball, where the other face itself keeps out of each
    /// part's box ([`Ball`]), certifies them apart, while the turned twin
    /// above stays caught.
    #[test]
    #[cfg_attr(debug_assertions, ignore = "release only")]
    fn the_pedestals_vertex_wedges_are_apart_by_the_other_face() {
        let bytes = include_bytes!("../../tests/data/ryucad_pedestal_vertex.body");
        let body = crate::codec::decode_body(bytes).unwrap();
        let named = |x: u128| {
            body.faces()
                .find(|&f| body.faces[f].name == crate::name::Name::from_u128(x))
                .unwrap()
        };
        let a = named(0x87d64783557732e246e9ee5d77f934df);
        let b = named(0xe17280d64646eb95809a82720f8f9428);
        let surface = |f: FaceId| &body.surfaces[body.faces[f].surface];
        let kinds = [surface(a), surface(b)].map(|s| match s {
            crate::geom::Surface::Cylinder(_) => "cylinder",
            crate::geom::Surface::Pipe(_) => "pipe",
            _ => "other",
        });
        assert!(
            kinds.contains(&"cylinder") && kinds.contains(&"pipe"),
            "{kinds:?}"
        );
        assert!(shared_edges(&body, a, b).is_empty());
        let shared = shared_vertices(&body, a, b);
        assert_eq!(shared.len(), 1);
        // unmetered: a test, its fixture small and bounded
        let m = Meter::free();
        let reach = TOUCH * slack(&body, a).max(slack(&body, b));
        let size = {
            let bx = face_box(&body, a).union(&face_box(&body, b));
            (bx.max() - bx.min()).length()
        };
        let strip = (2.0 * size * reach).sqrt();
        let touch = Ball {
            reach,
            off: None,
            rails: 0.0,
        };
        for (x, y) in [(a, b), (b, a)] {
            assert!(
                face_beside(
                    &body,
                    x,
                    surface(y),
                    &[],
                    &shared,
                    strip,
                    touch,
                    BESIDE_CELLS,
                    &m
                )
                .is_err(),
                "apart by the touch reach alone"
            );
        }
        assert!(apart_at_vertices(&body, a, b, EARLY_VERTICES, &m));
        assert_eq!(pair(&body, a, b, &m), None);
    }

    /// CTC 02's cylinder and cone (#264) with their parameters both ways,
    /// over the whole box they share and with no reach: every part
    /// settles, and each of the cover's four rules settles some, so a
    /// rule that never fires shows here (plan 30.A's mutations).
    #[test]
    #[cfg_attr(debug_assertions, ignore = "release only")]
    fn every_rule_of_the_cover_settles_parts_at_ctc_02s_vertex() {
        let bytes = include_bytes!("../../tests/data/nist_ctc_02_tangent_vertex.body");
        let body = crate::codec::decode_body(bytes).unwrap();
        let named = |x: u128| {
            body.faces()
                .find(|&f| body.faces[f].name == crate::name::Name::from_u128(x))
                .unwrap()
        };
        let a = named(0x03fb1a8c5bb71be1bd31f756f6eb7ec3);
        let b = named(0xa6571fb65f4e1ff5d03edcaaa985a9bd);
        let vertices = shared_vertices(&body, a, b);
        let tol = slack(&body, a).max(slack(&body, b));
        let (x, y) = (face_box(&body, a).grow(tol), face_box(&body, b).grow(tol));
        let region = Box3::new(x.min().max(y.min()), x.max().min(y.max()));
        for (p, q) in [(a, b), (b, a)] {
            // unmetered: a test, its fixture small and bounded
            let m = Meter::free();
            let c = crate::intersect::face_cover(
                &body,
                p,
                q,
                &[region],
                &vertices,
                0.0,
                crate::intersect::COVER_CELLS,
                &m,
            )
            .unwrap();
            assert!(c.apart > 0, "{p:?}: {c:?}");
            assert!(c.outside_a > 0, "{p:?}: {c:?}");
            assert!(c.outside_b > 0, "{p:?}: {c:?}");
            assert!(c.tube > 0, "{p:?}: {c:?}");
            assert_eq!(c.reach, 0, "{p:?}: {c:?}");
            assert!(c.parts <= 128, "{p:?}: {c:?}");
        }
    }
    /// #264's pair outside the vertex's touch cube: the boxes that trace
    /// give their meetings, and the ones whose traces fail come back
    /// (two at CTC 02's vertex, beside the fillet edges).
    #[test]
    #[cfg_attr(debug_assertions, ignore = "release only")]
    fn outside_vertices_returns_the_boxes_it_cannot_trace() {
        let bytes = include_bytes!("../../tests/data/nist_ctc_02_tangent_vertex.body");
        let body = crate::codec::decode_body(bytes).unwrap();
        let named = |x: u128| {
            body.faces()
                .find(|&f| body.faces[f].name == crate::name::Name::from_u128(x))
                .unwrap()
        };
        let a = named(0x03fb1a8c5bb71be1bd31f756f6eb7ec3);
        let b = named(0xa6571fb65f4e1ff5d03edcaaa985a9bd);
        // unmetered: a test, its fixture small and bounded
        let m = Meter::free();
        let (meet, failed) = outside_vertices(&body, a, b, &m).unwrap();
        assert!(matches!(meet, FaceMeet::Meet { .. }), "{meet:?}");
        assert_eq!(failed.len(), 2, "{failed:?}");
        let v = body.vertices[shared_vertices(&body, a, b)[0]].point;
        // Each failed box lies beside the vertex, within 3.4 mm of it.
        for bx in &failed {
            let near = v.distance(Point3::new(
                v.x.clamp(bx.min().x, bx.max().x),
                v.y.clamp(bx.min().y, bx.max().y),
                v.z.clamp(bx.min().z, bx.max().z),
            ));
            assert!(near < 3.4e-3, "{bx:?} is {near:e} from the vertex");
        }
    }
    /// #264's pair is settled by the cover over the boxes the trace
    /// can't, each face's cover under `COVER_UNITS`.
    #[test]
    #[cfg_attr(debug_assertions, ignore = "release only")]
    fn the_cover_settles_ctc_02s_pair_under_its_cap() {
        let bytes = include_bytes!("../../tests/data/nist_ctc_02_tangent_vertex.body");
        let body = crate::codec::decode_body(bytes).unwrap();
        let named = |x: u128| {
            body.faces()
                .find(|&f| body.faces[f].name == crate::name::Name::from_u128(x))
                .unwrap()
        };
        let a = named(0x03fb1a8c5bb71be1bd31f756f6eb7ec3);
        let b = named(0xa6571fb65f4e1ff5d03edcaaa985a9bd);
        // unmetered: a test, its fixture small and bounded
        let m = Meter::free();
        let (_, failed) = outside_vertices(&body, a, b, &m).unwrap();
        let before = m.spent();
        assert!(tangent_vertex_cover(&body, a, b, &failed, &m));
        assert!(m.spent() - before < COVER_UNITS, "{}", m.spent() - before);
        // unmetered: a test, its fixture small and bounded
        assert_eq!(pair(&body, a, b, &Meter::free()), None);
    }
    /// CTC 02's body with its cylinder face (`b`) turned by `deg` about
    /// the line through the shared vertex along the cone's (`a`'s) normal
    /// there: the cylinder's surface, every curve of its edges and every
    /// vertex of them, so the pair stays consistent (no edge but the vertex is
    /// shared, and the turn keeps the vertex) and tangent at the vertex.
    fn ctc_02_turned(deg: f64) -> (Body, FaceId, FaceId, crate::geom::Point3) {
        let bytes = include_bytes!("../../tests/data/nist_ctc_02_tangent_vertex.body");
        let mut body = crate::codec::decode_body(bytes).unwrap();
        let named = |b: &Body, x: u128| {
            b.faces()
                .find(|&f| b.faces[f].name == crate::name::Name::from_u128(x))
                .unwrap()
        };
        let a = named(&body, 0x03fb1a8c5bb71be1bd31f756f6eb7ec3);
        let b = named(&body, 0xa6571fb65f4e1ff5d03edcaaa985a9bd);
        let p = body.vertices[shared_vertices(&body, a, b)[0]].point;
        let sa = &body.surfaces[body.faces[a].surface];
        let (u, w) = sa.project(p).param;
        let n = sa.normal(u, w).unwrap();
        let turn = crate::geom::Rigid::translation(p.to_vector())
            .then_after(&crate::geom::Rigid::rotation(
                n,
                deg * core::f64::consts::PI / 180.0,
            ))
            .then_after(&crate::geom::Rigid::translation(-p.to_vector()));
        let sid = body.faces[b].surface;
        body.surfaces[sid] = body.surfaces[sid].transformed(&turn);
        let (mut curves, mut points) = (Vec::new(), Vec::new());
        for l in body.face_loops(b).collect::<Vec<_>>() {
            for fin in body.loop_fins(l).collect::<Vec<_>>() {
                let e = body.fins[fin].edge;
                curves.push(body.edges[e].curve);
                points.extend([body.edges[e].start, body.edges[e].end]);
            }
        }
        curves.sort();
        curves.dedup();
        points.sort();
        points.dedup();
        for c in curves {
            body.curves[c] = body.curves[c].transformed(&turn);
        }
        for x in points {
            body.vertices[x].point = turn.apply_point(body.vertices[x].point);
        }
        (body, a, b, p)
    }

    /// A point where `a`'s surface crosses `b`'s inside both faces and
    /// past the touch reach of `v`, independent of the check: circles on
    /// `a` round `v` from the reach to 8 mm, a quarter octave apart, 720
    /// samples each; where the offset from `b` along `b`'s normal changes
    /// sign it is bisected, and the crossing placed in both faces.
    fn crossing_witness(
        body: &Body,
        a: FaceId,
        b: FaceId,
        v: crate::geom::Point3,
    ) -> Option<crate::geom::Point3> {
        use crate::intersect::point_in_face;
        let sa = &body.surfaces[body.faces[a].surface];
        let sb = &body.surfaces[body.faces[b].surface];
        let reach = TOUCH * slack(body, a).max(slack(body, b));
        let side = |q: crate::geom::Point3| {
            let pr = sb.project(q);
            let (u, w) = pr.param;
            sb.normal(u, w)
                .map_or(f64::NAN, |n| (q - pr.point).dot(n.get()))
        };
        let (u0, v0) = sa.project(v).param;
        let ev = sa.eval(u0, v0);
        let (lu, lv) = (ev.du.length(), ev.dv.length());
        let tau = 2.0 * core::f64::consts::PI;
        let mut s = reach;
        while s <= 8e-3 {
            let at = |t: f64| {
                (
                    u0 + s * crate::math::cos(t) / lu,
                    v0 + s * crate::math::sin(t) / lv,
                )
            };
            let g = |t: f64| {
                let (u, w) = at(t);
                side(sa.point(u, w))
            };
            for k in 0..720u32 {
                let (mut t0, mut t1) = (tau * f64::from(k) / 720.0, tau * f64::from(k + 1) / 720.0);
                let mut g0 = g(t0);
                if (g0 * g(t1)).partial_cmp(&0.0) != Some(core::cmp::Ordering::Less) {
                    continue;
                }
                for _ in 0..60 {
                    let tm = (t0 + t1) / 2.0;
                    let gm = g(tm);
                    if gm * g0 <= 0.0 {
                        t1 = tm;
                    } else {
                        (t0, g0) = (tm, gm);
                    }
                }
                let (u, w) = at((t0 + t1) / 2.0);
                let q = sa.point(u, w);
                let (ub, wb) = sb.project(q).param;
                let inside = |f: FaceId, u: f64, w: f64| {
                    matches!(
                        point_in_face(body, f, crate::geom::Point2::new(u, w)),
                        Ok(Place::Inside)
                    )
                };
                if inside(a, u, w) && inside(b, ub, wb) && q.distance(v) > reach {
                    return Some(q);
                }
            }
            s *= crate::math::sqrt(core::f64::consts::SQRT_2);
        }
        None
    }

    /// Design 1454's twins (plan 30.A's departure 1): CTC 02's cylinder
    /// turned about the shared normal. Where the walk finds no crossing
    /// past the reach, the cover settles the pair (0°, 30°: `CannotCheck`
    /// on main). Where it finds one, the pair crosses: at 210° and 225°
    /// main's trace says so and still does; at 180° and 240° the trace
    /// fails and the cover refuses, so they stay `CannotCheck`. (120° to
    /// 165° are clean by `apart_at_vertices`' tangent-wedge ball before
    /// the cover runs, #1697.)
    #[test]
    #[cfg_attr(debug_assertions, ignore = "release only")]
    fn turned_twins_keep_their_crossings() {
        for (deg, crossing, want) in [
            (0.0, false, None),
            (30.0, false, None),
            (180.0, true, Some("CannotCheck")),
            (210.0, true, Some("FacesCross")),
            (225.0, true, Some("FacesCross")),
            (240.0, true, Some("CannotCheck")),
        ] {
            let (body, a, b, v) = ctc_02_turned(deg);
            assert_eq!(
                crossing_witness(&body, a, b, v).is_some(),
                crossing,
                "{deg}°: the walk"
            );
            // unmetered: a test, its fixture small and bounded
            let got = pair(&body, a, b, &Meter::free()).map(|f| match f {
                Fault::CannotCheck { .. } => "CannotCheck",
                Fault::FacesCross { .. } => "FacesCross",
                _ => "other",
            });
            assert_eq!(got, want, "{deg}°");
        }
    }
}
