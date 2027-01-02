//! Merging what a boolean leaves redundant.
//!
//! Two faces either side of an edge on the same surface (one surface, or
//! two that are coincident by the rule of [`crate::intersect`], with
//! outward normals that agree) become one by KEF; an edge left with the
//! same face on both sides of one loop goes by KEMR, and a lone vertex
//! left behind (one an operand didn't have) by KVR. Then a vertex between
//! exactly two edges on one curve goes by JEKV, the second edge first put
//! on the first's curve when they lie on coincident lines or circles.
//! Fins whose pcurves no longer fit their face get exact or fitted ones.
//! Candidates are taken in a fixed order (by entity), and every merge is
//! recorded so names can follow it. What an operand had and the boolean
//! left as it was (an edge between two of its faces, a vertex between two
//! of its edges) is never merged, whatever it lies on: a body read from a
//! file may hold faces on one surface either side of an edge, and they
//! keep their names (issue #204).

use super::Fail;
use super::table::{GeId, GvId};
use crate::euler;
use crate::geom::{Curve, Point2, Surface};
use crate::name::OpKey;
use crate::tol::{ANGULAR_RESOLUTION, LINEAR_RESOLUTION, Tolerance};
use crate::topo::{Body, EdgeId, FaceId, Pcurve, Sense, VertexId};
use crate::work::Meter;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// What each surviving entity stands for: kept pieces, global edges,
/// global vertices.
#[derive(Clone, Debug, Default)]
pub(crate) struct Sources {
    pub(crate) faces: BTreeMap<FaceId, Vec<usize>>,
    pub(crate) edges: BTreeMap<EdgeId, Vec<GeId>>,
    pub(crate) vertices: BTreeMap<VertexId, GvId>,
}

/// What merging leaves alone: what the operands had as it was.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Keep<'a> {
    /// Lone vertices that are an operand's own (a cone's apex).
    pub(crate) lone: &'a BTreeSet<VertexId>,
    /// Edges an operand had between faces it had, whatever surfaces they
    /// lie on.
    pub(crate) edges: &'a BTreeSet<EdgeId>,
    /// Vertices an operand had between two edges, whatever curves they
    /// lie on.
    pub(crate) vertices: &'a BTreeSet<VertexId>,
}

