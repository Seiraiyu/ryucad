//! A face's region in its scaled parameter plane: a constrained
//! triangulation of its loops with every triangle marked inside or
//! outside.
//!
//! Loops come from the edges' samples, inverted onto the face. In a
//! periodic direction they are unwrapped (each sample moved by whole
//! periods next to the one before), and the plane is cut at the seam into
//! one period, the rectangle the triangulation starts from: a loop is cut
//! at its samples on the seam (the edge stage put one at every crossing),
//! and each piece is shifted into the period. The rectangle's two seam
//! sides are the same curve on the surface, so their points come in pairs
//! that share one position. A side where the surface collapses to a point
//! (a pole, an apex) is a "pole" side whose points all share one position.
//! Any other side lies beyond the loops by a margin and is outside.
//!
//! A loop runs counterclockwise about the face's normal, so the face lies
//! on its left in the parameter plane when the face's normal is the
//! surface's natural one, and on its right otherwise. The triangles each
//! side of every loop segment are marked so, and the marks spread across
//! unfixed edges. A face with no loop of edges is inside everywhere.

use super::cdt::{Cdt, Crossing, NONE};
use super::edge::{EdgeSamples, unwrap};
use super::uv::{FaceGeom, U, V};
use crate::geom::Point2;
use crate::tol::TOUCH_TOLERANCE;
use crate::topo::{Body, EdgeId, Sense, VertexId};
use std::collections::{BTreeMap, VecDeque};

/// What a triangulation vertex's position is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Anchor {
    /// A body vertex.
    Vertex(VertexId),
    /// An inner sample of an edge, by index.
    Sample(EdgeId, u32),
    /// The surface at the vertex's parameters.
    Free,
}

/// What one side of the rectangle is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Side {
    /// Beyond the loops: no inside triangle touches it.
    Outside,
    /// A seam: the same curve as the opposite side.
    Seam,
    /// A collapsed row: every point on it is one point of the surface.
    Pole,
}

/// The face's region could not be built: its loops cross after
/// unwrapping, wind in a way the cut can't follow, or meet a fixed edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct BadDomain;

/// One loop point before unwrapping.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct LoopPoint {
    /// Canonical parameters on the face.
    pub(crate) uv: Point2,
    pub(crate) anchor: Anchor,
    /// The edge and parameters of the segment from this point to the
    /// next.
    pub(crate) seg: (EdgeId, f64, f64),
}

/// A face's loops of edges as points, and its lone vertices.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Loops {
    pub(crate) rings: Vec<Vec<LoopPoint>>,
    pub(crate) lone: Vec<(VertexId, Point2)>,
}

/// Collects a face's loops from its edges' samples.
pub(crate) fn gather(b: &Body, g: &FaceGeom, samples: &[Option<EdgeSamples>]) -> Loops {
    gather_with(b, g, samples, false).0
}

/// [`gather`], but at a tolerant vertex whose leaving edge's pcurve
/// starts further from it than the arriving edge's ends, the vertex takes
/// the arriving end (#483). For a face whose loops as gathered make no
/// region: `None` where no vertex moves.
pub(crate) fn gather_at_corners(
    b: &Body,
    g: &FaceGeom,
    samples: &[Option<EdgeSamples>],
) -> Option<Loops> {
    let (loops, moved) = gather_with(b, g, samples, true);
    moved.then_some(loops)
}

fn gather_with(
    b: &Body,
    g: &FaceGeom,
    samples: &[Option<EdgeSamples>],
    corners: bool,
) -> (Loops, bool) {
    let mut moved = false;
    let mut out = Loops::default();
    for l in b.face_loops(g.face) {
        if let Some(v) = b.loops[l].vertex {
            out.lone.push((g.canon(v), g.invert(b.vertices[v].point).0));
            continue;
        }
        let mut ring = Vec::new();
        // Each fin's first point in the ring, and its pcurve's end.
        let mut ends: Vec<(usize, Point2)> = Vec::new();
        for fin in b.loop_fins(l) {
            let e = b.fins[fin].edge;
            let s = samples[e.index()].as_ref().expect("sampled edge");
            let edge = &b.edges[e];
            let into_pole = into_pole(b, g, edge, s, s.uv_on(g.face).expect("edge on face"));
            let uv: &[Point2] = into_pole
                .as_deref()
                .unwrap_or(s.uv_on(g.face).expect("edge on face"));
            let n = s.params.len() - 1;
            let anchor = |k: usize| match k {
                0 => Anchor::Vertex(g.canon(edge.start)),
                k if k == n => Anchor::Vertex(g.canon(edge.end)),
                k => Anchor::Sample(e, k as u32),
            };
            let order: Vec<usize> = match b.fins[fin].sense {
                Sense::Forward => (0..=n).collect(),
                Sense::Reversed => (0..=n).rev().collect(),
            };
            ends.push((ring.len(), uv[*order.last().expect("two samples")]));
            for w in order.windows(2) {
                let at = match anchor(w[0]) {
                    Anchor::Vertex(v) => g.on_row(b, v, uv[w[0]]),
                    _ => uv[w[0]],
                };
                ring.push(LoopPoint {
                    uv: at,
                    anchor: anchor(w[0]),
                    seg: (e, s.params[w[0]], s.params[w[1]]),
                });
            }
        }
        // A vertex's parameters are its leaving edge's pcurve start. At a
        // tolerant vertex that pcurve may start microns off it while the
        // arriving edge's ends on it, whose samples then run past the
        // corner and cross the leaving edge's (#483): asked to, the vertex
        // takes the arriving pcurve's end there, the nearer to it on the
        // surface. Exact bodies' vertices never pass `TOUCH_TOLERANCE`.
        for j in 0..ends.len() {
            if !corners {
                break;
            }
            let (at, _) = ends[j];
            let (_, arriving) = ends[(j + ends.len() - 1) % ends.len()];
            let Anchor::Vertex(v) = ring[at].anchor else {
                continue;
            };
            let vertex = &b.vertices[v];
            if vertex.tolerance.get() <= TOUCH_TOLERANCE {
                continue;
            }
            let off = |uv: Point2| g.surface.point(uv.x, uv.y).distance(vertex.point);
            if off(arriving) + TOUCH_TOLERANCE < off(ring[at].uv) {
                ring[at].uv = arriving;
                moved = true;
            }
        }
        out.rings.push(ring);
    }
    in_order(&mut out);
    weld_pinches(b, g, &mut out);
    weld_coincident(b, g, &mut out);
    (out, moved)
}

