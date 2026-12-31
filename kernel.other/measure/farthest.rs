//! The greatest distance between two entities (design 1087, ryucad 35.D),
//! certified.
//!
//! Closed forms first, exact up to rounding: between two polytope-like
//! entities (vertices, straight edges, planar faces with straight edges,
//! bodies of them) the farthest pair is a pair of their vertices, since
//! `|x − y|` is convex in both; a vertex against a circle edge or a sphere
//! face is its farthest point round it where that lies in the entity.
//!
//! Otherwise both are meshed as [`super::distance`] meshes them. The
//! farthest pair of mesh corners, found best first over box trees, plus
//! both chords and tolerances, bounds the distance from above. That pair
//! lifted onto the entities and pushed apart by alternating Newton steps
//! is a pair of their points, a bound from below and the value. The chord
//! is cut by four until the gap is within `DistanceOptions::tolerance`.

use super::distance::{At, ROUNDS, Side, Sized, mesh_of, size_of, sized, smaller};
use super::extent::edge_points;
use super::prims::Prim;
use super::{Distance, DistanceOptions, Entity, Value};
use crate::Error;
use crate::MeasureError;
use crate::geom::{Curve, Point2, Point3, Rigid, Surface};
use crate::intersect::{Place, point_in_face};
use crate::tol::LINEAR_RESOLUTION;
use crate::topo::{Body, FaceId, VertexId};
use crate::work::{Meter, Work};

/// The greatest distance between `a`'s entity and `b`'s, each placed by
/// its `Rigid`, and the farthest points. See the module documentation.
pub fn farthest(
    a: (&Body, Entity, &Rigid),
    b: (&Body, Entity, &Rigid),
    opts: &DistanceOptions,
) -> Result<Distance, Error> {
    farthest_with(a, b, opts, &Work::unlimited())
}

/// [`farthest`] under `work`.
pub fn farthest_with(
    a: (&Body, Entity, &Rigid),
    b: (&Body, Entity, &Rigid),
    opts: &DistanceOptions,
    work: &Work,
) -> Result<Distance, Error> {
    crate::work::run(work, |m| farthest_in(a, b, opts, m))
}

fn farthest_in(
    a: (&Body, Entity, &Rigid),
    b: (&Body, Entity, &Rigid),
    opts: &DistanceOptions,
    meter: &Meter,
) -> Result<Distance, Error> {
    let (a, b) = (Side::new(a)?, Side::new(b)?);
    if let (Some(pa), Some(pb)) = (polytope(&a), polytope(&b)) {
        return Ok(best_pair(&pa, &pb));
    }
    if let Some(d) = round(&a, &b) {
        return Ok(d);
    }
    if let Some(d) = round(&b, &a) {
        return Ok(Distance {
            points: [d.points[1], d.points[0]],
            ..d
        });
    }
    if opts.closed_only {
        return Err(MeasureError::Unsupported.into());
    }
    meshed(&a, &b, opts, meter, &mut 0)
}

/// The vertices of a polytope-like entity, placed: where every edge is a
/// line and every face a plane. `None` otherwise.
fn polytope(s: &Side<'_>) -> Option<Vec<Point3>> {
    let b = s.body;
    let straight = |e| matches!(b.curves[b.edges[e].curve], Curve::Line(_));
    let mut vs: Vec<VertexId> = Vec::new();
    let face = |f: FaceId, vs: &mut Vec<VertexId>| -> Option<()> {
        if !matches!(b.surfaces[b.faces[f].surface], Surface::Plane(_)) {
            return None;
        }
        for l in b.face_loops(f) {
            for fin in b.loop_fins(l) {
                let e = b.fins[fin].edge;
                if !straight(e) {
                    return None;
                }
                vs.extend([b.edges[e].start, b.edges[e].end]);
            }
        }
        Some(())
    };
    match s.entity {
        Entity::Vertex(v) => vs.push(v),
        Entity::Edge(e) => {
            if !straight(e) {
                return None;
            }
            vs.extend([b.edges[e].start, b.edges[e].end]);
        }
        Entity::Face(f) => face(f, &mut vs)?,
        Entity::Body => {
            for f in b.faces() {
                face(f, &mut vs)?;
            }
        }
    }
    vs.sort_unstable();
    vs.dedup();
    Some(
        vs.into_iter()
            .map(|v| s.world(b.vertices[v].point))
            .collect(),
    )
}