/// Merges `body` in place, keeping `sources` up to date, and leaving
/// alone what `keep` names.
pub(crate) fn merge(
    body: &mut Body,
    sources: &mut Sources,
    keep: Keep,
    keys: &mut dyn FnMut() -> OpKey,
    m: &Meter,
) -> Result<(), Fail> {
    let topo = |_| Fail::Inconsistent;
    // Faces on one surface.
    loop {
        let mut done = true;
        let edges: Vec<EdgeId> = body.edges().collect();
        for e in edges {
            if body.edge(e).is_none() || keep.edges.contains(&e) {
                continue;
            }
            let fins: Vec<_> = body.edge_fins(e).collect();
            let [a, b] = fins[..] else { continue };
            let fa = body
                .loop_(body.fin(a).expect("live").loop_)
                .expect("live")
                .face;
            let fb = body
                .loop_(body.fin(b).expect("live").loop_)
                .expect("live")
                .face;
            if fa == fb || !same_surface(body, fa, fb) {
                continue;
            }
            let (keep, gone) = (fa.min(fb), fa.max(fb));
            // The merged face goes on a surface holding both faces: the
            // kept face's, the other's, or the plane two flat splines lie
            // on; two splines that only overlap stay apart.
            let Some(onto) = merged_surface(body, keep, gone) else {
                continue;
            };
            euler::kef(body, keys(), e).map_err(topo)?;
            if let Some((surface, sense)) = onto {
                euler::set_surface(body, keep, surface, sense).map_err(topo)?;
            }
            let moved = sources.faces.remove(&gone).unwrap_or_default();
            sources.faces.entry(keep).or_default().extend(moved);
            sources.edges.remove(&e);
            done = false;
        }
        // An edge with one face on both sides, in one loop.
        let edges: Vec<EdgeId> = body.edges().collect();
        for e in edges {
            if body.edge(e).is_none() {
                continue;
            }
            let fins: Vec<_> = body.edge_fins(e).collect();
            let [a, b] = fins[..] else { continue };
            let (la, lb) = (
                body.fin(a).expect("live").loop_,
                body.fin(b).expect("live").loop_,
            );
            if la == lb {
                euler::kemr(body, e).map_err(topo)?;
                sources.edges.remove(&e);
                done = false;
                continue;
            }
            // Two loops of one face along the same edges, one fin of each
            // edge in each: a ring where a tool only touched a periodic
            // face all round, one closed edge or, where a tolerant twin's
            // vertices split it, several (#890). The second loop leaves as
            // a face of its own and the edge goes between them; the ring's
            // other edges then have one loop on both sides, and go by KEMR.
            let face = body.loop_(la).expect("live").face;
            let ring = |l| {
                let mut edges: Vec<EdgeId> = body
                    .loop_fins(l)
                    .map(|f| body.fin(f).expect("live").edge)
                    .collect();
                edges.sort_unstable();
                edges
            };
            let paired = |l| {
                body.loop_fins(l)
                    .all(|f| body.edge_fins(body.fin(f).expect("live").edge).count() == 2)
            };
            // A ring may also be part of the other loop: the loop runs
            // round the ring and, pinched at one of its vertices, round
            // more (#1031: a cone's rim all along a torus's inner equator,
            // and a block's corner on the rim, whose cut the torus face's
            // loop joins at the corner). The ring is the loop whose every
            // edge has its other fin in the other loop; it leaves as a
            // face of its own the same way, and the pinched loop's ring
            // edges then go by KEMR.
            let within = |l, other| {
                let mut seen = BTreeSet::new();
                body.loop_fins(l).all(|f| {
                    let edge = body.fin(f).expect("live").edge;
                    let fins: Vec<_> = body.edge_fins(edge).collect();
                    seen.insert(edge)
                        && fins.len() == 2
                        && fins
                            .iter()
                            .any(|&g| g != f && body.fin(g).expect("live").loop_ == other)
                })
            };
            let same_face = body.loop_(lb).expect("live").face == face;
            let ring_loop = if same_face
                && paired(la)
                && ring(la) == ring(lb)
                && ring(la).windows(2).all(|w| w[0] != w[1])
            {
                Some(lb)
            } else if same_face && within(la, lb) {
                Some(la)
            } else if same_face && within(lb, la) {
                Some(lb)
            } else if same_face {
                // Two loops of one face that share an edge and are
                // neither a ring nor one inside the other: two pieces of
                // the face kept either side of an arc that only cut them,
                // walked as one face (#1836: a foot's patch beside the
                // bottom face, either side of the bore wall's run on). The
                // second leaves as a face of its own, and the edge between
                // them goes by KEF; their loops become one.
                Some(lb)
            } else {
                None
            };
            if let Some(ring_loop) = ring_loop {
                let m = euler::mfkrh(body, keys(), ring_loop).map_err(topo)?.0;
                let kept = euler::kef(body, keys(), e).map_err(topo)?.0.face;
                let gone = if kept == face { m.face } else { face };
                let moved = sources.faces.remove(&gone).unwrap_or_default();
                sources.faces.entry(kept).or_default().extend(moved);
                sources.edges.remove(&e);
                done = false;
            }
        }
        if done {
            break;
        }
    }
    // Lone vertices no operand had.
    let lone: Vec<_> = body
        .loops()
        .filter_map(|l| body.loop_(l).expect("live").vertex.map(|v| (l, v)))
        .collect();
    for (l, v) in lone {
        if keep.lone.contains(&v) {
            continue;
        }
        let face = body.loop_(l).expect("live").face;
        let alone = body.face_loops(face).count() == 1;
        let closed = body
            .surface(body.face(face).expect("live").surface)
            .expect("live")
            .closed_genus()
            .is_some();
        if alone && !closed {
            continue;
        }
        euler::kvr(body, l).map_err(topo)?;
        sources.vertices.remove(&v);
    }
    // Every fin needs a pcurve before vertices merge.
    fill(body, m)?;
    // Vertices between two edges on one curve.
    let vertices: Vec<VertexId> = body.vertices().collect();
    for v in vertices {
        if body.vertex(v).is_none() || keep.vertices.contains(&v) {
            continue;
        }
        let edges = body.vertex_edges(v);
        let [x, y] = edges[..] else { continue };
        let (ex, ey) = (body.edge(x).expect("live"), body.edge(y).expect("live"));
        // The edge ending at v, then the one starting there.
        let (e1, e2) = if ex.end == v && ey.start == v {
            (x, y)
        } else if ey.end == v && ex.start == v {
            (y, x)
        } else {
            continue;
        };
        if e1 == e2 || !onto(body, e1, e2)? {
            continue;
        }
        let (k, _) = euler::jekv(body, keys(), v).map_err(topo)?;
        let moved = sources.edges.remove(&e2).unwrap_or_default();
        sources.edges.entry(k.edge).or_default().extend(moved);
        sources.vertices.remove(&v);
    }
    fill(body, m)?;
    cover_ends(body)
}