/// Loops that touch where they reach one point through coincident
/// vertices ([`super::coincident`]), each now the vertex standing for
/// them: each edge's samples put the point a rounding apart, so the
/// segments leaving it (tangent arcs, #1253) could cross. A later visit
/// whose point, and whose way to the first visit (the parameters'
/// midpoint), lie within the resolution of the first visit's on the
/// surface takes its parameters, in [`in_order`]'s order; not across a
/// seam (the midpoint lies half a period away). Only vertices standing
/// for others are welded, so every other face meshes as before.
fn weld_coincident(b: &Body, g: &FaceGeom, loops: &mut Loops) {
    let Some(weld) = &g.weld else {
        return;
    };
    let standing: std::collections::BTreeSet<VertexId> = b
        .vertices()
        .filter(|&w| weld[w.index()] != w)
        .map(|w| weld[w.index()])
        .collect();
    let mut seen: BTreeMap<VertexId, Vec<Point2>> = BTreeMap::new();
    let reach = crate::tol::LINEAR_RESOLUTION;
    for ring in &mut loops.rings {
        for p in ring.iter_mut() {
            let Anchor::Vertex(v) = p.anchor else {
                continue;
            };
            if g.pole(p.uv).is_some() {
                continue;
            }
            if !standing.contains(&v) {
                continue;
            }
            let at = |uv: Point2| g.surface.point(uv.x, uv.y);
            let here = at(p.uv);
            let list = seen.entry(v).or_default();
            let first = list.iter().copied().find(|&q| {
                q == p.uv
                    || at(q).distance(here) <= reach
                        && at(Point2::new(0.5 * (q.x + p.uv.x), 0.5 * (q.y + p.uv.y)))
                            .distance(here)
                            <= reach
            });
            match first {
                Some(q) => p.uv = q,
                None => list.push(p.uv),
            }
        }
    }
}

/// A loop through one tolerant vertex twice (a pinch) leaves it along two
/// edges, whose pcurves may start apart by up to the vertex's tolerance:
/// each visit then takes its own parameters, and the segments arriving at
/// the two cross where they meet (#1029: a tolerant intersect's plane
/// face, two visits 2.4e-7 apart, moved by 1e-5). In the
/// tube model both are the vertex, so a later visit whose point and whose
/// way to the first visit (the parameters' midpoint) lie on the surface
/// within the vertex's tolerance of it takes the first visit's parameters,
/// in [`in_order`]'s order. Not across a seam (the midpoint lies a half
/// period away) or on a collapsed row (where the poles' joins hold the
/// visits). Exact bodies' vertices never pass `TOUCH_TOLERANCE`, so they
/// mesh as before.
fn weld_pinches(b: &Body, g: &FaceGeom, loops: &mut Loops) {
    let mut seen: BTreeMap<VertexId, Vec<Point2>> = BTreeMap::new();
    for ring in &mut loops.rings {
        for p in ring.iter_mut() {
            let Anchor::Vertex(v) = p.anchor else {
                continue;
            };
            let vertex = &b.vertices[v];
            let tol = vertex.tolerance.get();
            if tol <= TOUCH_TOLERANCE || g.pole(p.uv).is_some() {
                continue;
            }
            let on = |uv: Point2| g.surface.point(uv.x, uv.y).distance(vertex.point) <= tol;
            let at = seen.entry(v).or_default();
            let first = at.iter().copied().find(|&q| {
                q == p.uv
                    || on(q)
                        && on(p.uv)
                        && on(Point2::new(0.5 * (q.x + p.uv.x), 0.5 * (q.y + p.uv.y)))
            });
            match first {
                Some(q) => p.uv = q,
                None => at.push(p.uv),
            }
        }
    }
}

/// Where two crossing loop segments lie on edges that leave one vertex
/// standing for coincident ones ([`super::coincident`]), tangent there (a
/// cusp between two loops, #1253): samples at matched distances from the
/// tip, each edge's at the other's sample distances inside its segment's.
/// Halving both segments can't part tangent arcs whose radii differ by
/// less than half (a chord of the outer dips further than the arcs part),
/// however short they get; two chords spanning the same distances from
/// the tip can't cross. `None` where the edges share no such vertex, or no
/// distance falls inside the other's segment: the midpoints, as before.
fn cusp_requests(
    g: &FaceGeom,
    loops: &Loops,
    (a, pa): ((EdgeId, f64, f64), [Point2; 2]),
    (b, pb): ((EdgeId, f64, f64), [Point2; 2]),
) -> Option<Vec<(EdgeId, f64)>> {
    let weld = g.weld.as_ref()?;
    // Each edge's ends at vertices standing for others: the vertex, the
    // edge's parameter there and the point's parameters on the face.
    let mut tips: Vec<(EdgeId, VertexId, f64, Point2)> = Vec::new();
    for ring in &loops.rings {
        let n = ring.len();
        for (k, p) in ring.iter().enumerate() {
            let Anchor::Vertex(v) = p.anchor else {
                continue;
            };
            if weld
                .iter()
                .enumerate()
                .all(|(i, &w)| w != v || i == v.index())
            {
                continue;
            }
            let prev = &ring[(k + n - 1) % n];
            tips.push((p.seg.0, v, p.seg.1, p.uv));
            tips.push((prev.seg.0, v, prev.seg.2, p.uv));
        }
    }
    let tip = tips.iter().find_map(|&(e, v, _, uv)| {
        (e == a.0 && tips.iter().any(|&(f, w, ..)| f == b.0 && w == v)).then_some((v, uv))
    })?;
    // The edge's end at the tip on the crossing's side: a closed edge
    // through the tip has two, one each way round.
    let at = |(e, t0, t1): (EdgeId, f64, f64)| {
        let mid = 0.5 * (t0 + t1);
        tips.iter()
            .filter(|x| x.0 == e && x.1 == tip.0)
            .map(|x| x.2)
            .min_by(|x, y| (x - mid).abs().total_cmp(&(y - mid).abs()))
    };
    let (ta, tb) = (at(a)?, at(b)?);
    let t3 = g.surface.point(tip.1.x, tip.1.y);
    let rho = |uv: Point2| g.surface.point(uv.x, uv.y).distance(t3);
    // A segment's parameters by distance from the tip: the end nearer the
    // tip's parameter is the nearer.
    let span = |(e, t0, t1): (EdgeId, f64, f64), pts: [Point2; 2], t_tip: f64| {
        let (near, far) = if (t0 - t_tip).abs() <= (t1 - t_tip).abs() {
            ((t0, rho(pts[0])), (t1, rho(pts[1])))
        } else {
            ((t1, rho(pts[1])), (t0, rho(pts[0])))
        };
        let (near, far) = if near.1 <= far.1 {
            (near, far)
        } else {
            (far, near)
        };
        (e, near, far)
    };
    let (sa, sb) = (span(a, pa, ta), span(b, pb, tb));
    // Every sample of either edge out to twice the crossing's reach, by
    // distance from the tip: each edge gets a sample at each of the
    // other's distances it doesn't already have, so the edges stay matched
    // as later rounds halve them (halving a circle's parameter halves its
    // distance from the tip).
    let reach = 2.0 * sa.2.1.max(sb.2.1);
    // Only the branch leaving the tip towards the crossing.
    let samples = |(e, t0, t1): (EdgeId, f64, f64), t_tip: f64| {
        let way = (0.5 * (t0 + t1) - t_tip).signum();
        // Out to four times the crossing's parameter distance: near the
        // tip, distance from it grows with the parameter.
        let span = 4.0 * (t0 - t_tip).abs().max((t1 - t_tip).abs());
        let mut v: Vec<(f64, f64)> = vec![(0.0, t_tip)];
        for ring in &loops.rings {
            for p in ring {
                if p.seg.0 == e {
                    let (t, r) = (p.seg.1, rho(p.uv));
                    let along = (t - t_tip) * way;
                    if r <= reach && along > 0.0 && along <= span {
                        v.push((r, t));
                    }
                }
            }
        }
        v.sort_by(|x, y| x.0.total_cmp(&y.0));
        v.dedup_by(|x, y| x.0 == y.0);
        v
    };
    let (xa, xb) = (samples(a, ta), samples(b, tb));
    let mut out = Vec::new();
    for (e, mine, theirs) in [(a.0, &xa, &xb), (b.0, &xb, &xa)] {
        for &(q, _) in theirs.iter().skip(1) {
            let k = mine.partition_point(|x| x.0 < q);
            if k == 0 || k >= mine.len() {
                continue;
            }
            let ((r0, t0), (r1, t1)) = (mine[k - 1], mine[k]);
            let close = 1e-9 * (r1 - r0);
            if q - r0 <= close || r1 - q <= close {
                continue;
            }
            out.push((e, t0 + (t1 - t0) * (q - r0) / (r1 - r0)));
        }
    }
    (!out.is_empty()).then_some(out)
}