/// The farthest pair between two point lists, the first on a tie: exact.
fn best_pair(a: &[Point3], b: &[Point3]) -> Distance {
    let mut best = (f64::NEG_INFINITY, a[0], b[0]);
    for p in a {
        for q in b {
            let d = p.distance(*q);
            if d > best.0 {
                best = (d, *p, *q);
            }
        }
    }
    Distance {
        distance: Value::Exact(best.0),
        points: [best.1, best.2],
    }
}

/// A vertex `a` against a circle edge or a sphere face `b`: the farthest
/// point round it, where it lies in `b`.
fn round(a: &Side<'_>, b: &Side<'_>) -> Option<Distance> {
    let Entity::Vertex(v) = a.entity else {
        return None;
    };
    let p = a.world(a.body.vertices[v].point);
    let q = b.local(p);
    let body = b.body;
    let far = match b.entity {
        Entity::Edge(e) => match &body.curves[body.edges[e].curve] {
            // |C − q|² peaks where C · (o − q) does: o and r fixed.
            Curve::Circle(k) => {
                let o = k.frame().origin();
                edge_points(body, e, o - q)?
                    .into_iter()
                    .max_by(|x, y| x.distance(q).total_cmp(&y.distance(q)))?
            }
            _ => return None,
        },
        Entity::Face(f) => match &body.surfaces[body.faces[f].surface] {
            sf @ Surface::Sphere(k) => {
                let c = sf.frame()?.origin();
                let away = (c - q).normalize()?.get();
                let x = c + away * k.radius();
                let (u, w) = body.surfaces[body.faces[f].surface].project(x).param;
                matches!(
                    point_in_face(body, f, Point2::new(u, w)),
                    Ok(Place::Inside | Place::OnEdge(_) | Place::OnVertex(_))
                )
                .then_some(x)?
            }
            _ => return None,
        },
        Entity::Body => {
            // A body of one sphere face.
            let mut faces = body.faces();
            let f = faces.next()?;
            if faces.next().is_some() {
                return None;
            }
            let s = Side {
                entity: Entity::Face(f),
                ..*b
            };
            return round(a, &s);
        }
        Entity::Vertex(_) => return None,
    };
    let x = b.world(far);
    Some(Distance {
        distance: Value::Exact(p.distance(x)),
        points: [p, x],
    })
}

fn corners(p: &Prim) -> Vec<Point3> {
    match *p {
        Prim::Point(q) => vec![q],
        Prim::Segment(s) => s.to_vec(),
        Prim::Triangle(t) => t.to_vec(),
    }
}

/// `rounds` counts the mesh rounds taken (tests pin the starting chord).
fn meshed(
    a: &Side<'_>,
    b: &Side<'_>,
    opts: &DistanceOptions,
    meter: &Meter,
    rounds: &mut usize,
) -> Result<Distance, Error> {
    let loose = size_of(&a.bbox().union(&b.bbox()));
    sized(loose, |size, shrink| {
        meshed_at(a, b, opts, [size, loose], shrink, meter, rounds)
    })
}

/// [`meshed`]'s rounds, its chords and target from `size`; `loose` scales
/// the rounding allowed for, as for [`super::distance`].
fn meshed_at(
    a: &Side<'_>,
    b: &Side<'_>,
    opts: &DistanceOptions,
    [size, loose]: [f64; 2],
    shrink: bool,
    meter: &Meter,
    rounds: &mut usize,
) -> Result<Sized<Distance>, Error> {
    let target = opts.tolerance * size;
    // The gap is at least both chords, so no coarser round could reach
    // the target: start at a quarter of it.
    let mut chord = (target / 4.0).max(10.0 * LINEAR_RESOLUTION);
    let mut last = None;
    for round in 0..ROUNDS {
        *rounds += 1;
        meter.charge(1).map_err(|_| Error::Cancelled)?;
        let ma = mesh_of(a, chord, meter)?;
        let mb = mesh_of(b, chord, meter)?;
        if round == 0
            && shrink
            && let Some(own) = smaller(&[(a, ma.as_ref()), (b, mb.as_ref())], chord, size)
        {
            return Ok(Sized::Smaller(own));
        }
        let (pa, ha) = a.pieces(ma.as_ref());
        let (pb, hb) = b.pieces(mb.as_ref());
        let xa: Vec<(Point3, u32)> = pa
            .iter()
            .flat_map(|p| corners(&p.prim).into_iter().map(move |q| (q, p.tag)))
            .collect();
        let xb: Vec<(Point3, u32)> = pb
            .iter()
            .flat_map(|p| corners(&p.prim).into_iter().map(move |q| (q, p.tag)))
            .collect();
        meter
            .charge((xa.len() + xb.len()) as u64)
            .map_err(|_| Error::Cancelled)?;
        let (far, (qa, ta), (qb, tb)) = far_pair(&xa, &xb).ok_or(MeasureError::Unsupported)?;
        let slack = |s: &Side<'_>| {
            if matches!(s.entity, Entity::Vertex(_)) {
                0.0
            } else {
                chord
            }
        };
        let upper = far + slack(a) + slack(b) + a.tolerance() + b.tolerance() + 1e-12 * loose;
        let (mut xa_, mut at_a) = a.lift(qa, ha[ta as usize]);
        let (mut xb_, mut at_b) = b.lift(qb, hb[tb as usize]);
        let mut lower = xa_.distance(xb_);
        for _ in 0..40 {
            meter.charge(1).map_err(|_| Error::Cancelled)?;
            let mut moved = false;
            if let Some((p, at)) = farther(b, xa_, at_b)
                && p.distance(xa_) > lower
            {
                (xb_, at_b, lower, moved) = (p, at, p.distance(xa_), true);
            }
            if let Some((p, at)) = farther(a, xb_, at_a)
                && p.distance(xb_) > lower
            {
                let d = p.distance(xb_);
                moved |= d - lower > 1e-15 * loose;
                (xa_, at_a, lower) = (p, at, d);
            }
            if !moved {
                break;
            }
        }
        let gap = (upper - lower).max(0.0);
        last = Some(Distance {
            distance: Value::Bounded {
                value: lower,
                bound: gap,
            },
            points: [xa_, xb_],
        });
        let next = chord / 4.0;
        if gap <= target || next < 10.0 * LINEAR_RESOLUTION {
            break;
        }
        chord = next;
    }
    last.map(Sized::Done)
        .ok_or_else(|| MeasureError::Unsupported.into())
}