/// Raises an edge's tolerance where a fin's pcurve puts its end farther
/// from its vertex than the tolerance and the resolution: a tolerant edge
/// beside an exact one ends at a vertex the edge's curve misses by its
/// tolerance and the pcurve's image by that and the curve's gap from the
/// surface (design 299). Where every end is within reach, as on every
/// exact body, nothing changes.
fn cover_ends(body: &mut Body) -> Result<(), Fail> {
    let edges: Vec<EdgeId> = body.edges().collect();
    for e in edges {
        let edge = body.edge(e).expect("live").clone();
        let mut needed = edge.tolerance.get();
        for fin in body.edge_fins(e) {
            let face = body
                .loop_(body.fin(fin).expect("live").loop_)
                .expect("live")
                .face;
            let surface = body
                .surface(body.face(face).expect("live").surface)
                .expect("live");
            for (t, v) in [(edge.interval[0], edge.start), (edge.interval[1], edge.end)] {
                let Some(uv) = body.fin_uv(fin, t) else {
                    continue;
                };
                let p = body.vertex(v).expect("live").point;
                let d = surface.point(uv.x, uv.y).distance(p);
                if d > edge.tolerance.get() + LINEAR_RESOLUTION {
                    needed = needed.max(d * 1.0001 + 1e-12);
                }
            }
        }
        if needed > edge.tolerance.get() {
            let t = Tolerance::new(needed).map_err(|_| Fail::Inconsistent)?;
            euler::set_edge_tolerance(body, e, t).map_err(|_| Fail::Inconsistent)?;
        }
    }
    Ok(())
}

/// Where the face `keep` goes when `gone` merges into it: `Some(None)` on
/// its own surface, `Some(Some((surface, sense)))` onto another (with the
/// sense that keeps its outward normal), `None` when no surface holds
/// both.
fn merged_surface(
    body: &mut Body,
    keep: FaceId,
    gone: FaceId,
) -> Option<Option<(crate::topo::SurfaceId, crate::topo::Sense)>> {
    let (fk, fg) = (
        body.face(keep).expect("live").clone(),
        body.face(gone).expect("live").clone(),
    );
    if fk.surface == fg.surface {
        return Some(None);
    }
    let (sk, sg) = (
        body.surface(fk.surface).expect("live").clone(),
        body.surface(fg.surface).expect("live").clone(),
    );
    match crate::intersect::covering(&sk, &sg) {
        Some(true) => Some(None),
        Some(false) => Some(Some((fg.surface, fg.sense))),
        None => {
            let plane = crate::intersect::common(&sk, &sg);
            if !matches!(plane, Surface::Plane(_)) {
                return None;
            }
            let same = crate::intersect::coincident(&sk, &plane)?;
            let sense = if same { fk.sense } else { fk.sense.flipped() };
            let id = body.add_surface(plane);
            Some(Some((id, sense)))
        }
    }
}

