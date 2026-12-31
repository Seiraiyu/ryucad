//! What recognition reads of faces and edges: planes and cylinders with
//! their outward normals, the faces either side of an edge, and the
//! tolerances a comparison adds.

use crate::geom::{Curve, Frame, Point3, Surface, UnitVector3, Vector3, polar_angle};
use crate::interval::Interval;
use crate::math;
use crate::topo::{Body, EdgeId, FaceId, FinId, Sense};
use core::f64::consts::{PI, TAU};

/// A planar face's plane: a point on it and its outward normal.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Flat {
    pub(super) origin: Point3,
    pub(super) normal: UnitVector3,
}

impl Flat {
    /// The signed distance of `p` along the outward normal.
    pub(super) fn height(&self, p: Point3) -> f64 {
        (p - self.origin).dot(self.normal.get())
    }
}

/// A cylindrical face's cylinder: its frame, radius and the face's sense
/// (`Reversed` faces its axis: a bend's inner side).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Round {
    pub(super) frame: Frame,
    pub(super) radius: f64,
    pub(super) sense: Sense,
}

pub(super) fn flat(b: &Body, f: FaceId) -> Option<Flat> {
    let face = &b.faces[f];
    let Surface::Plane(p) = &b.surfaces[face.surface] else {
        return None;
    };
    let z = p.frame().z();
    let normal = match face.sense {
        Sense::Forward => z,
        Sense::Reversed => -z,
    };
    Some(Flat {
        origin: p.frame().origin(),
        normal,
    })
}

pub(super) fn round(b: &Body, f: FaceId) -> Option<Round> {
    let face = &b.faces[f];
    let s = &b.surfaces[face.surface];
    let Surface::Cylinder(c) = s else {
        return None;
    };
    Some(Round {
        frame: *s.frame()?,
        radius: c.radius(),
        sense: face.sense,
    })
}

/// The face of a fin's loop.
pub(super) fn face_of(b: &Body, fin: FinId) -> FaceId {
    b.loops[b.fins[fin].loop_].face
}

/// The faces using an edge, in fin order (two for a manifold body).
pub(super) fn faces_of(b: &Body, e: EdgeId) -> Vec<FaceId> {
    b.edge_fins(e).map(|fin| face_of(b, fin)).collect()
}

/// The other face along an edge from `f`, for a manifold body.
pub(super) fn across(b: &Body, e: EdgeId, f: FaceId) -> Option<FaceId> {
    let faces = faces_of(b, e);
    match faces.as_slice() {
        [x, y] if *x == f => Some(*y),
        [x, y] if *y == f => Some(*x),
        _ => None,
    }
}

/// The fins of a face, loop by loop.
pub(super) fn fins_of(b: &Body, f: FaceId) -> Vec<FinId> {
    b.face_loops(f).flat_map(|l| b.loop_fins(l)).collect()
}