/// A box tree's node over a range of points.
struct Node {
    lo: [f64; 3],
    hi: [f64; 3],
    kids: Option<[usize; 2]>,
    items: std::ops::Range<usize>,
}

/// A box tree over `pts`, reordered: each node split at the median of its
/// box's longest axis until 16 points or fewer. Deterministic.
fn tree(pts: &mut [(Point3, u32)]) -> Vec<Node> {
    fn build(pts: &mut [(Point3, u32)], from: usize, nodes: &mut Vec<Node>) -> usize {
        let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        for (p, _) in pts.iter() {
            let a = p.to_array();
            for k in 0..3 {
                lo[k] = lo[k].min(a[k]);
                hi[k] = hi[k].max(a[k]);
            }
        }
        let me = nodes.len();
        nodes.push(Node {
            lo,
            hi,
            kids: None,
            items: from..from + pts.len(),
        });
        if pts.len() > 16 {
            let k = (0..3)
                .max_by(|&i, &j| (hi[i] - lo[i]).total_cmp(&(hi[j] - lo[j])))
                .unwrap_or(0);
            pts.sort_by(|x, y| {
                x.0.to_array()[k]
                    .total_cmp(&y.0.to_array()[k])
                    .then(x.1.cmp(&y.1))
            });
            let mid = pts.len() / 2;
            let (l, r) = pts.split_at_mut(mid);
            let a = build(l, from, nodes);
            let b = build(r, from + mid, nodes);
            nodes[me].kids = Some([a, b]);
        }
        me
    }
    let mut nodes = Vec::new();
    if !pts.is_empty() {
        build(pts, 0, &mut nodes);
    }
    nodes
}

/// The most any point of one box can be from any point of the other.
fn reach(a: &Node, b: &Node) -> f64 {
    let mut s = 0.0;
    for k in 0..3 {
        let g = (a.hi[k] - b.lo[k]).abs().max((b.hi[k] - a.lo[k]).abs());
        s += g * g;
    }
    s.sqrt()
}