/// A face's rings and lone vertices in an order of their parameters
/// alone, never their entities' IDs. The domain's triangulation and its
/// refinement take loops in this order, and a healed body's loop order
/// follows its import names, which follow the caller's key: the race's
/// p484 (blend seed 267) meshed under one key and refused another with
/// `BadDomain` (#917). Rings go by their lowest point (least `v`, then
/// `u`), then their points from there on; lone vertices by their
/// parameters. Each ring keeps its own start.
fn in_order(loops: &mut Loops) {
    fn cmp(a: Point2, b: Point2) -> core::cmp::Ordering {
        a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x))
    }
    fn from_lowest(r: &[LoopPoint]) -> impl Iterator<Item = Point2> + '_ {
        let low = (0..r.len())
            .min_by(|&i, &j| cmp(r[i].uv, r[j].uv).then(i.cmp(&j)))
            .unwrap_or(0);
        (0..r.len()).map(move |i| r[(low + i) % r.len()].uv)
    }
    loops.rings.sort_by(|a, b| {
        from_lowest(a)
            .zip(from_lowest(b))
            .map(|(p, q)| cmp(p, q))
            .find(|o| o.is_ne())
            .unwrap_or(a.len().cmp(&b.len()))
    });
    loops.lone.sort_by(|a, b| cmp(a.1, b.1));
}

/// A tolerant edge ending at a vertex on a collapsed row (a sewn sphere
/// face's edges at its pole, the vertex moved onto the row by
/// [`FaceGeom::on_row`]) may wander inside its tube round the pole,
/// where its samples' free parameter swings round it, so in the face's
/// parameters its polyline crosses the loop's other segments there
/// (#497: race body 1503 sewn, two edges spiralling a few micrometres
/// from the pole). In the tube model every point within the edge's
/// tolerance of the pole is on it, but several samples can't weld to the
/// pole's one position (each is a point of the neighbouring face's mesh
/// too). So the run of samples next to the vertex that lie within the
/// edge's or the vertex's tolerance (and resolution) of the row goes, in the parameters
/// alone, onto the straight line from the pole to the first sample
/// outside the tube, evenly spaced along it in their order: each edge
/// runs straight into the pole along its own meridian, and none crosses
/// another there. The samples keep their points, so only the
/// triangulation's structure changes. `None` where nothing moves; exact
/// edges never move.
fn into_pole(
    b: &Body,
    g: &FaceGeom,
    edge: &crate::topo::Edge,
    s: &EdgeSamples,
    uv: &[Point2],
) -> Option<Vec<Point2>> {
    let tol = edge.tolerance.get();
    if !g.tube_rows || tol <= TOUCH_TOLERANCE || uv.len() < 3 {
        return None;
    }
    let n = uv.len() - 1;
    let mut out: Option<Vec<Point2>> = None;
    for (at_end, v) in [(false, edge.start), (true, edge.end)] {
        let vi = if at_end { n } else { 0 };
        let on = g.on_row(b, v, uv[vi]);
        let Some((k, _)) = g.pole(on) else {
            continue;
        };
        let row = g.surface.point(on.x, on.y);
        // Within the edge's tube or the vertex's, a sample is at the pole.
        let reach = tol.max(b.vertices[v].tolerance.get()) + crate::tol::LINEAR_RESOLUTION;
        // Samples from the vertex inwards.
        let step = |j: usize| if at_end { n - j } else { j };
        let run = (1..n)
            .take_while(|&j| s.points[step(j)].distance(row) <= reach)
            .count();
        // The boundary sample, outside the tube, must be an inner sample
        // of the edge: an edge wholly in the tube is left as it is.
        if run == 0 || run + 1 >= n {
            continue;
        }
        let bnd = uv[step(run + 1)];
        let o = out.get_or_insert_with(|| uv.to_vec());
        let (pole, far) = ([on.x, on.y][k], [bnd.x, bnd.y][k]);
        for j in 1..=run {
            let t = j as f64 / (run + 1) as f64;
            let mut x = [bnd.x, bnd.y];
            x[k] = pole + t * (far - pole);
            o[step(j)] = Point2::new(x[0], x[1]);
        }
    }
    out
}

/// A union-find over triangulation vertices that must share a position,
/// each class with one anchor.
#[derive(Clone, Debug, Default)]
pub(crate) struct Classes {
    parent: Vec<u32>,
    anchor: Vec<Anchor>,
}

impl Classes {
    fn push(&mut self, a: Anchor) {
        self.parent.push(self.parent.len() as u32);
        self.anchor.push(a);
    }

    pub(crate) fn root(&self, mut v: u32) -> u32 {
        while self.parent[v as usize] != v {
            v = self.parent[v as usize];
        }
        v
    }

    /// The anchor of `v`'s class.
    pub(crate) fn anchor(&self, v: u32) -> Anchor {
        self.anchor[self.root(v) as usize]
    }

    /// Gives `v`'s class the anchor `a` too; fails if it already has a
    /// different body anchor.
    fn mark(&mut self, v: u32, a: Anchor) -> Result<(), BadDomain> {
        let r = self.root(v) as usize;
        match (self.anchor[r], a) {
            (_, Anchor::Free) => Ok(()),
            (Anchor::Free, a) => {
                self.anchor[r] = a;
                Ok(())
            }
            (x, a) if x == a => Ok(()),
            _ => Err(BadDomain),
        }
    }

    /// Joins two classes. The lower root stays the root.
    pub(crate) fn join(&mut self, a: u32, b: u32) -> Result<(), BadDomain> {
        let (ra, rb) = (self.root(a), self.root(b));
        if ra == rb {
            return Ok(());
        }
        let (keep, gone) = (ra.min(rb), ra.max(rb));
        let other = self.anchor[gone as usize];
        self.parent[gone as usize] = keep;
        self.mark(keep, other)
    }
}

/// A face's region, triangulated.
#[derive(Clone, Debug)]
pub(crate) struct Domain {
    pub(crate) cdt: Cdt,
    /// Each triangulation vertex's parameters (unscaled, unwrapped into
    /// the rectangle).
    pub(crate) uv: Vec<Point2>,
    pub(crate) classes: Classes,
    /// Each triangle: inside the face.
    pub(crate) inside: Vec<bool>,
    /// Each loop segment, by its triangulation vertices in either order:
    /// its edge and parameters.
    pub(crate) segments: BTreeMap<[u32; 2], (EdgeId, f64, f64)>,
    /// The rectangle in parameters: `[[u0, u1], [v0, v1]]`.
    pub(crate) rect: [[f64; 2]; 2],
    /// Bottom (`v = v0`), right, top, left.
    pub(crate) sides: [Side; 4],
    /// For a vertex on a seam side, its partner on the opposite side:
    /// `[u seam, v seam]`.
    pub(crate) partner: [Vec<u32>; 2],
}