/// Whether two faces lie on one surface with outward normals that agree.
fn same_surface(body: &Body, a: FaceId, b: FaceId) -> bool {
    let (fa, fb) = (body.face(a).expect("live"), body.face(b).expect("live"));
    if fa.surface == fb.surface {
        return fa.sense == fb.sense;
    }
    let (sa, sb) = (
        body.surface(fa.surface).expect("live"),
        body.surface(fb.surface).expect("live"),
    );
    match crate::intersect::coincident(sa, sb) {
        Some(same) => same == (fa.sense == fb.sense),
        None => false,
    }
}

/// Puts edge `e2`, which starts where `e1` ends, on `e1`'s curve so JEKV
/// can join them: true when they are on one curve already, or on
/// coincident lines or circles running the same way.
fn onto(body: &mut Body, e1: EdgeId, e2: EdgeId) -> Result<bool, Fail> {
    let (x, y) = (
        body.edge(e1).expect("live").clone(),
        body.edge(e2).expect("live").clone(),
    );
    if x.curve == y.curve {
        if x.interval[1] != y.interval[0] {
            return Ok(false);
        }
        let whole = [x.interval[0], y.interval[1]];
        if x.start == y.end && !goes_round(body.curve(x.curve).expect("live"), whole) {
            return Ok(false);
        }
        return Ok(share_pcurves(body, e1, e2)? && cover_second(body, e1, e2)?);
    }
    let (cx, cy) = (
        body.curve(x.curve).expect("live").clone(),
        body.curve(y.curve).expect("live").clone(),
    );
    let tol = x.tolerance.get().max(y.tolerance.get());
    // How far e2's curve lies from e1's: a tolerant edge's line beside an
    // exact one (design 299).
    let mut apart = 0.0f64;
    let same_line_or_circle = match (&cx, &cy) {
        (Curve::Line(_), Curve::Line(_)) | (Curve::Circle(_), Curve::Circle(_)) => {
            let [t0, t1] = y.interval;
            let n = 4;
            (0..=n).all(|k| {
                let t = t0 + (t1 - t0) * f64::from(k) / f64::from(n);
                let d = cx.distance(cy.point(t));
                apart = apart.max(d);
                d <= tol
            }) && cx.eval(x.interval[1]).d1.dot(cy.eval(y.interval[0]).d1) > 0.0
        }
        _ => false,
    };
    if !same_line_or_circle {
        return Ok(false);
    }
    // e2 over the same stretch of e1's curve, starting exactly where e1
    // ends.
    let start = x.interval[1];
    let mut end = cx.project(cy.point(y.interval[1])).param;
    if let Some(p) = cx.period() {
        while end <= start {
            end += p;
        }
        while end > start + p {
            end -= p;
        }
    }
    if end <= start || (x.start == y.end && !goes_round(&cx, [x.interval[0], end])) {
        return Ok(false);
    }
    let saved = body.clone();
    euler::set_curve(body, e2, x.curve, [start, end]).map_err(|_| Fail::Inconsistent)?;
    if !share_pcurves(body, e1, e2)? {
        *body = saved;
        return Ok(false);
    }
    // On e1's curve, e2 is as far from its faces as its own tolerance and
    // the curves' distance, and JEKV keeps e1's tolerance for both: where
    // the curves really differ, both take what covers them. Curves within
    // the resolution (every exact body's) change nothing, unless e2 was
    // itself wider than e1: two pins over one place on a rim (#2946).
    if apart > LINEAR_RESOLUTION {
        let needed = x.tolerance.get().max(y.tolerance.get() + apart);
        let t = Tolerance::new(needed).map_err(|_| Fail::Inconsistent)?;
        euler::set_edge_tolerance(body, e1, t).map_err(|_| Fail::Inconsistent)?;
        euler::set_edge_tolerance(body, e2, t).map_err(|_| Fail::Inconsistent)?;
        return Ok(true);
    }
    cover_second(body, e1, e2)
}