/// A key a heap orders by: the reach, then the node pair (a total order).
#[derive(PartialEq)]
struct Key(f64, usize, usize);
impl Eq for Key {}
impl PartialOrd for Key {
    fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Key {
    fn cmp(&self, o: &Self) -> std::cmp::Ordering {
        self.0
            .total_cmp(&o.0)
            .then(o.1.cmp(&self.1))
            .then(o.2.cmp(&self.2))
    }
}

/// A pair's distance and its two points, each with its piece's tag.
type FarPair = (f64, (Point3, u32), (Point3, u32));

/// The farthest pair of points between `a` and `b`, best first: pairs of
/// nodes in order of their reach, until none can beat the best found.
fn far_pair(a: &[(Point3, u32)], b: &[(Point3, u32)]) -> Option<FarPair> {
    let (mut a, mut b) = (a.to_vec(), b.to_vec());
    let (ta, tb) = (tree(&mut a), tree(&mut b));
    if ta.is_empty() || tb.is_empty() {
        return None;
    }
    let mut heap = std::collections::BinaryHeap::new();
    heap.push(Key(reach(&ta[0], &tb[0]), 0, 0));
    let mut best: Option<FarPair> = None;
    while let Some(Key(r, i, j)) = heap.pop() {
        if best.is_some_and(|b| r <= b.0) {
            break;
        }
        let (n, m) = (&ta[i], &tb[j]);
        match (n.kids, m.kids) {
            (None, None) => {
                for p in &a[n.items.clone()] {
                    for q in &b[m.items.clone()] {
                        let d = p.0.distance(q.0);
                        if best.is_none_or(|b| d > b.0) {
                            best = Some((d, *p, *q));
                        }
                    }
                }
            }
            (Some([x, y]), None) => {
                heap.push(Key(reach(&ta[x], m), x, j));
                heap.push(Key(reach(&ta[y], m), y, j));
            }
            (None, Some([x, y])) => {
                heap.push(Key(reach(n, &tb[x]), i, x));
                heap.push(Key(reach(n, &tb[y]), i, y));
            }
            (Some([x, y]), Some([u, w])) => {
                let wide = |q: &Node| (0..3).map(|k| q.hi[k] - q.lo[k]).fold(0.0, f64::max);
                if wide(n) >= wide(m) {
                    heap.push(Key(reach(&ta[x], m), x, j));
                    heap.push(Key(reach(&ta[y], m), y, j));
                } else {
                    heap.push(Key(reach(n, &tb[u]), i, u));
                    heap.push(Key(reach(n, &tb[w]), i, w));
                }
            }
        }
    }
    best
}

/// The point of the entity farthest from `x` (placed) that Newton's method
/// finds from `at`, or `None` where it doesn't move or leaves the entity.
fn farther(s: &Side<'_>, x: Point3, at: At) -> Option<(Point3, At)> {
    let b = s.body;
    let q = s.local(x);
    match at {
        At::Fixed => None,
        At::Edge(e, t) => {
            let edge = &b.edges[e];
            let c = &b.curves[edge.curve];
            let t = away_curve(c, q, t, edge.interval);
            Some((s.world(c.point(t)), At::Edge(e, t)))
        }
        At::Face(f, uv) => {
            let sf = &b.surfaces[b.faces[f].surface];
            let uv = away_surface(sf, q, uv)?;
            matches!(
                point_in_face(b, f, uv),
                Ok(Place::Inside | Place::OnEdge(_) | Place::OnVertex(_))
            )
            .then(|| (s.world(sf.point(uv.x, uv.y)), At::Face(f, uv)))
        }
    }
}

/// Newton's method up `|C(t) − q|²` from `t` inside `range`, while it
/// curves down.
fn away_curve(c: &Curve, q: Point3, mut t: f64, [lo, hi]: [f64; 2]) -> f64 {
    for _ in 0..32 {
        let e = c.eval(t);
        let r = e.point - q;
        let g = r.dot(e.d1);
        let h = e.d1.dot(e.d1) + r.dot(e.d2);
        if h >= 0.0 {
            break;
        }
        let next = (t - g / h).clamp(lo, hi);
        let done = (next - t).abs() <= 1e-15 * (1.0 + t.abs());
        t = next;
        if done {
            break;
        }
    }
    t
}

/// Newton's method up `|S(u, v) − q|²` from `uv`, while its Hessian is
/// negative definite.
fn away_surface(s: &Surface, q: Point3, mut uv: Point2) -> Option<Point2> {
    let [[u0, u1], [v0, v1]] = s.domain();
    for _ in 0..32 {
        let e = s.eval(uv.x, uv.y);
        let r = e.point - q;
        let (gu, gv) = (r.dot(e.du), r.dot(e.dv));
        let (a, bb, c) = (
            e.du.dot(e.du) + r.dot(e.duu),
            e.du.dot(e.dv) + r.dot(e.duv),
            e.dv.dot(e.dv) + r.dot(e.dvv),
        );
        let det = a * c - bb * bb;
        if a >= 0.0 || det <= 0.0 || !det.is_finite() {
            break;
        }
        let du = (c * gu - bb * gv) / det;
        let dv = (a * gv - bb * gu) / det;
        let next = Point2::new((uv.x - du).clamp(u0, u1), (uv.y - dv).clamp(v0, v1));
        let done = (next - uv).length() <= 1e-15 * (1.0 + uv.to_vector().length());
        uv = next;
        if done {
            break;
        }
    }
    uv.x.is_finite().then_some(uv)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::Vector3;
    use crate::name::OpKey;
    use crate::primitive;

    fn at(x: f64, y: f64, z: f64) -> Rigid {
        Rigid::translation(Vector3::new(x, y, z))
    }

    #[test]
    fn polytopes_vertices_and_a_ball_are_exact() {
        let o = DistanceOptions::default();
        let (block, _) = primitive::block(OpKey(1), 1.0, 2.0, 3.0, &Rigid::IDENTITY).unwrap();
        // Two blocks: the farthest pair is a pair of corners.
        let d = farthest(
            (&block, Entity::Body, &Rigid::IDENTITY),
            (&block, Entity::Body, &at(5.0, 0.0, 0.0)),
            &o,
        )
        .unwrap();
        let mut best = 0.0f64;
        for v in block.vertices() {
            for w in block.vertices() {
                let p = block.vertices[v].point;
                let q = at(5.0, 0.0, 0.0).apply_point(block.vertices[w].point);
                best = best.max(p.distance(q));
            }
        }
        assert_eq!(d.distance, Value::Exact(best));
        assert!((d.points[0].distance(d.points[1]) - best).abs() <= 1e-12);
        // A vertex and a ball: through the centre, the radius further.
        let (ball, _) = primitive::sphere(OpKey(2), 0.5, &Rigid::IDENTITY).unwrap();
        let v = block.vertices().next().unwrap();
        let p = block.vertices[v].point;
        let d = farthest(
            (&block, Entity::Vertex(v), &at(3.0, 0.0, 0.0)),
            (&ball, Entity::Body, &Rigid::IDENTITY),
            &o,
        )
        .unwrap();
        let want = at(3.0, 0.0, 0.0).apply_point(p).to_vector().length() + 0.5;
        assert!(
            matches!(d.distance, Value::Exact(x) if (x - want).abs() <= 1e-12),
            "{d:?}"
        );
        // Closed forms only refuses a pair it would mesh.
        let only = DistanceOptions {
            closed_only: true,
            ..o
        };
        assert!(
            farthest(
                (&ball, Entity::Body, &Rigid::IDENTITY),
                (&ball, Entity::Body, &at(3.0, 0.0, 0.0)),
                &only
            )
            .is_err()
        );
    }

    #[test]
    fn two_balls_farthest_apart_within_the_bound() {
        let (ball, _) = primitive::sphere(OpKey(1), 0.5, &Rigid::IDENTITY).unwrap();
        let o = DistanceOptions::default();
        let d = farthest(
            (&ball, Entity::Body, &Rigid::IDENTITY),
            (&ball, Entity::Body, &at(3.0, 0.0, 0.0)),
            &o,
        )
        .unwrap();
        // Centre to centre, and a radius past each.
        assert!(d.distance.holds(4.0, 1e-9), "{d:?}");
        assert!(matches!(d.distance, Value::Bounded { .. }));
        assert!(d.distance.bound() <= 1e-4 * 4.0, "{d:?}");
        assert!((d.points[0].distance(d.points[1]) - d.distance.value()).abs() <= 1e-12);
        // One thread and many: the same bits (coarser, for a debug build's
        // time).
        let o = DistanceOptions {
            tolerance: 1e-2,
            ..o
        };
        let pool = |n| {
            rayon::ThreadPoolBuilder::new()
                .num_threads(n)
                .build()
                .unwrap()
        };
        let f = || {
            farthest(
                (&ball, Entity::Body, &Rigid::IDENTITY),
                (&ball, Entity::Body, &at(3.0, 0.0, 0.0)),
                &o,
            )
            .unwrap()
        };
        assert_eq!(pool(1).install(f), pool(4).install(f));
    }

    /// The meshes start at a quarter of the target's chord: one round
    /// reaches it. At 2e-3 of the size, a thousandth of the size (the
    /// old start) leaves the gap of two chords above the target.
    #[test]
    fn the_mesh_reaches_its_target_in_one_round() {
        let (ball, _) = primitive::sphere(OpKey(1), 0.5, &Rigid::IDENTITY).unwrap();
        let o = DistanceOptions {
            tolerance: 2e-3,
            ..DistanceOptions::default()
        };
        let a = Side::new((&ball, Entity::Body, &Rigid::IDENTITY)).unwrap();
        let place = at(3.0, 0.0, 0.0);
        let b = Side::new((&ball, Entity::Body, &place)).unwrap();
        let mut rounds = 0;
        let d =
            crate::work::run(&Work::unlimited(), |m| meshed(&a, &b, &o, m, &mut rounds)).unwrap();
        assert!(d.distance.holds(4.0, 1e-9), "{d:?}");
        assert_eq!(rounds, 1);
    }
}