/// A loop point after unwrapping, possibly split at a pole.
#[derive(Clone, Copy, Debug)]
struct Flat {
    x: [f64; 2],
    anchor: Anchor,
    seg: (EdgeId, f64, f64),
    /// On a seam line, by direction: the line's index (0 at the seam).
    line: [Option<i64>; 2],
    /// The segment to the next point only moves along a collapsed row:
    /// no constraint.
    jump: bool,
}

/// Unwraps a ring next to itself, replacing each point on a collapsed row
/// by its neighbours' free parameters. Returns the points and how many
/// periods the ring winds in each direction.
fn unwrap_ring(g: &FaceGeom, ring: &[LoopPoint]) -> Result<(Vec<Flat>, [i64; 2]), BadDomain> {
    // Start at a point not on a pole.
    let start = ring
        .iter()
        .position(|p| g.pole(p.uv).is_none())
        .ok_or(BadDomain)?;
    let n = ring.len();
    let mut out: Vec<Flat> = Vec::with_capacity(n + 2);
    let mut last = [ring[start].uv.x, ring[start].uv.y];
    let line = |k: usize, x: f64| {
        let (period, seam) = (g.periods[k]?, g.seam(k)?);
        Some(((x - seam) / period).round() as i64)
    };
    let mut poles: Vec<(usize, usize)> = Vec::new();
    for i in 0..=n {
        let p = &ring[(start + i) % n];
        let raw = [p.uv.x, p.uv.y];
        let mut x = [0.0; 2];
        for k in 0..2 {
            x[k] = unwrap(raw[k], last[k], g.periods[k]);
        }
        if i == n {
            // Back at the start: the winding.
            let mut wind: [i64; 2] = core::array::from_fn(|k| match g.periods[k] {
                Some(period) => ((x[k] - out[0].x[k]) / period).round() as i64,
                None => 0,
            });
            // Across a pole the free parameter's jump is free, so a ring
            // through poles of one row never winds that row's free way:
            // the stretch after its last pole runs on into the one before
            // its first, and is moved by whole periods to meet it. With
            // half a turn across a pole (a hemisphere's lune) the nearest
            // period is a tie, and rounding may have taken the far one.
            if let Some(&(last_pole, k)) = poles.last()
                && poles.iter().all(|&(_, k2)| k2 == k)
                && let Some(period) = g.periods[1 - k]
            {
                let (free, w) = (1 - k, wind[1 - k]);
                for p in &mut out[last_pole + 1..] {
                    p.x[free] -= w as f64 * period;
                    p.line[free] = p.line[free].map(|l| l - w);
                }
                wind[free] = 0;
            }
            through_poles(g, &mut out, &poles);
            // Points on poles take their neighbours' free parameters.
            let mut flat = Vec::with_capacity(out.len() + poles.len());
            for (j, f) in out.iter().enumerate() {
                let Some(&(_, k)) = poles.iter().find(|&&(at, _)| at == j) else {
                    flat.push(*f);
                    continue;
                };
                // The segment arriving ends at the first copy; the one
                // leaving starts at the second.
                let free = 1 - k;
                let before = out[(j + out.len() - 1) % out.len()].x[free];
                let after = out[(j + 1) % out.len()].x[free];
                let mut q = *f;
                q.x[free] = before;
                q.line[free] = None;
                q.jump = before != after;
                flat.push(q);
                // A jump across a seam line stops on it, so that the ring
                // is cut there like anywhere else it crosses the seam.
                if let (true, Some(period), Some(seam)) = (q.jump, g.periods[free], g.seam(free)) {
                    let (lo, hi) = (before.min(after), before.max(after));
                    let first = ((lo - seam) / period).ceil() as i64;
                    let last = ((hi - seam) / period).floor() as i64;
                    let mut lines: Vec<i64> = (first..=last)
                        .filter(|&l| {
                            let at = seam + l as f64 * period;
                            at > lo && at < hi
                        })
                        .collect();
                    if after < before {
                        lines.reverse();
                    }
                    for l in lines {
                        q.x[free] = seam + l as f64 * period;
                        q.line[free] = Some(l);
                        flat.push(q);
                    }
                    q.line[free] = None;
                }
                if q.jump {
                    q.x[free] = after;
                    q.jump = false;
                    flat.push(q);
                }
            }
            return Ok((flat, wind));
        }
        let on_pole = g.pole(p.uv);
        let seam_line = |k: usize| {
            let seam = g.seam(k)?;
            (raw[k] == seam).then(|| line(k, x[k])).flatten()
        };
        out.push(Flat {
            x,
            anchor: p.anchor,
            seg: p.seg,
            line: [seam_line(U), seam_line(V)],
            jump: false,
        });
        match on_pole {
            Some((k, _)) => poles.push((out.len() - 1, k)),
            None => last = x,
        }
    }
    unreachable!()
}

/// Across a pole a ring's free parameter jumps, so continuity says
/// nothing about which period the stretch after it belongs to: unwrapping
/// takes the nearest, which for a face wider than half a turn between two
/// poles (a lune, such as a sphere's wedge) is its complement. With two
/// poles the stretch between them is moved by whole periods until the
/// ring winds the way the face does: area on its left when the face uses
/// the surface's normal.
fn through_poles(g: &FaceGeom, out: &mut [Flat], poles: &[(usize, usize)]) {
    let [(a, k), (b, k2)] = poles[..] else {
        return;
    };
    let free = 1 - k;
    let Some(period) = g.periods[free].filter(|_| k == k2) else {
        return;
    };
    let area = |pts: &[Flat]| -> f64 {
        let n = pts.len();
        (0..n)
            .map(|i| {
                let (p, q) = (pts[i].x, pts[(i + 1) % n].x);
                p[U] * q[V] - q[U] * p[V]
            })
            .sum::<f64>()
            / 2.0
    };
    let off_pole = |pts: &[Flat]| -> Vec<Flat> {
        pts.iter()
            .enumerate()
            .filter(|&(j, _)| j != a && j != b)
            .map(|(_, p)| *p)
            .collect()
    };
    let shifted = |m: f64| -> Vec<Flat> {
        let mut pts = out.to_vec();
        for p in &mut pts[a + 1..b] {
            p.x[free] += m * period;
        }
        off_pole(&pts)
    };
    let want = if g.forward { 1.0 } else { -1.0 };
    let best = [-1.0, 0.0, 1.0]
        .into_iter()
        .filter(|&m| area(&shifted(m)) * want > 0.0)
        .min_by(|&x, &y| area(&shifted(x)).abs().total_cmp(&area(&shifted(y)).abs()));
    if let Some(m) = best.filter(|&m| m != 0.0) {
        for p in &mut out[a + 1..b] {
            p.x[free] += m * period;
            p.line[free] = p.line[free].map(|l| l + m as i64);
        }
    }
}