/// Whether `range` is once round the closed `curve`: what an edge from a
/// vertex back to it runs along, and nothing less (`check`'s rule). Two
/// ends a vertex took in micrometres apart are no closed edge (#2939,
/// #2941).
pub(super) fn goes_round(curve: &Curve, range: [f64; 2]) -> bool {
    let [t0, t1] = range;
    match curve.period() {
        Some(p) => (t1 - t0 - p).abs() <= ANGULAR_RESOLUTION,
        None => {
            let [d0, d1] = curve.domain();
            curve.is_closed()
                && (t0 - d0).abs() <= ANGULAR_RESOLUTION
                && (t1 - d1).abs() <= ANGULAR_RESOLUTION
        }
    }
}

/// Gives `e1` the tolerance of `e2`, on the same curve, where `e2` lies
/// farther than `e1`'s from a face of theirs: JEKV keeps `e1`'s for both.
/// A pin's rim and a cone's within a few resolutions of each other are one
/// edge there, tolerant, beside an exact piece of the cone's rim (#2935).
/// Where `e1`'s covers both, nothing changes. Always true.
fn cover_second(body: &mut Body, e1: EdgeId, e2: EdgeId) -> Result<bool, Fail> {
    let (x, y) = (
        body.edge(e1).expect("live").clone(),
        body.edge(e2).expect("live").clone(),
    );
    if y.tolerance.get() <= x.tolerance.get() {
        return Ok(true);
    }
    let curve = body.curve(y.curve).expect("live");
    let off = body.edge_fins(e2).any(|f| {
        let face = body
            .loop_(body.fin(f).expect("live").loop_)
            .expect("live")
            .face;
        let surface = body
            .surface(body.face(face).expect("live").surface)
            .expect("live");
        (0..=16).any(|k| {
            let t = y.interval[0] + (y.interval[1] - y.interval[0]) * f64::from(k) / 16.0;
            surface.distance(curve.point(t)) > x.tolerance.get()
        })
    });
    if off {
        euler::set_edge_tolerance(body, e1, y.tolerance).map_err(|_| Fail::Inconsistent)?;
    }
    Ok(true)
}

/// Gives `e2`'s fins the pcurves of the fins of `e1` beside them, where
/// those fit `e2` too (same curve, same face), so JEKV can join them.
/// False, with nothing changed, when they don't.
fn share_pcurves(body: &mut Body, e1: EdgeId, e2: EdgeId) -> Result<bool, Fail> {
    if partners_agree(body, e1, e2) {
        return Ok(in_domain(body, e2));
    }
    let y = body.edge(e2).expect("live").clone();
    let curve = body.curve(y.curve).expect("live").clone();
    let mut changes = Vec::new();
    for g in body.edge_fins(e2).collect::<Vec<_>>() {
        let fin = body.fin(g).expect("live");
        let beside = match fin.sense {
            Sense::Forward => fin.prev,
            Sense::Reversed => fin.next,
        };
        let b = body.fin(beside).expect("live");
        if b.edge != e1 || b.sense != fin.sense {
            return Ok(false);
        }
        let Some(pc) = b.pcurve else {
            return Ok(false);
        };
        let face = body.loop_(fin.loop_).expect("live").face;
        let surface = body
            .surface(body.face(face).expect("live").surface)
            .expect("live");
        let c2 = body.curve2(pc.curve).expect("live");
        let [d0, d1] = c2.domain();
        let fits = (0..=8).all(|k| {
            let t = y.interval[0] + (y.interval[1] - y.interval[0]) * f64::from(k) / 8.0;
            let s = pc.param(t);
            let q = c2.point(s);
            s >= d0 - 1e-12
                && s <= d1 + 1e-12
                && within(surface, q)
                && surface.point(q.x, q.y).distance(curve.point(t)) <= y.tolerance.get()
        });
        if !fits {
            return Ok(false);
        }
        changes.push((g, pc));
    }
    for (g, pc) in changes {
        euler::set_pcurve(body, g, Some(pc)).map_err(|_| Fail::Inconsistent)?;
    }
    Ok(partners_agree(body, e1, e2))
}