/// The edges of a face, sorted, each once.
pub(super) fn edges_of(b: &Body, f: FaceId) -> Vec<EdgeId> {
    let mut out: Vec<EdgeId> = fins_of(b, f).iter().map(|&x| b.fins[x].edge).collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// The faces sharing an edge with `f`, sorted, each once.
pub(super) fn neighbours(b: &Body, f: FaceId) -> Vec<FaceId> {
    let mut out: Vec<FaceId> = edges_of(b, f)
        .into_iter()
        .filter_map(|e| across(b, e, f))
        .filter(|&g| g != f)
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// The largest tolerance of a face's edges and vertices: what any
/// comparison about the face adds to the caller's.
pub(super) fn face_tolerance(b: &Body, f: FaceId) -> f64 {
    let mut t: f64 = 0.0;
    for e in edges_of(b, f) {
        let edge = &b.edges[e];
        t = t
            .max(edge.tolerance.get())
            .max(b.vertices[edge.start].tolerance.get())
            .max(b.vertices[edge.end].tolerance.get());
    }
    t
}

pub(super) fn edge_tolerance(b: &Body, e: EdgeId) -> f64 {
    let edge = &b.edges[e];
    edge.tolerance
        .get()
        .max(b.vertices[edge.start].tolerance.get())
        .max(b.vertices[edge.end].tolerance.get())
}

/// The edge's end points.
pub(super) fn ends(b: &Body, e: EdgeId) -> [Point3; 2] {
    let edge = &b.edges[e];
    [b.vertices[edge.start].point, b.vertices[edge.end].point]
}

/// Whether an edge is straight and a face `on` accepts meets each of its
/// ends. A straight edge of the sheet from one side of a flange to the
/// other, or along one, lies in that flange; this tells so from the
/// topology alone.
pub(super) fn ends_meet(b: &Body, e: EdgeId, on: impl Fn(FaceId) -> bool) -> bool {
    let edge = &b.edges[e];
    matches!(b.curves[edge.curve], Curve::Line(_))
        && [edge.start, edge.end].iter().all(|&v| {
            b.vertex_edges(v)
                .iter()
                .any(|&x| faces_of(b, x).into_iter().any(&on))
        })
}

/// The point at the middle of an edge's interval.
pub(super) fn middle(b: &Body, e: EdgeId) -> Point3 {
    let edge = &b.edges[e];
    let [t0, t1] = edge.interval;
    b.curves[edge.curve].point(0.5 * (t0 + t1))
}

/// Whether two unit directions are parallel or opposite within `angle`.
pub(super) fn parallel(a: UnitVector3, b: UnitVector3, angle: f64) -> bool {
    a.get().cross(b.get()).length() <= angle
}

/// The angle of a point about a frame's axis, from its `x`, in `[0, 2π)`.
pub(super) fn angle_of(frame: &Frame, p: Point3) -> f64 {
    let l = frame.to_local(p);
    polar_angle(l.y, l.x)
}

/// The distance of a point from a frame's axis.
pub(super) fn axis_distance(frame: &Frame, p: Point3) -> f64 {
    let l = frame.to_local(p);
    crate::math::hypot(l.x, l.y)
}

/// `a` moved by whole turns to lie as near `to` as it can.
pub(super) fn unwrap(a: f64, to: f64) -> f64 {
    a + TAU * ((to - a) / TAU).round()
}

/// The range of `u` a face's pcurves cover on a surface periodic in `u`,
/// each moved by whole periods next to the first: `None` for a fin with
/// no pcurve.
pub(super) fn u_range(b: &Body, f: FaceId) -> Option<[f64; 2]> {
    let mut out: Option<[f64; 2]> = None;
    for fin in fins_of(b, f) {
        let fi = &b.fins[fin];
        let pc = fi.pcurve?;
        let [s0, s1] = b.edges[fi.edge].interval.map(|t| pc.param(t));
        let bx = b.curves2[pc.curve].bounds([s0.min(s1), s0.max(s1)]);
        let [lo, hi] = [bx.min().x, bx.max().x];
        let shift = match out {
            None => 0.0,
            Some([a, z]) => unwrap(0.5 * (lo + hi), 0.5 * (a + z)) - 0.5 * (lo + hi),
        };
        let (lo, hi) = (lo + shift, hi + shift);
        out = Some(match out {
            None => [lo, hi],
            Some([a, z]) => [a.min(lo), z.max(hi)],
        });
    }
    out
}

/// Whether an edge is a straight line parallel to a frame's axis at
/// `radius` from it, within `eps`: the angle about the axis it lies at.
pub(super) fn axial_line(b: &Body, e: EdgeId, frame: &Frame, radius: f64, eps: f64) -> Option<f64> {
    let edge = &b.edges[e];
    if !matches!(b.curves[edge.curve], Curve::Line(_)) {
        return None;
    }
    let [p, q] = ends(b, e);
    for x in [p, q] {
        if (axis_distance(frame, x) - radius).abs() > eps {
            return None;
        }
    }
    let (a, c) = (angle_of(frame, p), angle_of(frame, q));
    let c = unwrap(c, a);
    ((a - c).abs() * radius <= eps).then_some(0.5 * (a + c))
}

/// Whether two planar faces on parallel planes overlap seen along `normal`:
/// their certified extents ([`extent_along`]) along two directions square
/// to it share more than `eps` both ways. The extents hold the faces, so
/// faces that don't overlap this way certainly don't face each other across
/// the sheet.
pub(super) fn overlap_along(b: &Body, f: FaceId, g: FaceId, normal: UnitVector3, eps: f64) -> bool {
    let Ok(frame) = Frame::new(Point3::ORIGIN, normal.get(), any_square(normal)) else {
        return true;
    };
    [frame.x().get(), frame.y().get()].into_iter().all(|d| {
        let (p, q) = (extent_along(b, f, d), extent_along(b, g, d));
        p[1].min(q[1]) - p[0].max(q[0]) > eps
    })
}

/// Bounds on `p · d` over a planar face, certified: a linear function on a
/// bounded planar region is least and greatest on its boundary, so they are
/// its edges' ([`curve_along`]), each grown by the edge's tolerance, and its
/// lone vertices'. An arc counts by the arc: [`crate::intersect::face_box`]
/// takes its whole circle, which carries a flange's end face past the end of
/// its bend (#2282).
fn extent_along(b: &Body, f: FaceId, d: Vector3) -> [f64; 2] {
    let mut out = [f64::INFINITY, f64::NEG_INFINITY];
    let mut add = |x: Interval, tolerance: f64| {
        let t = Interval::point(tolerance);
        out = [out[0].min((x - t).lo()), out[1].max((x + t).hi())];
    };
    for l in b.face_loops(f) {
        if let Some(v) = b.loops[l].vertex {
            let v = &b.vertices[v];
            add(dot(v.point.to_vector(), d), v.tolerance.get());
        }
        for fin in b.loop_fins(l) {
            let e = &b.edges[b.fins[fin].edge];
            add(
                curve_along(&b.curves[e.curve], e.interval, d),
                e.tolerance.get(),
            );
        }
    }
    out
}

/// `p · d` over a curve's points for parameters in `[t0, t1]`, enclosed.
///
/// On a circle it is `o · d + a cos t + b sin t`, with `a = r x · d` and
/// `b = r y · d`. For any angle `φ` that is `o · d + (a cos φ + b sin φ)
/// cos(t - φ) + (b cos φ - a sin φ) sin(t - φ)`, so the enclosure holds
/// whatever `φ` is; `φ` near `atan2(b, a)` makes the last term vanish and
/// the enclosure tight. A line is linear in `t`; any other curve takes its
/// box.
fn curve_along(c: &Curve, [t0, t1]: [f64; 2], d: Vector3) -> Interval {
    let range = Interval::point(t0).hull(Interval::point(t1));
    match c {
        Curve::Line(l) => dot(l.origin().to_vector(), d) + range * dot(l.dir().get(), d),
        Curve::Circle(k) => {
            let (f, r) = (k.frame(), Interval::point(k.radius()));
            let (a, b) = (r * dot(f.x().get(), d), r * dot(f.y().get(), d));
            let phase = Interval::point(math::atan2(b.lo(), a.lo()));
            let (cos, sin) = (phase.cos(), phase.sin());
            let t = range - phase;
            dot(f.origin().to_vector(), d)
                + (a * cos + b * sin) * t.cos()
                + (b * cos - a * sin) * t.sin()
        }
        _ => {
            let bx = c.bounds([t0, t1]);
            let (lo, hi) = (bx.min(), bx.max());
            let side = |lo: f64, hi: f64| Interval::point(lo).hull(Interval::point(hi));
            side(lo.x, hi.x) * Interval::point(d.x)
                + side(lo.y, hi.y) * Interval::point(d.y)
                + side(lo.z, hi.z) * Interval::point(d.z)
        }
    }
}

/// `a · b`, enclosed.
fn dot(a: Vector3, b: Vector3) -> Interval {
    let p = |x: f64, y: f64| Interval::point(x) * Interval::point(y);
    p(a.x, b.x) + p(a.y, b.y) + p(a.z, b.z)
}

/// A direction square to `n`.
fn any_square(n: UnitVector3) -> Vector3 {
    let v = n.get();
    if v.x.abs() < 0.9 {
        Vector3::new(1.0, 0.0, 0.0)
    } else {
        Vector3::new(0.0, 1.0, 0.0)
    }
}

/// Half a turn: the largest bend.
pub(super) const HALF_TURN: f64 = PI;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::Circle;
    use core::f64::consts::FRAC_PI_2;

    /// An arc's extent holds every point of the arc and is tight, turned,
    /// far from the origin and past a whole turn alike.
    #[test]
    fn an_arcs_extent_holds_it_and_no_more() {
        let r = 0.003;
        for k in 0..24 {
            let turn = 0.27 * f64::from(k);
            let (sin, cos) = math::sin_cos(turn);
            let frame = Frame::new(
                Point3::new(410.0, -0.07, 3.0),
                Vector3::new(1.0, 0.0, 0.0),
                Vector3::new(0.0, cos, sin),
            )
            .unwrap();
            let c = Curve::Circle(Circle::new(frame, r).unwrap());
            for range in [[0.0, FRAC_PI_2], [-0.4, 0.3], [5.0, 7.5], [1.0, 1.0 + TAU]] {
                for d in [Vector3::new(0.0, 1.0, 0.0), Vector3::new(0.6, 0.0, 0.8)] {
                    let x = curve_along(&c, range, d);
                    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
                    for i in 0..=1000 {
                        let t = range[0] + (range[1] - range[0]) * f64::from(i) / 1000.0;
                        // Relative to the centre, where a point rounds least.
                        let y = dot(frame.origin().to_vector(), d)
                            + dot(frame.radial(t.min(range[1])) * r, d);
                        assert!(x.lo() <= y.hi() && y.lo() <= x.hi());
                        lo = lo.min(y.lo());
                        hi = hi.max(y.hi());
                    }
                    assert!(lo - x.lo() < 1e-7 && x.hi() - hi < 1e-7, "{x:?} {lo} {hi}");
                }
            }
        }
    }

    /// The end of a bend stops at its bend line, where its circle runs on
    /// a radius past it (#2282).
    #[test]
    fn a_quarter_stops_where_its_circle_runs_on() {
        let frame = Frame::new(
            Point3::ORIGIN,
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, -1.0),
        )
        .unwrap();
        let c = Curve::Circle(Circle::new(frame, 0.003).unwrap());
        let x = curve_along(&c, [0.0, FRAC_PI_2], Vector3::new(0.0, 1.0, 0.0));
        assert!(x.lo() <= 0.0 && x.lo() > -1e-15, "{x:?}");
        assert!(x.hi() >= 0.003 && x.hi() < 0.003 + 1e-15, "{x:?}");
    }
}