/// The strip index of a piece of a ring between seam points, by
/// direction `d`: from an inner point, or for a lone segment from its
/// ends' lines, or for a segment along one line from the side the face
/// is on.
fn strip(g: &FaceGeom, d: usize, piece: &[Flat]) -> Result<i64, BadDomain> {
    let (period, seam) = (
        g.periods[d].expect("periodic"),
        g.seam(d).expect("periodic"),
    );
    let inner = &piece[1..piece.len() - 1];
    let free: Vec<f64> = inner
        .iter()
        .filter(|p| p.line[d].is_none())
        .map(|p| p.x[d])
        .collect();
    if !free.is_empty() {
        // The strip by the middle of the free points' range: one of them
        // may lie exactly on the strip's edge (an apex at the seam).
        let lo = free.iter().copied().fold(f64::INFINITY, f64::min);
        let hi = free.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let m = ((0.5 * (lo + hi) - seam) / period).floor() as i64;
        // Every inner point must be in the same strip.
        let fits = inner.iter().all(|q| {
            let s = (q.x[d] - seam) / period - m as f64;
            (-1e-12..=1.0 + 1e-12).contains(&s)
        });
        return if fits { Ok(m) } else { Err(BadDomain) };
    }
    let (a, b) = (piece[0], piece[piece.len() - 1]);
    let (ma, mb) = (a.line[d].ok_or(BadDomain)?, b.line[d].ok_or(BadDomain)?);
    if ma != mb {
        return Ok(ma.min(mb));
    }
    // Along the line: the face is on the left of the segment when its
    // normal is the surface's.
    let o = 1 - d;
    let rising = b.x[o] > a.x[o];
    // Left of a rising segment is lower u; left of a rightward one is
    // higher v.
    let left_is_lower = if d == U { rising } else { !rising };
    let face_lower = left_is_lower == g.forward;
    Ok(if face_lower { ma - 1 } else { ma })
}

/// A ring that winds round neither period, moved by whole periods into
/// the face's period rectangle, which it must fit without crossing a
/// seam.
fn whole_hole(g: &FaceGeom, mut flat: Vec<Flat>, wind: [i64; 2]) -> Result<Vec<Flat>, BadDomain> {
    if wind != [0, 0] {
        return Err(BadDomain);
    }
    for k in 0..2 {
        fit(g, k, &mut flat)?;
    }
    Ok(flat)
}

/// Moves a ring by whole periods in direction `k` into the face's period
/// there, which it must fit without crossing the seam.
fn fit(g: &FaceGeom, k: usize, flat: &mut [Flat]) -> Result<(), BadDomain> {
    let (Some(p), Some(s)) = (g.periods[k], g.seam(k)) else {
        return Err(BadDomain);
    };
    // A ring along one seam line of `k` (a face closed along its own
    // edge there, whose other loop runs the line too) goes to the side the
    // face is on, as `strip` puts a piece along a line: by its points it
    // would land on the seam's own copy whichever side the face is.
    if let Some(l) = flat.first().and_then(|q| q.line[k])
        && flat.iter().all(|q| q.line[k] == Some(l))
    {
        let at = l - strip(g, k, flat)?;
        if !(0..=1).contains(&at) {
            return Err(BadDomain);
        }
        for q in flat.iter_mut() {
            q.line[k] = Some(at);
            q.x[k] = s + at as f64 * p;
        }
        return Ok(());
    }
    let lo = flat.iter().map(|q| q.x[k]).fold(f64::INFINITY, f64::min);
    let hi = flat
        .iter()
        .map(|q| q.x[k])
        .fold(f64::NEG_INFINITY, f64::max);
    let shift = ((s - lo) / p).ceil() * p;
    if hi + shift >= s + p {
        return Err(BadDomain);
    }
    for q in flat {
        q.x[k] += shift;
    }
    Ok(())
}

/// The fewest points a face's domain is built from in a batch, coarse to
/// fine ([`Cdt::insert_batch`]; ryukei 36.F, #1810). One by one, each
/// point of a loop lands beside the last, and Lawson's flips can walk a
/// long way from it, so a face of many thousand points took a time that
/// grew with their square. A face below this builds exactly as before:
/// the goldens' faces have at most 2,923 points (ryucad's). At or above
/// it, the domain's triangles are the same ones (ties broken by id give
/// the one triangulation whatever the order), numbered otherwise, so
/// refinement may split them in another order and place other points.
pub(crate) const BRIO_FROM: usize = 4096;