/// Whether `q` lies in a surface's domain in each direction that isn't
/// periodic. A pcurve run on past a sphere's pole still maps onto the
/// sphere (over the pole, half a turn round), but no face's parameter
/// plane holds it: two edges either side of a pole can't be joined.
fn within(surface: &Surface, q: Point2) -> bool {
    let domain = surface.domain();
    let (pu, pv) = surface.periods();
    [(q.x, domain[0], pu), (q.y, domain[1], pv)]
        .into_iter()
        .all(|(x, [lo, hi], period)| {
            period.is_some() || {
                let slack = 1e-12 * lo.abs().max(hi.abs()).clamp(1.0, 1e6);
                x >= lo - slack && x <= hi + slack
            }
        })
}

/// Whether every fin of `e` keeps its pcurve within its face's surface's
/// domain (see [`within`]) all along.
fn in_domain(body: &Body, e: EdgeId) -> bool {
    let x = body.edge(e).expect("live");
    body.edge_fins(e).all(|g| {
        let fin = body.fin(g).expect("live");
        let Some(pc) = fin.pcurve else {
            return true;
        };
        let face = body.loop_(fin.loop_).expect("live").face;
        let surface = body
            .surface(body.face(face).expect("live").surface)
            .expect("live");
        let c2 = body.curve2(pc.curve).expect("live");
        (0..=8).all(|k| {
            let t = x.interval[0] + (x.interval[1] - x.interval[0]) * f64::from(k) / 8.0;
            within(surface, c2.point(pc.param(t)))
        })
    })
}

/// Whether every fin of `e2` has a fin of `e1` beside it with the same
/// sense and pcurve, as JEKV needs.
fn partners_agree(body: &Body, e1: EdgeId, e2: EdgeId) -> bool {
    body.edge_fins(e2).all(|g| {
        let fin = body.fin(g).expect("live");
        let beside = match fin.sense {
            Sense::Forward => fin.prev,
            Sense::Reversed => fin.next,
        };
        let b = body.fin(beside).expect("live");
        b.edge == e1 && b.sense == fin.sense && b.pcurve == fin.pcurve
    })
}

/// Gives every fin without a pcurve an exact one, or a fitted one whose
/// bound the edge's tolerance then covers.
fn fill(body: &mut Body, m: &Meter) -> Result<(), Fail> {
    let fins: Vec<_> = body
        .fins()
        .filter(|&f| body.fin(f).expect("live").pcurve.is_none())
        .collect();
    for f in fins {
        let fin = body.fin(f).expect("live");
        let e = fin.edge;
        let face = body.loop_(fin.loop_).expect("live").face;
        let edge = body.edge(e).expect("live").clone();
        let surface: Surface = body
            .surface(body.face(face).expect("live").surface)
            .expect("live")
            .clone();
        let curve = body.curve(edge.curve).expect("live").clone();
        let (c2, map) =
            match crate::pcurve::exact(&surface, &curve, edge.interval, edge.tolerance.get()) {
                Some(x) => x,
                None => {
                    let (n, bound) =
                        crate::intersect::fit_pcurve(&surface, &curve, edge.interval, m)
                            .or_else(|_| {
                                crate::intersect::fit_pcurve_tolerant(
                                    &surface,
                                    &curve,
                                    edge.interval,
                                    edge.tolerance.get(),
                                    m,
                                )
                            })
                            .map_err(|_| Fail::Inconsistent)?;
                    if bound > edge.tolerance.get() {
                        let t = Tolerance::new(bound.max(LINEAR_RESOLUTION))
                            .map_err(|_| Fail::Inconsistent)?;
                        euler::set_edge_tolerance(body, e, t).map_err(|_| Fail::Inconsistent)?;
                    }
                    (crate::geom::Curve2::Nurbs2(Arc::new(n)), [0.0, 1.0])
                }
            };
        let id = body.add_curve2(c2);
        euler::set_pcurve(body, f, Some(Pcurve { curve: id, map }))
            .map_err(|_| Fail::Inconsistent)?;
    }
    Ok(())
}