#[cfg(test)]
thread_local! {
    /// A test's choice of batch or not, over [`BRIO_FROM`].
    static FORCE_BATCH: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

impl Domain {
    /// Makes this thread's domains build in a batch (`Some(true)`), one
    /// by one (`Some(false)`) or as their size says (`None`).
    #[cfg(test)]
    pub(crate) fn force_batch(batch: Option<bool>) {
        FORCE_BATCH.with(|f| f.set(batch));
    }

    /// Builds a face's region from its loops.
    #[cfg(test)]
    pub(crate) fn new(g: &FaceGeom, loops: &Loops) -> Result<Self, BadDomain> {
        Self::with_requests(g, loops, &|_| 0.0, &mut Vec::new(), &mut Vec::new())
    }

    /// Builds a face's region from its loops. Where two loop segments
    /// cross (edges of a sliver face too close for their samples), the
    /// samples in the middle of both are pushed to `requests`: with them
    /// the polylines draw apart. Not where each segment is already
    /// shorter in model space than its edge's `parted_below` (refinement's floor,
    /// below which it splits nothing, or the edge's tube): halving them
    /// can't part what crosses there. A tolerant edge passing within its
    /// tolerance of a pole swings its parameters round the pole, and
    /// asking only doubled its samples every round, each round slower
    /// (#370: a sewn sphere face never finished meshing).
    pub(crate) fn with_requests(
        g: &FaceGeom,
        loops: &Loops,
        parted_below: &dyn Fn(EdgeId) -> f64,
        requests: &mut Vec<(EdgeId, f64)>,
        cusp: &mut Vec<EdgeId>,
    ) -> Result<Self, BadDomain> {
        let periodic: Vec<usize> = (0..2).filter(|&k| g.periods[k].is_some()).collect();
        // Pieces: open polylines between seam points (or whole rings),
        // shifted into the period.
        let mut pieces: Vec<(Vec<Flat>, bool)> = Vec::new();
        for ring in &loops.rings {
            let (flat, wind) = unwrap_ring(g, ring)?;
            match periodic[..] {
                [] => pieces.push((flat, true)),
                [d] => pieces.extend(cut(g, d, flat, wind[d])?),
                // Periodic both ways: a hole that fits between the seams
                // (which the face geometry puts between holes where it
                // can) stays whole; a ring that fits between one way's
                // seams (a band round the surface the other way, or a
                // hole the other way's seam can't miss) is cut at the
                // seam it crosses.
                _ => {
                    let fits = |k: usize| wind[k] == 0 && fit(g, k, &mut flat.clone()).is_ok();
                    match (fits(U), fits(V)) {
                        (true, true) => pieces.push((whole_hole(g, flat, wind)?, true)),
                        (true, false) | (false, true) => {
                            let k = if fits(U) { U } else { V };
                            let mut flat = flat;
                            fit(g, k, &mut flat)?;
                            pieces.extend(cut(g, 1 - k, flat, wind[1 - k])?);
                        }
                        // A ring that fits neither period is cut at the
                        // seam of the way it winds (`u`'s where it winds
                        // neither), then each piece at the other way's: a
                        // disc on a torus whose lift runs more than a turn
                        // both ways, and the torus less it (#838), and a
                        // ring running along a seam line, as a face closed
                        // along its own edge there has (#1767).
                        (false, false)
                            if (wind[U] == 0 || wind[V] == 0) && g.collapsed == [[false; 2]; 2] =>
                        {
                            let k = if wind[V] != 0 { V } else { U };
                            for (piece, closed) in cut(g, k, flat, wind[k])? {
                                if closed {
                                    return Err(BadDomain);
                                }
                                pieces.extend(cut_open(g, 1 - k, piece)?);
                            }
                        }
                        (false, false) => {
                            return Err(BadDomain);
                        }
                    }
                }
            }
        }
        let lone: Vec<(VertexId, Point2)> = loops
            .lone
            .iter()
            .map(|&(v, uv)| {
                let mut x = [uv.x, uv.y];
                for (k, x) in x.iter_mut().enumerate() {
                    if let (Some(p), Some(s)) = (g.periods[k], g.seam(k)) {
                        *x = s + (*x - s).rem_euclid(p);
                    }
                }
                (v, Point2::new(x[0], x[1]))
            })
            .collect();
        // The rectangle.
        let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
        let mut reach = |x: [f64; 2]| {
            for k in 0..2 {
                lo[k] = lo[k].min(x[k]);
                hi[k] = hi[k].max(x[k]);
            }
        };
        for (piece, _) in &pieces {
            for p in piece {
                reach(p.x);
            }
        }
        for (_, uv) in &lone {
            reach([uv.x, uv.y]);
        }
        let mut rect = [[0.0; 2]; 2];
        for k in 0..2 {
            if let (Some(p), Some(s)) = (g.periods[k], g.seam(k)) {
                rect[k] = [s, s + p];
                continue;
            }
            for (e, end) in rect[k].iter_mut().enumerate() {
                *end = if g.collapsed[k][e] {
                    g.domain[k][e]
                } else if lo[k] <= hi[k] {
                    let margin =
                        0.05 * (hi[k] - lo[k]) + 1e-6 * (1.0 + lo[k].abs().max(hi[k].abs()));
                    if e == 0 {
                        lo[k] - margin
                    } else {
                        hi[k] + margin
                    }
                } else {
                    return Err(BadDomain);
                };
            }
            if rect[k][0] >= rect[k][1] {
                return Err(BadDomain);
            }
        }
        let side = |k: usize, e: usize| {
            if g.periods[k].is_some() {
                Side::Seam
            } else if g.collapsed[k][e] {
                Side::Pole
            } else {
                Side::Outside
            }
        };
        let sides = [side(V, 0), side(U, 1), side(V, 1), side(U, 0)];
        let m = g.metric;
        let corner_uv = [
            Point2::new(rect[U][0], rect[V][0]),
            Point2::new(rect[U][1], rect[V][0]),
            Point2::new(rect[U][1], rect[V][1]),
            Point2::new(rect[U][0], rect[V][1]),
        ];
        let mut d = Self {
            cdt: Cdt::new(m.scale(corner_uv[0]), m.scale(corner_uv[2])),
            uv: corner_uv.to_vec(),
            classes: Classes::default(),
            inside: Vec::new(),
            segments: BTreeMap::new(),
            rect,
            sides,
            partner: [vec![NONE; 4], vec![NONE; 4]],
        };
        for _ in 0..4 {
            d.classes.push(Anchor::Free);
        }
        // Corners on a seam side pair across it; corners on a pole side
        // join it.
        if sides[3] == Side::Seam {
            d.pair(U, 0, 1)?;
            d.pair(U, 3, 2)?;
        }
        if sides[0] == Side::Seam {
            d.pair(V, 0, 3)?;
            d.pair(V, 1, 2)?;
        }
        for (s, (a, b)) in [(0, 1), (1, 2), (2, 3), (3, 0)].into_iter().enumerate() {
            if sides[s] == Side::Pole {
                d.classes.join(a, b)?;
            }
        }
        // Points, in loop order, then lone vertices. A loop through one
        // vertex twice (a pinch) reaches it from two edges, whose samples
        // put it a rounding apart: both visits take the first's parameters,
        // so they are one point of the triangulation.
        let mut ids: Vec<Vec<u32>> = Vec::new();
        let mut seen: BTreeMap<VertexId, Vec<Point2>> = BTreeMap::new();
        let near = 1e-9 * (rect[U][1] - rect[U][0]).max(rect[V][1] - rect[V][0]);
        for (piece, _) in &pieces {
            let mut row = Vec::with_capacity(piece.len());
            for p in piece {
                let mut uv = Point2::new(p.x[0], p.x[1]);
                if let Anchor::Vertex(v) = p.anchor {
                    let at = seen.entry(v).or_default();
                    match at.iter().find(|q| q.distance(uv) <= near) {
                        Some(&q) => uv = q,
                        None => at.push(uv),
                    }
                }
                row.push(d.add(g, uv, p.anchor)?);
            }
            ids.push(row);
        }
        for &(v, uv) in &lone {
            d.add(g, uv, Anchor::Vertex(v))?;
        }
        // Every point at once: a large face's in a batch.
        let batch = d.cdt.pending() >= BRIO_FROM;
        #[cfg(test)]
        let batch = FORCE_BATCH.with(|f| f.get()).unwrap_or(batch);
        d.cdt.flush(batch);
        // Segments, and the marks each side of them.
        let mut marks: Vec<(u32, u32)> = Vec::new();
        for ((piece, closed), row) in pieces.iter().zip(&ids) {
            let n = piece.len();
            let count = if *closed { n } else { n - 1 };
            for i in 0..count {
                if piece[i].jump {
                    continue;
                }
                let (a, b) = (row[i], row[(i + 1) % n]);
                let seg = piece[i].seg;
                let parts = match d.cdt.insert_segment(a, b) {
                    Ok(parts) => parts,
                    Err(Crossing(hit)) => {
                        let other = hit.and_then(|[x, y]| d.segments.get(&[x.min(y), x.max(y)]));
                        let short = |x: u32, y: u32, e: EdgeId| {
                            let (p, q) = (d.uv[x as usize], d.uv[y as usize]);
                            g.surface
                                .point(p.x, p.y)
                                .distance(g.surface.point(q.x, q.y))
                                < parted_below(e)
                        };
                        let parted = |&(e, _, _): &(EdgeId, f64, f64)| {
                            hit.is_some_and(|[x, y]| short(x, y, e))
                        };
                        if short(a, b, seg.0) && other.is_some_and(parted) {
                            return Err(BadDomain);
                        }
                        let matched = other.and_then(|&o| {
                            let pts = hit.map(|[x, y]| [d.uv[x as usize], d.uv[y as usize]])?;
                            cusp_requests(
                                g,
                                loops,
                                (seg, [d.uv[a as usize], d.uv[b as usize]]),
                                (o, pts),
                            )
                        });
                        match matched {
                            Some(r) => {
                                cusp.extend([seg.0, other.expect("matched").0]);
                                requests.extend(r);
                            }
                            None => {
                                for &(e, t0, t1) in [Some(&seg), other].into_iter().flatten() {
                                    requests.push((e, 0.5 * (t0 + t1)));
                                }
                            }
                        }
                        return Err(BadDomain);
                    }
                };
                for [x, y] in parts {
                    d.segments.insert([x.min(y), x.max(y)], seg);
                    marks.push((x, y));
                }
            }
        }
        d.mark(g, &marks, !loops.rings.is_empty())?;
        Ok(d)
    }

    /// Pairs two vertices across a seam in direction `k`: they share a
    /// position.
    pub(crate) fn pair(&mut self, k: usize, a: u32, b: u32) -> Result<(), BadDomain> {
        self.partner[k][a as usize] = b;
        self.partner[k][b as usize] = a;
        self.classes.join(a, b)
    }

    /// Inserts a vertex at parameters `uv` with an anchor (or finds the
    /// one already there), and its partners across seams and its pole.
    fn add(&mut self, g: &FaceGeom, uv: Point2, anchor: Anchor) -> Result<u32, BadDomain> {
        let v = self.insert(g, uv)?;
        self.classes.mark(v, anchor)?;
        for k in 0..2 {
            if g.periods[k].is_none() {
                continue;
            }
            let x = [uv.x, uv.y][k];
            let [r0, r1] = self.rect[k];
            let other = if x == r0 {
                r1
            } else if x == r1 {
                r0
            } else {
                continue;
            };
            let mut q = [uv.x, uv.y];
            q[k] = other;
            let w = self.insert(g, Point2::new(q[0], q[1]))?;
            self.pair(k, v, w)?;
        }
        self.join_poles(v)?;
        Ok(v)
    }

    /// Joins a vertex on a pole side to that side's class.
    pub(crate) fn join_poles(&mut self, v: u32) -> Result<(), BadDomain> {
        let p = self.uv[v as usize];
        let corner = [(V, 0, 0), (U, 1, 1), (V, 1, 2), (U, 0, 3)];
        for (s, &(k, e, c)) in corner.iter().enumerate() {
            if self.sides[s] == Side::Pole && [p.x, p.y][k] == self.rect[k][e] {
                self.classes.join(c, v)?;
            }
        }
        Ok(())
    }

    /// Holds a point for the triangulation (or finds the vertex there):
    /// the build inserts them all before its segments.
    fn insert(&mut self, g: &FaceGeom, uv: Point2) -> Result<u32, BadDomain> {
        let v = self.cdt.reserve(g.metric.scale(uv)).ok_or(BadDomain)?;
        self.grow(v, uv);
        Ok(v)
    }

    /// Records a new vertex's parameters and class.
    pub(crate) fn grow(&mut self, v: u32, uv: Point2) {
        if v as usize == self.uv.len() {
            self.uv.push(uv);
            self.classes.push(Anchor::Free);
            self.partner[0].push(NONE);
            self.partner[1].push(NONE);
        }
    }

    /// Marks each triangle inside or outside: the triangles each side of
    /// each directed loop segment, then across unfixed edges.
    fn mark(
        &mut self,
        g: &FaceGeom,
        marks: &[(u32, u32)],
        has_rings: bool,
    ) -> Result<(), BadDomain> {
        let n = self.cdt.triangle_count();
        let mut label: Vec<Option<bool>> = vec![None; n];
        let mut queue = VecDeque::new();
        let set = |label: &mut Vec<Option<bool>>, t: u32, inside: bool| match label[t as usize] {
            Some(x) if x != inside => Err(BadDomain),
            Some(_) => Ok(false),
            None => {
                label[t as usize] = Some(inside);
                Ok(true)
            }
        };
        for &(a, b) in marks {
            // The triangle left of a → b holds the directed edge a → b.
            for (x, y, inside) in [(a, b, g.forward), (b, a, !g.forward)] {
                if let Some((t, _)) = self.cdt.find_edge(x, y)
                    && set(&mut label, t, inside)?
                {
                    queue.push_back(t);
                }
            }
        }
        while let Some(t) = queue.pop_front() {
            let inside = label[t as usize].expect("labelled");
            for i in 0..3 {
                if self.cdt.is_fixed(t, i) {
                    continue;
                }
                let u = self.cdt.neighbour(t, i);
                if set(&mut label, u, inside)? {
                    queue.push_back(u);
                }
            }
        }
        self.inside = label.into_iter().map(|l| l.unwrap_or(!has_rings)).collect();
        Ok(())
    }
}

/// Cuts an open piece (one of [`cut`]'s in the other direction) at its
/// points on the seam lines of direction `d`, and shifts each part into
/// the period: its seam points then lie exactly on the rectangle's sides,
/// and its others strictly between them.
fn cut_open(g: &FaceGeom, d: usize, piece: Vec<Flat>) -> Result<Vec<(Vec<Flat>, bool)>, BadDomain> {
    let (period, seam) = (
        g.periods[d].expect("periodic"),
        g.seam(d).expect("periodic"),
    );
    let n = piece.len();
    let mut ends: Vec<usize> = (1..n - 1).filter(|&i| piece[i].line[d].is_some()).collect();
    ends.insert(0, 0);
    ends.push(n - 1);
    let mut out = Vec::new();
    for w in ends.windows(2) {
        let mut part = piece[w[0]..=w[1]].to_vec();
        // Whole periods to move it by, from its points off the seam lines
        // (its middle, where it has none).
        let off: Vec<f64> = part
            .iter()
            .filter(|p| p.line[d].is_none())
            .map(|p| p.x[d])
            .collect();
        // A part along one seam line goes to the side the face is on, as
        // `strip` puts it; else by its points off the lines.
        let m = match off[..] {
            [] => strip(g, d, &part)?,
            _ => {
                let at = off.iter().sum::<f64>() / off.len() as f64;
                ((at - seam) / period).floor() as i64
            }
        };
        for p in part.iter_mut() {
            p.x[d] -= m as f64 * period;
            match p.line[d].map(|l| l - m) {
                Some(l @ (0 | 1)) => {
                    p.line[d] = Some(l);
                    p.x[d] = seam + l as f64 * period;
                }
                Some(_) => return Err(BadDomain),
                None if p.x[d] > seam && p.x[d] < seam + period => {}
                None => return Err(BadDomain),
            }
        }
        out.push((part, false));
    }
    Ok(out)
}

/// Cuts an unwrapped ring at its points on the seam lines of direction
/// `d` and shifts each piece into the period. A ring that never touches a
/// seam line stays whole (and closed).
fn cut(
    g: &FaceGeom,
    d: usize,
    flat: Vec<Flat>,
    wind: i64,
) -> Result<Vec<(Vec<Flat>, bool)>, BadDomain> {
    let period = g.periods[d].expect("periodic");
    let shift = |piece: &mut Vec<Flat>, m: i64| {
        for p in piece.iter_mut() {
            p.x[d] -= m as f64 * period;
            if let Some(l) = p.line[d] {
                p.line[d] = Some(l - m);
            }
        }
    };
    let Some(first) = flat.iter().position(|p| p.line[d].is_some()) else {
        if wind != 0 {
            return Err(BadDomain);
        }
        let mut ring = flat;
        let seam = g.seam(d).expect("periodic");
        let m = ((ring[0].x[d] - seam) / period).floor() as i64;
        shift(&mut ring, m);
        let inside = ring.iter().all(|p| p.x[d] > seam && p.x[d] < seam + period);
        return if inside {
            Ok(vec![(ring, true)])
        } else {
            Err(BadDomain)
        };
    };
    // Start at a seam point and close the ring there. Points past the
    // ring's end come round again, moved by its winding.
    let n = flat.len();
    let rotated: Vec<Flat> = (0..=n)
        .map(|i| {
            let mut p = flat[(first + i) % n];
            if first + i >= n {
                p.x[d] += wind as f64 * period;
                p.line[d] = p.line[d].map(|l| l + wind);
            }
            p
        })
        .collect();
    let cuts: Vec<usize> = (0..rotated.len())
        .filter(|&i| rotated[i].line[d].is_some())
        .collect();
    let mut out = Vec::new();
    for w in cuts.windows(2) {
        let mut piece = rotated[w[0]..=w[1]].to_vec();
        let m = strip(g, d, &piece)?;
        shift(&mut piece, m);
        if !piece.iter().all(|p| {
            let line = p.line[d];
            line.is_none() || line == Some(0) || line == Some(1)
        }) {
            return Err(BadDomain);
        }
        // The seam points are now exactly on the rectangle's sides.
        let seam = g.seam(d).expect("periodic");
        for p in piece.iter_mut() {
            if let Some(l) = p.line[d] {
                p.x[d] = if l == 0 { seam } else { seam + period };
            }
        }
        out.push((piece, false));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::Rigid;
    use crate::mesh::edge::discretize;
    use crate::mesh::edge::tests::{geoms, targets, turned_seam};
    use crate::name::OpKey;
    use crate::primitive;
    use crate::topo::FaceId;
    use core::f64::consts::{PI, TAU};

    /// The domains of every face of a body, with the area each covers in
    /// its parameters.
    fn domains(b: &Body, chord: f64) -> Vec<(FaceId, Result<Domain, BadDomain>, f64)> {
        let g = geoms(b);
        let t = targets(chord, 0.5);
        let mut samples = vec![None; b.edges.slot_count()];
        for e in b.edges() {
            samples[e.index()] = Some(discretize(b, e, &g, &t, &[]));
        }
        b.faces()
            .map(|f| {
                let geom = g[f.index()].as_ref().unwrap();
                let d = Domain::new(geom, &gather(b, geom, &samples));
                let area = d.as_ref().map_or(0.0, |d| d.area());
                (f, d, area)
            })
            .collect()
    }

    impl Domain {
        /// The parameter area of the inside triangles.
        fn area(&self) -> f64 {
            (0..self.cdt.triangle_count() as u32)
                .filter(|&t| self.inside[t as usize])
                .map(|t| {
                    let [a, b, c] = self.cdt.corners(t).map(|v| self.uv[v as usize]);
                    (b - a).cross(c - a) / 2.0
                })
                .sum()
        }
    }

    fn near(a: f64, b: f64, tol: f64) -> bool {
        (a - b).abs() <= tol * b.abs().max(1.0)
    }

    #[test]
    fn a_block() {
        let (b, _) = primitive::block(OpKey(1), 1.0, 2.0, 3.0, &Rigid::IDENTITY).unwrap();
        let mut total = 0.0;
        for (_, d, area) in domains(&b, 1e-3) {
            let d = d.unwrap();
            d.cdt.validate();
            assert_eq!(d.sides, [Side::Outside; 4]);
            total += area;
        }
        // 2 (1·2 + 2·3 + 1·3) in plane coordinates, which are meters.
        assert!(near(total, 22.0, 1e-12), "{total}");
    }

    #[test]
    fn a_cylinder() {
        let (b, _) = primitive::cylinder(OpKey(1), 1.0, 2.0, &Rigid::IDENTITY).unwrap();
        let ds = domains(&b, 1e-3);
        let side = &ds[0];
        let d = side.1.as_ref().unwrap();
        d.cdt.validate();
        assert_eq!(
            d.sides,
            [Side::Outside, Side::Seam, Side::Outside, Side::Seam]
        );
        assert_eq!(d.rect[U], [0.0, TAU]);
        // The whole band between the two circles.
        assert!(near(side.2, TAU * 2.0, 1e-12), "{}", side.2);
        // The disks: polygons inscribed in a unit circle.
        for (_, _, area) in &ds[1..] {
            assert!(near(*area, PI, 2e-3) && *area < PI, "{area}");
        }
    }

    #[test]
    fn a_cylinder_whose_seam_is_turned() {
        let b = turned_seam(1.0);
        let ds = domains(&b, 1e-3);
        let d = ds[0].1.as_ref().unwrap();
        d.cdt.validate();
        assert!(near(ds[0].2, TAU * 2.0, 1e-12), "{}", ds[0].2);
    }

    #[test]
    fn a_sphere_and_a_torus() {
        let (b, _) = primitive::sphere(OpKey(1), 2.0, &Rigid::IDENTITY).unwrap();
        let ds = domains(&b, 1e-3);
        let d = ds[0].1.as_ref().unwrap();
        assert_eq!(d.sides, [Side::Pole, Side::Seam, Side::Pole, Side::Seam]);
        assert!(near(ds[0].2, TAU * PI, 1e-12));
        // The corners: two poles.
        assert_eq!(d.classes.root(1), 0);
        assert_eq!(d.classes.root(2), 2);
        assert_eq!(d.classes.root(3), 2);
        let (b, _) = primitive::torus(OpKey(1), 3.0, 1.0, &Rigid::IDENTITY).unwrap();
        let ds = domains(&b, 1e-3);
        let d = ds[0].1.as_ref().unwrap();
        assert_eq!(d.sides, [Side::Seam; 4]);
        assert!(near(ds[0].2, TAU * TAU, 1e-12));
        // All four corners are one point.
        assert!((0..4).all(|c| d.classes.root(c) == 0));
        assert_eq!(d.partner[U][0], 1);
        assert_eq!(d.partner[V][0], 3);
    }

    #[test]
    fn a_cone_reaches_its_apex() {
        let (b, _) = primitive::cone(OpKey(1), 1.0, 2.0, &Rigid::IDENTITY).unwrap();
        let ds = domains(&b, 1e-3);
        let d = ds[0].1.as_ref().unwrap();
        d.cdt.validate();
        assert_eq!(d.sides, [Side::Pole, Side::Seam, Side::Outside, Side::Seam]);
        // From the apex at v = -2 to the base at v = 0, all the way round.
        assert_eq!(d.rect[V][0], -2.0);
        assert!(near(ds[0].2, TAU * 2.0, 1e-12), "{}", ds[0].2);
        // The apex is the lone vertex.
        let apex = b
            .vertices()
            .find(|&v| b.vertices[v].edge.is_none())
            .unwrap();
        assert_eq!(d.classes.anchor(0), Anchor::Vertex(apex));
        assert_eq!(d.classes.anchor(1), Anchor::Vertex(apex));
    }

    #[test]
    fn a_nurbs_cone_reaches_its_collapsed_row() {
        use crate::geom::Surface;
        use std::sync::Arc;
        let (mut b, _) = primitive::cone(OpKey(1), 1.0, 2.0, &Rigid::IDENTITY).unwrap();
        let f = b.faces().next().unwrap();
        let s = b.faces[f].surface;
        let (n, _) = b.surfaces[s].to_nurbs([[0.0, 0.0], [-2.0, 0.0]]).unwrap();
        let id = b.add_surface(Surface::Nurbs(Arc::new(n)));
        crate::euler::set_surface(&mut b, f, id, Sense::Forward).unwrap();
        let ds = domains(&b, 1e-3);
        let d = ds[0].1.as_ref().unwrap();
        d.cdt.validate();
        assert_eq!(d.sides, [Side::Pole, Side::Seam, Side::Outside, Side::Seam]);
        assert!(near(ds[0].2, TAU * 2.0, 1e-9), "{}", ds[0].2);
    }

    #[test]
    fn frustums_either_way() {
        for (r0, r1) in [(1.0, 0.5), (0.5, 1.0)] {
            let (b, _) = primitive::frustum(OpKey(1), r0, r1, 2.0, &Rigid::IDENTITY).unwrap();
            for (_, d, area) in domains(&b, 1e-3) {
                d.unwrap().cdt.validate();
                assert!(area > 0.0);
            }
        }
    }
}
