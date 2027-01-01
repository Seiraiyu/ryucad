//! Fitting intersection curves and pcurves, with certified tolerances.
//!
//! A branch is fitted by cubic Hermite interpolation through samples on
//! both surfaces, each with its tangent: in model space by chord length,
//! and on each surface by the same parameter, so the curve and its two
//! pcurves share one. Each span is then bounded:
//!
//! - its distance from each surface through that surface's implicit form
//!   along the span ([`Implicit::on_piece`] and
//!   [`Implicit::distance_bound`]);
//! - the distance between a pcurve's image and the curve at the same
//!   parameter, `g(x) = S(P(x)) - C(x)`, by Taylor's theorem on pieces of
//!   the span: `|g| <= |g(m)| + |g'(m)| r + M r² / 2`, `m` the piece's
//!   middle, `r` its half-width and `M` a certified bound on `|g''|` from
//!   the surface's derivative bounds and the hulls of the pcurve's and
//!   the curve's derivatives.
//!
//! A pipe has no implicit form: its side of a branch is sampled through
//! its distance from its spine, and its distance from a span is certified
//! by the pcurve's bound alone (the span is within that of the pipe's
//! points along the pcurve). Any other surface with no implicit form (a
//! NURBS, a swept surface) is read the same way, through its signed
//! distance from its foot.
//!
//! A span whose bound exceeds [`LINEAR_RESOLUTION`] gets a new sample in
//! its middle, put on both surfaces by Newton's method, until every span
//! passes. The worst bound, never below resolution, is the tolerance; a
//! branch that can't get within `10 × LINEAR_RESOLUTION` is
//! [`Failure::Uncertain`]. A pcurve for an exact curve is fitted the same
//! way, by the curve's own parameter.

use super::implicit::Implicit;
use super::sheet_cs::norm_hi;
use super::ss_trace::Traced;
use super::{Failure, SLACK};
use crate::geom::chain3::Piece3;
use crate::geom::sheet::Sheet;
use crate::geom::{
    BezierCurve, Curve, Curve2, Hom, KnotVector, NurbsCurve, NurbsCurve2, Pipe, Point2, Point3,
    Surface, Vector2, Vector3,
};
use crate::geom::{cos_abs_max, cos_range};
use crate::interval::Interval;
use crate::math;
use crate::tol::LINEAR_RESOLUTION;
use crate::work::{Meter, Scope};

/// The most samples a fit may use.
const MAX_SAMPLES: usize = 20_000;

/// How many rounds of splitting spans a fit may take.
const MAX_ROUNDS: usize = 40;

/// The most a sample's tangent may turn from the last one's, in radians,
/// before a sample goes between them.
const MAX_TURN: f64 = 0.25;

/// The least sine of the angle between two surfaces' normals at which
/// the way their cross product runs is told: nearer to parallel it is
/// rounding.
const CLEAR: f64 = 1e-6;

/// How many times a span may be halved while bounding it.
const MAX_HALVINGS: u32 = 12;

/// A fitted branch: the curve, its pcurve on each surface by the same
/// parameter, and its certified tolerance.
#[derive(Clone, Debug)]
pub(crate) struct Fitted {
    pub(crate) curve: NurbsCurve,
    pub(crate) pcurves: [NurbsCurve2; 2],
    pub(crate) tolerance: f64,
}

/// A point of the curve, with its derivative by the fit's parameter, and
/// the same on each surface's parameters.
#[derive(Clone, Copy, Debug)]
struct Sample {
    s: f64,
    p: Point3,
    d: Vector3,
    uv: [Point2; 2],
    duv: [Vector2; 2],
    /// Whether the tangent runs the way the surfaces' normals' cross
    /// product does, which is one way along a whole regular branch; none
    /// where the normals are within [`CLEAR`] of parallel, or at a pole or
    /// an apex ([`at_pole`]).
    way: Option<bool>,
}

/// `x` moved by whole periods to lie within half a period of `near`.
fn unwrap(near: f64, x: f64, period: Option<f64>) -> f64 {
    match period {
        Some(p) => x + ((near - x) / p).round() * p,
        None => x,
    }
}

/// Parameters `x` on `s`, each periodic one unwrapped next to `near`.
fn unwrapped(s: &Surface, x: Point2, near: Point2) -> Point2 {
    let (pu, pv) = s.periods();
    Point2::new(unwrap(near.x, x.x, pu), unwrap(near.y, x.y, pv))
}

/// The parameters of the point of `s` nearest `p`, each periodic one
/// unwrapped next to `near`.
fn uv_near(s: &Surface, p: Point3, near: Option<Point2>) -> Point2 {
    let (u, v) = s.project(p).param;
    match near {
        None => Point2::new(u, v),
        Some(q) => {
            let (pu, pv) = s.periods();
            Point2::new(unwrap(q.x, u, pu), unwrap(q.y, v, pv))
        }
    }
}

/// A foot of `p` on `s` near `near`, by Gauss-Newton steps on `|p - S|`
/// kept inside a bounded domain: a local stand-in for projection where a
/// global one is costly (a NURBS) and a neighbouring sample's parameters
/// are known. `None` where the steps don't settle.
fn local_foot(s: &Surface, p: Point3, near: Point2) -> Option<Point2> {
    let [du, dv] = s.domain();
    let (pu, pv) = s.periods();
    let keep = |x: f64, d: [f64; 2], period: Option<f64>| {
        if period.is_some() {
            x
        } else {
            x.clamp(d[0], d[1])
        }
    };
    let (mut u, mut v) = (near.x, near.y);
    for _ in 0..20 {
        let e = s.eval(u, v);
        let w = p - e.point;
        let (g11, g12, g22) = (e.du.dot(e.du), e.du.dot(e.dv), e.dv.dot(e.dv));
        let det = g11 * g22 - g12 * g12;
        if !(det > 0.0 && det.is_finite()) {
            return None;
        }
        let (r1, r2) = (e.du.dot(w), e.dv.dot(w));
        let (a, b) = ((g22 * r1 - g12 * r2) / det, (g11 * r2 - g12 * r1) / det);
        let (nu, nv) = (keep(u + a, du, pu), keep(v + b, dv, pv));
        if !(nu.is_finite() && nv.is_finite()) {
            return None;
        }
        let done =
            (nu - u).abs() <= 1e-15 * (1.0 + u.abs()) && (nv - v).abs() <= 1e-15 * (1.0 + v.abs());
        (u, v) = (nu, nv);
        if done {
            return Some(Point2::new(u, v));
        }
    }
    // Near a pole, where `S_u` all but vanishes, steps can swing the
    // parameter round and round: projection decides instead.
    None
}

/// The parameter velocity on `s` at `uv` of a curve with velocity `d`:
/// the least-squares solution of `S_u du + S_v dv = d`. `None` where the
/// partials are dependent (a pole, an apex).
fn uv_velocity(s: &Surface, uv: Point2, d: Vector3) -> Option<Vector2> {
    let e = s.eval(uv.x, uv.y);
    let (a, b, c) = (e.du.dot(e.du), e.du.dot(e.dv), e.dv.dot(e.dv));
    let det = a * c - b * b;
    if det <= 1e-24 * a.max(c).max(1e-300) * a.max(c).max(1e-300) {
        return None;
    }
    let (x, y) = (e.du.dot(d), e.dv.dot(d));
    Some(Vector2::new((c * x - b * y) / det, (a * y - b * x) / det))
}

/// Whether `s` at `uv` is within resolution of a pole or an apex: a whole
/// turn of one parameter (or its whole range) goes no farther. The normal
/// there is any of those round the pole, whichever foot is found.
fn at_pole(s: &Surface, uv: Point2) -> bool {
    let e = s.eval(uv.x, uv.y);
    let ([ru, rv], (pu, pv)) = (s.domain(), s.periods());
    let round = |d: Vector3, r: [f64; 2], period: Option<f64>| {
        d.length() * period.unwrap_or(r[1] - r[0]) <= core::f64::consts::TAU * LINEAR_RESOLUTION
    };
    round(e.du, ru, pu) || round(e.dv, rv, pv)
}

/// Bounds on `|S_u|` and `|S_v|` over a parameter box, in closed form;
/// a pipe's from its frame along the spine.
pub(crate) fn first_bound(s: &Surface, [ru, rv]: [[f64; 2]; 2]) -> (f64, f64) {
    let k = 1.0 + 1e-12;
    let (su, sv) = match s {
        Surface::Plane(_) => (1.0, 1.0),
        Surface::Cylinder(c) => (c.radius(), 1.0),
        Surface::Cone(c) => {
            let (sin, cos) = math::sin_cos(c.half_angle());
            let rho = |v: f64| (c.radius() + v * sin / cos).abs();
            (rho(rv[0]).max(rho(rv[1])), 1.0 / cos)
        }
        Surface::Sphere(c) => (c.radius() * cos_abs_max(rv), c.radius()),
        Surface::Torus(t) => (t.major() + t.minor() * cos_range(rv).1, t.minor()),
        Surface::Pipe(p) => return p.first_bound([ru, rv]),
        Surface::Nurbs(n) => {
            let [du, dv] = n.first_bound([ru, rv]);
            (du, dv)
        }
        // A swept surface's from its enclosures over jets.
        _ => match Sheet::of(s).jet_box([ru, rv]) {
            Some(p) => (norm_hi(p.map(|j| j.d[0])), norm_hi(p.map(|j| j.d[1]))),
            None => (f64::INFINITY, f64::INFINITY),
        },
    };
    (su * k, sv * k)
}

/// The control points of a cubic Hermite span, `a + d h / 3` and
/// `b - e h / 3` between its ends.
fn hermite<V>(a: V, da: V, b: V, db: V, h: f64) -> [V; 4]
where
    V: Copy
        + core::ops::Add<Output = V>
        + core::ops::Sub<Output = V>
        + core::ops::Mul<f64, Output = V>,
{
    [a, a + da * (h / 3.0), b - db * (h / 3.0), b]
}

/// A polynomial Bézier piece from its control points.
fn piece<V: Copy>(pts: [V; 4], range: [f64; 2]) -> BezierCurve<V> {
    BezierCurve {
        range,
        pts: pts.iter().map(|&p| Hom { p, w: 1.0 }).collect(),
    }
}

/// The piece over local `[x0, x1]`, reparameterized to `[0, 1]`.
fn sub<V: crate::geom::Coords>(p: &BezierCurve<V>, x0: f64, x1: f64) -> BezierCurve<V> {
    let mut out = p.clone();
    if x1 < 1.0 {
        out = out.split(x1)[0].clone();
    }
    if x0 > 0.0 {
        out = out.split(x0 / x1)[1].clone();
    }
    out
}

/// The value and first derivative of a polynomial Bézier piece at `x`,
/// by de Casteljau's algorithm.
fn eval<V: crate::geom::Coords>(p: &BezierCurve<V>, x: f64) -> (V, V) {
    let mut q: Vec<V> = p.pts.iter().map(|h| h.p).collect();
    let n = q.len() - 1;
    for k in 1..n {
        for i in 0..=n - k {
            q[i] = q[i] * (1.0 - x) + q[i + 1] * x;
        }
    }
    ((q[0] * (1.0 - x) + q[1] * x), (q[1] - q[0]) * n as f64)
}

/// The largest component magnitudes of a polynomial piece's first and
/// second derivatives over its local `[0, 1]`, from their control hulls.
fn derivative_hulls(p: &BezierCurve<Vector2>) -> ([f64; 2], [f64; 2]) {
    let q: Vec<Vector2> = p.pts.iter().map(|h| h.p).collect();
    let n = (q.len() - 1) as f64;
    let d1: Vec<Vector2> = q.windows(2).map(|w| (w[1] - w[0]) * n).collect();
    let d2: Vec<Vector2> = d1.windows(2).map(|w| (w[1] - w[0]) * (n - 1.0)).collect();
    let mag = |v: &[Vector2]| {
        v.iter().fold([0.0f64; 2], |m, x| {
            [m[0].max(x.x.abs()), m[1].max(x.y.abs())]
        })
    };
    (mag(&d1), mag(&d2))
}

/// The largest magnitude of a polynomial 3D piece's second derivative
/// over its local `[0, 1]`.
fn second_hull(p: &Piece3) -> f64 {
    let q: Vec<Vector3> = p.pts.iter().map(|h| h.p).collect();
    let n = (q.len() - 1) as f64;
    let d1: Vec<Vector3> = q.windows(2).map(|w| (w[1] - w[0]) * n).collect();
    d1.windows(2)
        .map(|w| ((w[1] - w[0]) * (n - 1.0)).length())
        .fold(0.0, f64::max)
}

/// The curve a pcurve is checked against, on a span's local parameter
/// `x`: its point and derivative, and a bound on its second derivative
/// over a stretch.
trait Target {
    fn at(&self, x: f64) -> (Point3, Vector3);
    fn second(&self, x0: f64, x1: f64) -> f64;
}

/// A span of the fitted curve itself.
struct SpanTarget<'a>(&'a Piece3);

impl Target for SpanTarget<'_> {
    fn at(&self, x: f64) -> (Point3, Vector3) {
        let (p, d) = eval(self.0, x);
        (Point3::ORIGIN + p, d)
    }

    fn second(&self, x0: f64, x1: f64) -> f64 {
        // The part's hull is by its own parameter, which runs 1 / (x1 -
        // x0) times as fast as the span's.
        let w = x1 - x0;
        second_hull(&sub(self.0, x0, x1)) / (w * w)
    }
}

/// An exact curve over a span `[t0, t1]` of its parameter.
struct CurveTarget<'a> {
    curve: &'a Curve,
    t: [f64; 2],
}

impl Target for CurveTarget<'_> {
    fn at(&self, x: f64) -> (Point3, Vector3) {
        let [t0, t1] = self.t;
        let e = self.curve.eval(t0 + (t1 - t0) * x);
        (e.point, e.d1 * (t1 - t0))
    }

    fn second(&self, x0: f64, x1: f64) -> f64 {
        let [t0, t1] = self.t;
        let h = t1 - t0;
        self.curve.derivative_bound([t0 + h * x0, t0 + h * x1]).d2 * h * h
    }
}

/// A certified bound on `|S(P(x)) - C(x)|` over the span, halving it
/// where the bound is too loose.
fn pcurve_bound(
    s: &Surface,
    p: &BezierCurve<Vector2>,
    c: &dyn Target,
    target: f64,
    meter: &Meter,
) -> f64 {
    fn go(
        s: &Surface,
        p: &BezierCurve<Vector2>,
        c: &dyn Target,
        [x0, x1]: [f64; 2],
        target: f64,
        depth: u32,
        meter: &Meter,
    ) -> f64 {
        // A span certified: an infinite bound certifies nothing.
        if meter.charge(1).is_err() {
            return f64::INFINITY;
        }
        #[cfg(test)]
        BOUND_CALLS.with(|n| n.set(n.get() + 1));
        let part = sub(p, x0, x1);
        let (lo, hi) = part.hull();
        let ranges = [[lo.x, hi.x], [lo.y, hi.y]];
        let (second, (su, sv)) = match s {
            // One pass over the patches gives both.
            Surface::Nurbs(n) => {
                // Charged what bounding its pieces costs (plan 25.D): a
                // span over many patches is many units.
                if meter.charge(n.derivative_bounds_cost(ranges)).is_err() {
                    return f64::INFINITY;
                }
                let (second, [du, dv]) = n.derivative_bounds(ranges);
                (second, (du, dv))
            }
            _ => (s.derivative_bound(ranges), first_bound(s, ranges)),
        };
        let w = x1 - x0;
        let (d1, d2) = derivative_hulls(&part);
        let (u1, v1) = (d1[0] / w, d1[1] / w);
        let (u2, v2) = (d2[0] / (w * w), d2[1] / (w * w));
        let m2 = second.duu * u1 * u1
            + 2.0 * second.duv * u1 * v1
            + second.dvv * v1 * v1
            + su * u2
            + sv * v2
            + c.second(x0, x1);
        let m = (x0 + x1) / 2.0;
        let (q, dq) = eval(p, m);
        let e = s.eval(q.x, q.y);
        let (cp, cd) = c.at(m);
        let g = (e.point - cp).length();
        let dg = (e.du * dq.x + e.dv * dq.y - cd).length();
        let r = w / 2.0;
        let bound = (g + dg * r + m2 * r * r / 2.0) * (1.0 + 1e-9) + SLACK;
        // An infinite derivative bound times a velocity of zero is NaN,
        // which every comparison would pass: it bounds nothing.
        let bound = if bound.is_nan() { f64::INFINITY } else { bound };
        // Halving shrinks the Taylor terms, never the error at the middle:
        // where that alone is most of the target, the span must be split
        // instead.
        if bound <= target || depth == 0 || g > target / 2.0 {
            return bound;
        }
        go(s, p, c, [x0, m], target, depth - 1, meter).max(go(
            s,
            p,
            c,
            [m, x1],
            target,
            depth - 1,
            meter,
        ))
    }
    crate::timing::timed(crate::timing::Phase::LiftBound, || {
        go(s, p, c, [0.0, 1.0], target, MAX_HALVINGS, meter)
    })
}

/// The box of a polynomial piece's `k`-th derivative's control points
/// over its local `[0, 1]`, divided by `w^k` (the derivative by a
/// parameter `w` times as long): its least and greatest corners.
fn derivative_hull<V: crate::geom::Coords>(p: &BezierCurve<V>, k: usize, w: f64) -> (V, V) {
    let mut q: Vec<V> = p.pts.iter().map(|h| h.p).collect();
    for _ in 0..k {
        let n = (q.len() - 1) as f64;
        q = q.windows(2).map(|x| (x[1] - x[0]) * n).collect();
    }
    if q.is_empty() {
        return (V::ZERO, V::ZERO);
    }
    let scale = (0..k).fold(1.0, |acc, _| acc * w);
    let (lo, hi) = q
        .iter()
        .fold((q[0], q[0]), |(lo, hi), &v| (lo.min(v), hi.max(v)));
    (lo / scale, hi / scale)
}

/// An interval from a least and a greatest value, widened by a part in
/// 10¹² for the rounding that made them.
fn widened(lo: f64, hi: f64) -> Interval {
    let pad = 1e-12 * lo.abs().max(hi.abs());
    Interval::new(lo - pad, hi + pad).expect("ordered")
}

/// A certified bound on `|S(P(x)) - C(x)|` over a span for a surface read
/// over jets, halving it where the bound is too loose: as
/// [`pcurve_bound`], but with `g'' = d²S(P)/dx² - C''` enclosed as a
/// vector, so the surface's and the curve's second derivatives cancel
/// where the fit follows the surface and a span needs few halvings.
fn sheet_pcurve_bound(
    s: &Surface,
    p: &BezierCurve<Vector2>,
    c: &Piece3,
    target: f64,
    meter: &Meter,
) -> f64 {
    #[allow(clippy::too_many_arguments)]
    fn go(
        s: &Surface,
        sheet: &Sheet,
        p: &BezierCurve<Vector2>,
        c: &Piece3,
        [x0, x1]: [f64; 2],
        target: f64,
        depth: u32,
        meter: &Meter,
    ) -> f64 {
        // A span certified, by its enclosures' cost: an infinite bound
        // certifies nothing.
        if meter.charge(sheet.cost()).is_err() {
            return f64::INFINITY;
        }
        #[cfg(test)]
        BOUND_CALLS.with(|n| n.set(n.get() + 1));
        let part = sub(p, x0, x1);
        let cpart = sub(c, x0, x1);
        let w = x1 - x0;
        let (lo, hi) = part.hull();
        // Where the surface has third derivatives, the error's own second
        // derivative at the middle and its third over the span: it
        // vanishes to second order where the fit follows the surface, so
        // a span is certified with few halvings, or none.
        // A NURBS's Taylor cells first (#254): about the span's middle,
        // far cheaper than cutting ten nets to it, and certified as the
        // cut is. A span they certify, the cut's path certifies too (here
        // or after halving), and a fit's tolerance is resolution either
        // way; anything else is the cut's, as before.
        //
        // Where the cells don't certify the span and it would be halved
        // whatever the cut found (`g`, the error at the middle, is an f64
        // evaluation, the same either way), it is halved at once: the cut
        // failed on 99.6% of those spans in the race's 1,000 clear pins,
        // and certified the rest only by a hair, which halving certifies
        // too (plan 15.E's departure from its Task 6).
        let mut halve = false;
        if matches!(sheet, Sheet::Nurbs(_))
            && let Some((bound, g)) =
                third_order(s, sheet, p, c, (&part, &cpart), [x0, x1], Jets::Cells)
        {
            if bound <= target {
                return bound;
            }
            halve = depth > 0 && g <= target / 2.0;
        }
        let cut = if halve {
            None
        } else {
            third_order(s, sheet, p, c, (&part, &cpart), [x0, x1], Jets::Cut)
        };
        if halve || cut.is_some() {
            if let Some((bound, g)) = cut
                && (bound <= target || depth == 0 || g > target / 2.0)
            {
                return bound;
            }
            let m = (x0 + x1) / 2.0;
            return go(s, sheet, p, c, [x0, m], target, depth - 1, meter).max(go(
                s,
                sheet,
                p,
                c,
                [m, x1],
                target,
                depth - 1,
                meter,
            ));
        }
        let Some(jets) = sheet.jet_box_in([[lo.x, hi.x], [lo.y, hi.y]], meter.enclosures()) else {
            return f64::INFINITY;
        };
        let (a1, b1) = derivative_hull(&part, 1, w);
        let (a2, b2) = derivative_hull(&part, 2, w);
        let (ac, bc) = derivative_hull(&cpart, 2, w);
        let (u1, v1) = (widened(a1.x, b1.x), widened(a1.y, b1.y));
        let d2 = [widened(a2.x, b2.x), widened(a2.y, b2.y)];
        let c2 = [
            widened(ac.x, bc.x),
            widened(ac.y, bc.y),
            widened(ac.z, bc.z),
        ];
        let two = Interval::point(2.0);
        let g2: [Interval; 3] = core::array::from_fn(|k| {
            jets[k].h[0] * u1.square()
                + two * jets[k].h[1] * u1 * v1
                + jets[k].h[2] * v1.square()
                + jets[k].d[0] * d2[0]
                + jets[k].d[1] * d2[1]
                - c2[k]
        });
        let m2 = super::sheet_cs::norm_hi(g2);
        let m = (x0 + x1) / 2.0;
        let (q, dq) = eval(p, m);
        let e = s.eval(q.x, q.y);
        let (cp, cd) = eval(c, m);
        let g = (e.point.to_vector() - cp).length();
        let dg = (e.du * dq.x + e.dv * dq.y - cd).length();
        let r = w / 2.0;
        let bound = (g + dg * r + m2 * r * r / 2.0) * (1.0 + 1e-9) + SLACK;
        // An infinite derivative bound times a velocity of zero is NaN,
        // which every comparison would pass: it bounds nothing.
        let bound = if bound.is_nan() { f64::INFINITY } else { bound };
        if bound <= target || depth == 0 || g > target / 2.0 {
            return bound;
        }
        go(s, sheet, p, c, [x0, m], target, depth - 1, meter).max(go(
            s,
            sheet,
            p,
            c,
            [m, x1],
            target,
            depth - 1,
            meter,
        ))
    }
    let sheet = Sheet::of(s);
    crate::timing::timed(crate::timing::Phase::LiftBound, || {
        go(s, &sheet, p, c, [0.0, 1.0], target, MAX_HALVINGS, meter)
    })
}

#[cfg(test)]
thread_local! {
    /// Spans the lift's bounds read, halvings included (31.E's tests).
    pub(crate) static BOUND_CALLS: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
}

/// The value and first two derivatives of a polynomial piece at `x`, by
/// de Casteljau's algorithm on it and its derivative nets.
fn derivatives_at<V: crate::geom::Coords>(p: &BezierCurve<V>, x: f64) -> [V; 3] {
    let mut q: Vec<V> = p.pts.iter().map(|h| h.p).collect();
    let mut out = [V::ZERO; 3];
    for slot in out.iter_mut() {
        if q.is_empty() {
            break;
        }
        let mut r = q.clone();
        for l in 1..r.len() {
            for i in 0..r.len() - l {
                r[i] = r[i] * (1.0 - x) + r[i + 1] * x;
            }
        }
        *slot = r[0];
        let n = (q.len() - 1) as f64;
        q = q.windows(2).map(|w| (w[1] - w[0]) * n).collect();
    }
    out
}

/// How [`third_order`] encloses a span's jets: by the surface's Taylor
/// cells ([`Sheet::jet3_box_small`]), or by cutting its Bézier nets to
/// the span ([`Sheet::jet3_box`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Jets {
    Cells,
    Cut,
}

/// [`sheet_pcurve_bound`]'s bound over local `[x0, x1]` by Taylor's
/// formula to third order about the middle `m`, for a surface with third
/// derivatives ([`Sheet::jet3_box`]; `None` for the others), with the
/// error at the middle. With `e(x) = S(P(x)) - C(x)` and `r` half the
/// span, `|e| <= |e(m)| + |e'(m)| r + |e''(m)| r² / 2 + max |e'''| r³ / 6`:
/// `e''(m)` is evaluated from the surface's jets at `P(m)` and the
/// pieces' derivatives there, with a part in 10⁹ of its terms' size for
/// rounding (the bound's own factor), and `e'''`
/// over the span by the chain rule, `d³S(P)/dx³ = Suuu u'³ + 3 Suuv u'²
/// v' + 3 Suvv u' v'² + Svvv v'³ + 3 (Suu u' u'' + Suv (u' v'' + u'' v') +
/// Svv v' v'') + Su u''' + Sv v'''`, from the surface's jets over the
/// span's box and the pieces' derivative hulls.
fn third_order(
    s: &Surface,
    sheet: &Sheet,
    p: &BezierCurve<Vector2>,
    c: &Piece3,
    (part, cpart): (&BezierCurve<Vector2>, &Piece3),
    [x0, x1]: [f64; 2],
    jets: Jets,
) -> Option<(f64, f64)> {
    let w = x1 - x0;
    let (lo, hi) = part.hull();
    let b = [[lo.x, hi.x], [lo.y, hi.y]];
    let j3 = match jets {
        Jets::Cells => sheet.jet3_box_small(b)?,
        Jets::Cut => sheet.jet3_box(b)?,
    };
    let hull2 = |k: usize| {
        let (a, b) = derivative_hull(part, k, w);
        [widened(a.x, b.x), widened(a.y, b.y)]
    };
    let ([u1, v1], [u2, v2], [u3, v3]) = (hull2(1), hull2(2), hull2(3));
    let (ac, bc) = derivative_hull(cpart, 3, w);
    let c3 = [
        widened(ac.x, bc.x),
        widened(ac.y, bc.y),
        widened(ac.z, bc.z),
    ];
    let three = Interval::point(3.0);
    let e3: [Interval; 3] = core::array::from_fn(|k| {
        j3[6][k] * u1 * u1 * u1
            + three * j3[7][k] * u1 * u1 * v1
            + three * j3[8][k] * u1 * v1 * v1
            + j3[9][k] * v1 * v1 * v1
            + three * (j3[3][k] * u1 * u2 + j3[4][k] * (u1 * v2 + u2 * v1) + j3[5][k] * v1 * v2)
            + j3[1][k] * u3
            + j3[2][k] * v3
            - c3[k]
    });
    let m3 = super::sheet_cs::norm_hi(e3);
    let m = (x0 + x1) / 2.0;
    let [q, dq, ddq] = derivatives_at(p, m);
    let [cp, cd, cdd] = derivatives_at(c, m);
    let e = s.eval(q.x, q.y);
    let g = (e.point.to_vector() - cp).length();
    let dg = (e.du * dq.x + e.dv * dq.y - cd).length();
    // The error's second derivative at the middle, evaluated, with a part
    // in 10⁹ of its terms' size for the rounding (the bound's own factor):
    // an enclosure over the point cut every Bézier net to it.
    let at = sheet.jets_at(q.x, q.y);
    let (mut e2, mut size) = ([0.0f64; 3], 0.0f64);
    let cdd = [cdd.x, cdd.y, cdd.z];
    for k in 0..3 {
        let terms = [
            at[k].h[0] * dq.x * dq.x,
            2.0 * at[k].h[1] * dq.x * dq.y,
            at[k].h[2] * dq.y * dq.y,
            at[k].d[0] * ddq.x,
            at[k].d[1] * ddq.y,
            -cdd[k],
        ];
        e2[k] = terms.iter().sum();
        size += terms.iter().map(|t| t.abs()).sum::<f64>();
    }
    let m2 = (e2[0] * e2[0] + e2[1] * e2[1] + e2[2] * e2[2]).sqrt() + 1e-9 * size;
    let r = w / 2.0;
    let bound = (g + dg * r + m2 * r * r / 2.0 + m3 * r * r * r / 6.0) * (1.0 + 1e-9) + SLACK;
    // An infinite enclosure times a derivative of zero is NaN, which
    // every comparison would pass: it bounds nothing.
    Some((if bound.is_nan() { f64::INFINITY } else { bound }, g))
}

/// Spans a line pcurve is certified over (see [`pcurve_certified`]).
const LINE_SPANS: usize = 16;

/// A certified bound on how far `surface` takes the pcurve `c2`, at its
/// parameter `map[0] + map[1] t`, from `curve` over `range`: a line over
/// [`LINE_SPANS`] equal spans, a polynomial spline over its Bézier pieces,
/// each halved where its bound is looser than `target`; it stops at the
/// first span past `target`. `None` for a pcurve of another kind (a
/// conic, a rational spline), or on a surface with no bound on its first
/// derivatives (a swept surface). A pcurve checked only at samples can
/// pass between them (a file's approximation, an iso-line under an edge
/// whose parameter isn't affine in the line's); this bounds it
/// everywhere.
pub(crate) fn pcurve_certified(
    surface: &Surface,
    curve: &Curve,
    [t0, t1]: [f64; 2],
    c2: &Curve2,
    map: [f64; 2],
    target: f64,
    m: &Meter,
) -> Option<f64> {
    m.capped(Scope::Fit, || {
        certified(surface, curve, [t0, t1], c2, map, target, m)
    })
}

#[allow(clippy::too_many_arguments)]
fn certified(
    surface: &Surface,
    curve: &Curve,
    [t0, t1]: [f64; 2],
    c2: &Curve2,
    map: [f64; 2],
    target: f64,
    m: &Meter,
) -> Option<f64> {
    if matches!(surface, Surface::Extrusion(_) | Surface::Revolution(_)) {
        return None;
    }
    // Each span: a polynomial piece over local [0, 1] and the stretch of
    // the edge it runs along, increasing.
    let mut spans: Vec<(BezierCurve<Vector2>, [f64; 2])> = Vec::new();
    match c2 {
        Curve2::Line2(line) => {
            let uv = |t: f64| c2.point(map[0] + map[1] * t).to_vector();
            let d = line.dir() * map[1];
            for i in 0..LINE_SPANS {
                let a = t0 + (t1 - t0) * i as f64 / LINE_SPANS as f64;
                let b = t0 + (t1 - t0) * (i + 1) as f64 / LINE_SPANS as f64;
                spans.push((piece(hermite(uv(a), d, uv(b), d, b - a), [a, b]), [a, b]));
            }
        }
        Curve2::Nurbs2(n) if n.weights().iter().all(|&w| w == 1.0) && map[1] != 0.0 => {
            for p in n.pieces().iter() {
                // The edge's parameters at the piece's ends, increasing.
                let [sa, sb] = p.range;
                let (ta, tb) = ((sa - map[0]) / map[1], (sb - map[0]) / map[1]);
                let (lo, hi) = (ta.min(tb).max(t0), ta.max(tb).min(t1));
                if lo >= hi {
                    continue;
                }
                let mut q = p.owned();
                let (mut qa, mut qb) = (ta, tb);
                if tb < ta {
                    q.pts.reverse();
                    (qa, qb) = (tb, ta);
                }
                let (x0, x1) = ((lo - qa) / (qb - qa), (hi - qa) / (qb - qa));
                let mut part = sub(&q, x0.max(0.0), x1.min(1.0));
                part.range = [lo, hi];
                spans.push((part, [lo, hi]));
            }
        }
        _ => return None,
    }
    let mut worst = 0.0f64;
    for (span, t) in &spans {
        let along = CurveTarget { curve, t: *t };
        worst = worst.max(pcurve_bound(surface, span, &along, target, m));
        if m.halted() {
            return None;
        }
        if worst > target {
            break;
        }
    }
    Some(worst)
}

/// A certified bound on the distance of a span from a surface, halving
/// it where the bound is too loose.
fn surface_bound(imp: &Implicit, span: &Piece3, target: f64, depth: u32, m: &Meter) -> f64 {
    // A span certified: an infinite bound certifies nothing.
    if m.charge(1).is_err() {
        return f64::INFINITY;
    }
    let (poly, _) = imp.on_piece(span);
    let mut local = imp.local(span.pts[0].p);
    for h in &span.pts[1..] {
        let l = imp.local(h.p);
        for k in 0..3 {
            local[k] = local[k].hull(l[k]);
        }
    }
    let bound = imp.distance_bound(poly.range().mag(), local);
    if bound <= target || depth == 0 {
        return bound;
    }
    // Where the span's middle alone is most of the target away, halving
    // won't bring it in: the span must be split instead.
    let mid = Point3::ORIGIN + span.split(0.5)[1].pts[0].p;
    let here = imp.distance_bound(imp.value_at(mid).mag(), imp.local(mid.to_vector()));
    if here > target / 2.0 {
        return bound.max(here);
    }
    let [a, b] = span.split(0.5);
    surface_bound(imp, &a, target, depth - 1, m).max(surface_bound(imp, &b, target, depth - 1, m))
}

/// How a fit reads one surface of a branch: an analytic surface by its
/// implicit form, a pipe by its distance from its spine, any other by its
/// signed distance from its foot.
enum Side<'a> {
    Implicit(Implicit),
    Pipe(&'a Pipe),
    Param(&'a Surface),
}

impl<'a> Side<'a> {
    fn of(s: &'a Surface) -> Self {
        match s {
            Surface::Pipe(p) => Self::Pipe(p),
            _ => Implicit::of(s).map_or(Self::Param(s), Self::Implicit),
        }
    }

    /// A function vanishing on the surface and its gradient, in floating
    /// point: for Newton's method and directions, never for a decision.
    /// A pipe's is the distance from its spine less its radius; any other
    /// surface's its signed distance from its foot, found near `hint`
    /// when one is given.
    fn eval_grad(&self, p: Point3, hint: Option<Point2>) -> (f64, Vector3) {
        match self {
            Self::Implicit(imp) => imp.eval_grad(p),
            Self::Pipe(pipe) => {
                let (s, _) = pipe.project(p).param;
                let d = p - pipe.spine().point(s);
                let len = d.length();
                if len == 0.0 {
                    return (-pipe.radius(), Vector3::ZERO);
                }
                (len - pipe.radius(), d / len)
            }
            Self::Param(s) => {
                let (u, v) = match hint.and_then(|h| local_foot(s, p, h)) {
                    Some(f) => (f.x, f.y),
                    None => s.project(p).param,
                };
                let e = s.eval(u, v);
                // At a pole the partials' cross product vanishes, but a
                // spline's normal has a limit there.
                match e.du.cross(e.dv).normalize().or_else(|| s.normal(u, v)) {
                    Some(n) => ((p - e.point).dot(n.get()), n.get()),
                    None => ((p - e.point).length(), Vector3::ZERO),
                }
            }
        }
    }
}

/// Which way a branch's samples run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Way {
    /// As the surfaces' normals' cross product tells ([`Branch::initial`]).
    Told,
    /// As each step to the next traced point runs, nothing checked against
    /// the normals: the curve may turn back within resolution where the
    /// points are far apart round a tight turn (#2583). For a branch that
    /// can't be fitted the first way, whose edges may not use that
    /// stretch; only where the edges are asked after (#2727).
    Steps,
}

/// Fits a traced branch where surfaces `a` and `b` meet.
pub(crate) fn fit_branch(
    surfaces: [&Surface; 2],
    traced: &Traced,
    way: Way,
    m: &Meter,
) -> Result<Fitted, Failure> {
    m.capped(Scope::Fit, || fit_branch_capped(surfaces, traced, way, m))
}

fn fit_branch_capped(
    surfaces: [&Surface; 2],
    traced: &Traced,
    way: Way,
    meter: &Meter,
) -> Result<Fitted, Failure> {
    let imps = [Side::of(surfaces[0]), Side::of(surfaces[1])];
    let branch = Branch {
        surfaces,
        imps,
        told: way == Way::Told,
        meter,
    };
    let mut points = traced.points.clone();
    if traced.closed {
        points.push(points[0]);
    }
    let (mut samples, retaken) = branch.initial(&points)?;
    branch.refine_turns(&mut samples)?;
    branch.one_way(&samples)?;
    let mut bounds: Vec<Option<f64>> = vec![None; samples.len() - 1];
    for round in 0.. {
        rechord(&mut samples);
        let mut worst = 0.0f64;
        let mut split = Vec::new();
        for i in 0..samples.len() - 1 {
            let target = if retaken {
                branch.target(&samples[i], &samples[i + 1])
            } else {
                LINEAR_RESOLUTION
            };
            let b = match bounds[i] {
                Some(b) => b,
                None => {
                    let b = branch.span_bound(&samples[i], &samples[i + 1], target);
                    bounds[i] = Some(b);
                    b
                }
            };
            worst = worst.max(b);
            if b > target && samples[i].p.distance(samples[i + 1].p) > LINEAR_RESOLUTION {
                split.push(i);
            }
        }
        if split.is_empty() || round == MAX_ROUNDS || samples.len() + split.len() > MAX_SAMPLES {
            if worst > 10.0 * LINEAR_RESOLUTION {
                return Err(Failure::Uncertain);
            }
            if meter.halted() {
                return Err(Failure::Uncertain);
            }
            return branch.build(&samples, worst.max(LINEAR_RESOLUTION));
        }
        for &i in split.iter().rev() {
            let mid = branch.between(&samples[i], &samples[i + 1])?;
            samples.insert(i + 1, mid);
            bounds[i] = None;
            bounds.insert(i + 1, None);
        }
    }
    unreachable!("the loop returns")
}

/// Recomputes the chord-length parameter.
fn rechord(samples: &mut [Sample]) {
    let mut s = 0.0;
    samples[0].s = 0.0;
    for i in 1..samples.len() {
        s += samples[i].p.distance(samples[i - 1].p);
        samples[i].s = s;
    }
}

struct Branch<'a> {
    surfaces: [&'a Surface; 2],
    imps: [Side<'a>; 2],
    /// [`Way::Told`]: samples say which way they run.
    told: bool,
    meter: &'a Meter<'a>,
}

impl Branch<'_> {
    /// The parameters on surface `k` of a point on it, unwrapped next to
    /// `near`: a surface read through its foot takes a local foot near
    /// the neighbouring sample's parameters, others projection.
    fn uv_near(&self, k: usize, p: Point3, near: Option<Point2>) -> Point2 {
        let s = self.surfaces[k];
        if let (Side::Param(_), Some(n)) = (&self.imps[k], near)
            && let Some(f) = local_foot(s, p, n)
        {
            return f;
        }
        uv_near(s, p, near)
    }

    /// Whether `x` is farther than resolution from surface `k`: a surface
    /// read through its foot is near enough when its point at a local
    /// foot is (that bounds the distance from above), others by their
    /// distance.
    fn off(&self, k: usize, x: Point3, near: Point2) -> bool {
        let s = self.surfaces[k];
        if let Side::Param(_) = &self.imps[k]
            && let Some(f) = local_foot(s, x, near)
            && s.point(f.x, f.y).distance(x) <= LINEAR_RESOLUTION
        {
            return false;
        }
        s.distance(x) > LINEAR_RESOLUTION
    }

    /// Samples at the traced points, with tangents along the chain.
    ///
    /// Each tangent is turned to agree with the step to the next point.
    /// Traced points can be so far apart that the branch turns by more
    /// than a right angle in one step (round the tip of the long oval a
    /// slanted bore cuts), and then that step points back along the
    /// tangent and turns it the wrong way: the fit left such a sample
    /// backwards, within resolution of both surfaces, and the edge kinked
    /// (issue #2583). The surfaces' normals' cross product tells: where
    /// the samples don't all run one way along it, or none could be put
    /// between two, they are taken again, all the way most of the chain
    /// runs.
    fn initial(&self, points: &[Point3]) -> Result<(Vec<Sample>, bool), Failure> {
        // Points a hair apart (a crossing on a cell's corner seen from
        // both sides) are one.
        let mut pts: Vec<Point3> = Vec::with_capacity(points.len());
        for &p in points {
            if pts
                .last()
                .is_none_or(|q: &Point3| q.distance(p) > LINEAR_RESOLUTION)
            {
                pts.push(p);
            }
        }
        let n = pts.len();
        if n < 2 {
            return Err(Failure::Uncertain);
        }
        if !self.told {
            return Ok((self.chain(&pts, None)?, false));
        }
        if let Ok(samples) = self.chain(&pts, None) {
            let mut ways = samples.iter().filter_map(|s| s.way);
            let one = ways.next();
            if ways.all(|w| Some(w) == one) {
                return Ok((samples, false));
            }
        }
        match self.main_way(&pts)? {
            Some(way) => Ok((self.chain(&pts, Some(way))?, true)),
            None => Err(Failure::Uncertain),
        }
    }

    /// Which way along the surfaces' normals' cross product the steps
    /// between the points run, taken together: each weighed by how far it
    /// goes along the branch's tangent at its start, so that a step round
    /// a tight turn counts for little, and none from a pole or an apex.
    /// None when they come out even.
    fn main_way(&self, pts: &[Point3]) -> Result<Option<bool>, Failure> {
        let mut along = 0.0;
        for w in pts.windows(2) {
            // A point's gradients.
            self.meter.charge(1)?;
            let (_, ga) = self.imps[0].eval_grad(w[0], None);
            let (_, gb) = self.imps[1].eval_grad(w[0], None);
            let cross = ga.cross(gb);
            let len = cross.length();
            let pole = (0..2).any(|k| at_pole(self.surfaces[k], self.uv_near(k, w[0], None)));
            if !pole && len.is_finite() && len > CLEAR * ga.length() * gb.length() {
                along += cross.dot(w[1] - w[0]) / len;
            }
        }
        Ok((along != 0.0).then_some(along > 0.0))
    }

    /// Samples at the points in order, more between where two are too far
    /// apart to unwrap, their tangents running `way` where it is given
    /// (see [`Branch::initial`]).
    fn chain(&self, pts: &[Point3], way: Option<bool>) -> Result<Vec<Sample>, Failure> {
        let n = pts.len();
        // Each sample is unwrapped next to the one before, so no step may
        // turn a periodic parameter by a quarter period or more (traced
        // points can be far apart where a branch circles near an apex):
        // a longer step could unwrap the wrong way round, and refining
        // would only squeeze the jump of a whole period into one span.
        let small = |a: &Sample, b: &Sample| {
            a.p.distance(b.p) <= LINEAR_RESOLUTION
                || (0..2).all(|k| {
                    let (pu, pv) = self.surfaces[k].periods();
                    pu.is_none_or(|p| (b.uv[k].x - a.uv[k].x).abs() < p / 4.0)
                        && pv.is_none_or(|p| (b.uv[k].y - a.uv[k].y).abs() < p / 4.0)
                })
        };
        let mut out: Vec<Sample> = Vec::with_capacity(n);
        for i in 0..n {
            let (chord, inward) = if i + 1 < n {
                (pts[i + 1] - pts[i], pts[i + 1] - pts[i])
            } else {
                (pts[i] - pts[i - 1], pts[i - 1] - pts[i])
            };
            loop {
                let Some(last) = out.last().copied() else {
                    out.push(self.sample(pts[i], chord, None, Some(inward), way)?);
                    break;
                };
                let s = self.sample(pts[i], chord, Some(last.uv), Some(inward), way)?;
                if small(&last, &s) || out.len() >= MAX_SAMPLES {
                    out.push(s);
                    break;
                }
                // A point of the branch near enough the last one.
                let mut b = s;
                loop {
                    let mid = self.between(&last, &b)?;
                    if small(&last, &mid) {
                        out.push(mid);
                        break;
                    }
                    b = mid;
                }
            }
        }
        Ok(out)
    }

    /// A sample at `p` on both surfaces, its tangent along the surfaces'
    /// normals' cross product, turned to agree with `along`, or `along`
    /// itself where the normals are parallel (a singular point). Where
    /// `way` is given the tangent runs that way along the cross product
    /// instead, whatever `along` says; but not at a pole or an apex, whose
    /// normal's side is chance (a turned nose cut along its axis, #2583).
    ///
    /// At a pole or an apex, where a surface's parameters have no
    /// derivative, they are read a little way towards `inward` (into the
    /// branch, for its end samples) and carried back.
    fn sample(
        &self,
        p: Point3,
        along: Vector3,
        near: Option<[Point2; 2]>,
        inward: Option<Vector3>,
        way: Option<bool>,
    ) -> Result<Sample, Failure> {
        // A sample whose feet are found.
        self.meter.charge(1)?;
        let (_, ga) = self.imps[0].eval_grad(p, near.map(|n| n[0]));
        let (_, gb) = self.imps[1].eval_grad(p, near.map(|n| n[1]));
        let cross = ga.cross(gb);
        // The cross product's direction, judged against the gradients'
        // sizes, not against resolution as `normalize` judges a length:
        // implicit forms' gradients at a millimetre are tiny (a cylinder's
        // and a torus's quartic's cross product at a 0.1 mm lead through a
        // torus band 11 mm across is 3e-11), which came out as no
        // direction, so every sample took its chord for its tangent and the
        // fit of the lead's loop doubled back at its tip (issue #417).
        // Where `normalize` gives a direction this is the same bits.
        let len = cross.length();
        let mut uv = [0, 1].map(|k| self.uv_near(k, p, near.map(|n| n[k])));
        let pole = (0..2).any(|k| at_pole(self.surfaces[k], uv[k]));
        let (d, way) = match (len > 0.0 && len.is_finite()).then(|| cross / len) {
            Some(t) if len > 1e-8 * ga.length() * gb.length() => {
                let clear = !pole && len > CLEAR * ga.length() * gb.length();
                let back = match way {
                    Some(way) if clear => !way,
                    _ => t.dot(along) < 0.0,
                };
                (
                    if back { -t } else { t },
                    (clear && self.told).then_some(!back),
                )
            }
            _ => (along.normalize().ok_or(Failure::Uncertain)?.get(), None),
        };
        let mut duv = [Vector2::ZERO; 2];
        for k in 0..2 {
            match uv_velocity(self.surfaces[k], uv[k], d) {
                Some(v) => duv[k] = v,
                None => {
                    let dir = inward.ok_or(Failure::Uncertain)?;
                    let sign = if dir.dot(d) >= 0.0 { 1.0 } else { -1.0 };
                    let eps = 1e-7 * (1.0 + p.to_vector().length());
                    let q = p + d * (sign * eps);
                    let uq = self.uv_near(k, q, near.map(|n| n[k]));
                    let v = uv_velocity(self.surfaces[k], uq, d).ok_or(Failure::Uncertain)?;
                    uv[k] = uq - v * (sign * eps);
                    duv[k] = v;
                }
            }
        }
        Ok(Sample {
            s: 0.0,
            p,
            d,
            uv,
            duv,
            way,
        })
    }

    /// Adds samples where the tangent turns too fast between two.
    fn refine_turns(&self, samples: &mut Vec<Sample>) -> Result<(), Failure> {
        let mut i = 0;
        while i + 1 < samples.len() {
            let (a, b) = (&samples[i], &samples[i + 1]);
            let turn = math::acos(a.d.dot(b.d).clamp(-1.0, 1.0));
            // A span shorter than resolution is not split: there is
            // nothing between its ends to put a sample on.
            if turn > MAX_TURN && a.p.distance(b.p) > LINEAR_RESOLUTION {
                if samples.len() >= MAX_SAMPLES {
                    return Err(Failure::Uncertain);
                }
                let mid = self.between(a, b)?;
                samples.insert(i + 1, mid);
            } else {
                i += 1;
            }
        }
        Ok(())
    }

    /// A new sample between two: the Hermite span's middle, put on both
    /// surfaces by Newton's method across the chord.
    fn between(&self, a: &Sample, b: &Sample) -> Result<Sample, Failure> {
        let h = a.p.distance(b.p);
        let chord = b.p - a.p;
        let mut x = a.p + chord * 0.5 + (a.d - b.d) * (h / 8.0);
        let start = x;
        let along = chord.normalize().ok_or(Failure::Uncertain)?.get();
        for _ in 0..50 {
            let (fa, ga) = self.imps[0].eval_grad(x, Some(a.uv[0]));
            let (fb, gb) = self.imps[1].eval_grad(x, Some(a.uv[1]));
            let fc = along.dot(x - start);
            // Solve [ga; gb; along] dx = -(fa, fb, fc).
            let rows = [ga, gb, along];
            let rhs = [-fa, -fb, -fc];
            let det = rows[0].dot(rows[1].cross(rows[2]));
            if det == 0.0 || !det.is_finite() {
                return Err(Failure::Uncertain);
            }
            let dx = (rows[1].cross(rows[2]) * rhs[0]
                + rows[2].cross(rows[0]) * rhs[1]
                + rows[0].cross(rows[1]) * rhs[2])
                / det;
            // A diverging step overflows: refused like a singular one,
            // before a pipe is asked for the foot of no point (#2197).
            if !dx.length().is_finite() {
                return Err(Failure::Uncertain);
            }
            x += dx;
            if dx.length() <= 1e-15 * (1.0 + x.to_vector().length()) {
                break;
            }
        }
        if (0..2).any(|k| self.off(k, x, a.uv[k])) {
            return Err(Failure::Uncertain);
        }
        // The way both ends say; where one says nothing (beside a pole or
        // an apex, where the normals are parallel), as the chord runs.
        let way = a.way.and(b.way);
        self.sample(x, chord, Some(a.uv), None, way)
    }

    /// Checks that the samples run along the branch one way: each chord
    /// between neighbours the way the surfaces' normals' cross product
    /// runs at its start (its sense along a regular branch never
    /// changes). Traced points out of order along the curve (a branch
    /// traced there and back), or a sample put on another stretch of a
    /// curling branch, double back somewhere, and are refused. So are
    /// chords that run against the samples' own tangents.
    fn one_way(&self, samples: &[Sample]) -> Result<(), Failure> {
        let mut way = samples.iter().find_map(|s| s.way);
        for w in samples.windows(2) {
            let chord = w[1].p - w[0].p;
            let (_, ga) = self.imps[0].eval_grad(w[0].p, Some(w[0].uv[0]));
            let (_, gb) = self.imps[1].eval_grad(w[0].p, Some(w[0].uv[1]));
            let x = ga.cross(gb).dot(chord);
            if x.abs() <= CLEAR * ga.length() * gb.length() * chord.length() {
                continue;
            }
            match way {
                None => way = Some(x > 0.0),
                Some(s) if s != (x > 0.0) => return Err(Failure::Uncertain),
                Some(_) => {}
            }
        }
        Ok(())
    }

    /// How near both surfaces a span of samples taken again must keep, for
    /// the curve itself to be within resolution of where they meet: where
    /// they cross at a shallow angle, a point that far from both is that
    /// over the angle's sine from the meeting, and an edge crossing there
    /// was no longer on the curve (a slanted bore leaving through a cone's
    /// rim at 6°, #2583). Never under a twentieth of resolution, which the
    /// bounds' own rounding would reach.
    fn target(&self, a: &Sample, b: &Sample) -> f64 {
        let sine = |s: &Sample| {
            let (_, ga) = self.imps[0].eval_grad(s.p, Some(s.uv[0]));
            let (_, gb) = self.imps[1].eval_grad(s.p, Some(s.uv[1]));
            ga.cross(gb).length() / (ga.length() * gb.length())
        };
        LINEAR_RESOLUTION * sine(a).min(sine(b)).max(0.05)
    }

    /// The certified bound of the span between two samples.
    fn span_bound(&self, a: &Sample, b: &Sample, target: f64) -> f64 {
        let h = b.s - a.s;
        let span = piece(
            hermite(a.p.to_vector(), a.d, b.p.to_vector(), b.d, h),
            [a.s, b.s],
        );
        let mut worst = 0.0f64;
        for k in 0..2 {
            if let Side::Implicit(imp) = &self.imps[k] {
                worst = worst.max(surface_bound(imp, &span, target, MAX_HALVINGS, self.meter));
            }
            let p2 = piece(
                hermite(
                    a.uv[k].to_vector(),
                    a.duv[k],
                    b.uv[k].to_vector(),
                    b.duv[k],
                    h,
                ),
                [a.s, b.s],
            );
            worst = worst.max(match self.imps[k] {
                Side::Param(s) => sheet_pcurve_bound(s, &p2, &span, target, self.meter),
                _ => pcurve_bound(
                    self.surfaces[k],
                    &p2,
                    &SpanTarget(&span),
                    target,
                    self.meter,
                ),
            });
        }
        worst
    }

    fn build(&self, samples: &[Sample], tolerance: f64) -> Result<Fitted, Failure> {
        let knots: Vec<f64> = samples.iter().map(|s| s.s).collect();
        let mut mults = vec![3; knots.len()];
        mults[0] = 4;
        mults[knots.len() - 1] = 4;
        let kv = KnotVector::clamped(3, &knots, &mults).map_err(|_| Failure::Uncertain)?;
        let mut pts3 = vec![samples[0].p];
        let mut pts2 = [vec![samples[0].uv[0]], vec![samples[0].uv[1]]];
        for w in samples.windows(2) {
            let (a, b) = (&w[0], &w[1]);
            let h = b.s - a.s;
            let c = hermite(a.p.to_vector(), a.d, b.p.to_vector(), b.d, h);
            pts3.extend(c[1..].iter().map(|&v| Point3::ORIGIN + v));
            for (k, pts) in pts2.iter_mut().enumerate() {
                let c = hermite(
                    a.uv[k].to_vector(),
                    a.duv[k],
                    b.uv[k].to_vector(),
                    b.duv[k],
                    h,
                );
                pts.extend(c[1..].iter().map(|&v| Point2::ORIGIN + v));
            }
        }
        let curve = NurbsCurve::new(kv.clone(), pts3, None).map_err(|_| Failure::Uncertain)?;
        let [p0, p1] = pts2;
        let pcurves = [
            NurbsCurve2::new(kv.clone(), p0, None).map_err(|_| Failure::Uncertain)?,
            NurbsCurve2::new(kv, p1, None).map_err(|_| Failure::Uncertain)?,
        ];
        Ok(Fitted {
            curve,
            pcurves,
            tolerance,
        })
    }
}

/// A pcurve on `surface` for `curve` over `[t0, t1]`, by the curve's own
/// parameter, and the certified bound on how far its image strays from
/// the curve (at least [`LINEAR_RESOLUTION`]).
pub(crate) fn fit_pcurve(
    surface: &Surface,
    curve: &Curve,
    range: [f64; 2],
    m: &Meter,
) -> Result<(NurbsCurve2, f64), Failure> {
    fit_pcurve_within(surface, curve, range, LINEAR_RESOLUTION, MAX_SAMPLES, m)
}

/// [`fit_pcurve`] for an edge whose curve has `points` control points
/// (#2066, ryukei 36.B), in at most `max(1024, 2 × points)` samples.
/// Where the fit at resolution ends within that it is [`fit_pcurve`]'s,
/// bit for bit. Past it, the curve lies off the surface by about
/// resolution itself (a rail of a pipe about a fold, 2.3e-8 off, whose
/// fit took 15,022 samples and 45,064 points against its edge's 73), and
/// the capped fit is kept with its certified bound, at most ten
/// resolutions, which the caller makes the edge's tolerance. Only where
/// the capped fit can't get within that is [`fit_pcurve`] run in full.
pub(crate) fn fit_pcurve_lean(
    surface: &Surface,
    curve: &Curve,
    range: [f64; 2],
    points: usize,
    m: &Meter,
) -> Result<(NurbsCurve2, f64), Failure> {
    let cap = (2 * points).max(1024);
    let hit = std::cell::Cell::new(false);
    let fit =
        fit_pcurve_within_noting(surface, curve, range, LINEAR_RESOLUTION, cap, Some(&hit), m);
    if !hit.get() || fit.is_ok() || m.halted() {
        return fit;
    }
    fit_pcurve(surface, curve, range, m)
}

/// [`fit_pcurve`] with spans split until their bound is within `target`
/// (at least resolution) and at most `max_samples` samples: for an edge
/// from a file, which may lie its tolerance off the surface, or nowhere
/// near where a fit could certify it, so the search stops long before
/// [`fit_pcurve`]'s budget.
pub(crate) fn fit_pcurve_within(
    surface: &Surface,
    curve: &Curve,
    range: [f64; 2],
    target: f64,
    max_samples: usize,
    m: &Meter,
) -> Result<(NurbsCurve2, f64), Failure> {
    fit_pcurve_within_noting(surface, curve, range, target, max_samples, None, m)
}

fn fit_pcurve_within_noting(
    surface: &Surface,
    curve: &Curve,
    range: [f64; 2],
    target: f64,
    max_samples: usize,
    hit: Option<&std::cell::Cell<bool>>,
    m: &Meter,
) -> Result<(NurbsCurve2, f64), Failure> {
    let [t0, t1] = range;
    let at = |t: f64, near: Option<Point2>| -> Result<(f64, Point2, Vector2), Failure> {
        let e = curve.eval(t);
        let uv = uv_near(surface, e.point, near);
        if let Some(duv) = uv_velocity(surface, uv, e.d1) {
            return Ok((t, uv, duv));
        }
        // At a pole or an apex, where the parameters have no derivative:
        // those of a point a little way in, carried back along their
        // derivative there. On a small curve a millionth of the way in may
        // still lie within resolution of the pole, where projection gives
        // the pole's own corner and no derivative (a fillet of 10 µm
        // ending at a spline corner patch's pole, issue #434): then a
        // point four times as far in, up to a sixteenth of the way.
        let side = if t < (t0 + t1) / 2.0 { 1.0 } else { -1.0 };
        let mut step = 1e-6;
        loop {
            let dt = (t1 - t0) * step * side;
            let e = curve.eval(t + dt);
            let q = uv_near(surface, e.point, near);
            if let Some(duv) = uv_velocity(surface, q, e.d1) {
                return Ok((t, q - duv * dt, duv));
            }
            if step >= 1.0 / 16.0 {
                break;
            }
            step *= 4.0;
        }
        // Where the surface's speed vanishes across a whole row its
        // parameters run along (a spline's row with repeated control
        // points, not a pole: the other direction still moves), points
        // farther in still project onto the row. The end keeps its own
        // foot, and takes the derivative of a point farther in, which the
        // fit's spans refine towards; only ends no fit took before come
        // here (issue #240: the Voron's quarter ellipses on spline
        // fillets).
        for f in [1e-4, 1e-3, 1e-2] {
            let e = curve.eval(t + (t1 - t0) * f * side);
            let q = uv_near(surface, e.point, Some(uv));
            if let Some(duv) = uv_velocity(surface, q, e.d1) {
                return Ok((t, uv, duv));
            }
        }
        Err(Failure::Uncertain)
    };
    fit_pcurve_noting(
        surface,
        curve,
        range,
        &at,
        target.max(LINEAR_RESOLUTION),
        max_samples,
        hit,
        m,
    )
}

/// A pcurve for a curve that lies measurably off the surface (a tolerant
/// edge read from a file, or another operand's on a coincident face):
/// fitted at twice the larger of its tolerance and how far off it is, as
/// healing fits one (design 299).
pub(crate) fn fit_pcurve_tolerant(
    surface: &Surface,
    curve: &Curve,
    range: [f64; 2],
    tolerance: f64,
    m: &Meter,
) -> Result<(NurbsCurve2, f64), Failure> {
    let [t0, t1] = range;
    let gap = (0..=16)
        .map(|i| surface.distance(curve.point(t0 + (t1 - t0) * f64::from(i) / 16.0)))
        .fold(0.0, f64::max);
    fit_pcurve_within(surface, curve, range, 2.0 * tolerance.max(gap), 512, m)
}

/// [`fit_pcurve`] where the caller knows the parameters on `surface` of
/// the curve's points (a rail on a pipe, whose spine parameter is the
/// rail's and whose angle comes from the pipe's frame): `uv` gives them,
/// continuous along the curve, so nothing is projected. Spans are split
/// until their bound is within `target` (the edge's own tolerance, at
/// least resolution: a fitted rail is that far from the pipe already),
/// and a fit that can't get within ten times that is
/// [`Failure::Uncertain`].
pub(crate) fn fit_pcurve_by(
    surface: &Surface,
    curve: &Curve,
    [t0, t1]: [f64; 2],
    uv: &dyn Fn(f64) -> Point2,
    target: f64,
    m: &Meter,
) -> Result<(NurbsCurve2, f64), Failure> {
    let at = |t: f64, _: Option<Point2>| -> Result<(f64, Point2, Vector2), Failure> {
        let p = uv(t);
        let duv = uv_velocity(surface, p, curve.eval(t).d1).ok_or(Failure::Uncertain)?;
        Ok((t, p, duv))
    };
    fit_pcurve_with(
        surface,
        curve,
        [t0, t1],
        &at,
        target.max(LINEAR_RESOLUTION),
        MAX_SAMPLES,
        m,
    )
}

/// A sample of a pcurve fit: the curve's parameter, the surface's
/// parameters, and their derivative by the curve's.
type PcurveSample = (f64, Point2, Vector2);

/// Fits a pcurve through samples `at` gives, unwrapped next to the one
/// before, refining until every span's bound is within `target`.
fn fit_pcurve_with(
    surface: &Surface,
    curve: &Curve,
    [t0, t1]: [f64; 2],
    at: &dyn Fn(f64, Option<Point2>) -> Result<PcurveSample, Failure>,
    target: f64,
    max_samples: usize,
    m: &Meter,
) -> Result<(NurbsCurve2, f64), Failure> {
    fit_pcurve_noting(surface, curve, [t0, t1], at, target, max_samples, None, m)
}

/// [`fit_pcurve_with`], setting `hit` where `max_samples` stopped the
/// sampling or the splitting short.
#[allow(clippy::too_many_arguments)]
fn fit_pcurve_noting(
    surface: &Surface,
    curve: &Curve,
    [t0, t1]: [f64; 2],
    at: &dyn Fn(f64, Option<Point2>) -> Result<PcurveSample, Failure>,
    target: f64,
    max_samples: usize,
    hit: Option<&std::cell::Cell<bool>>,
    m: &Meter,
) -> Result<(NurbsCurve2, f64), Failure> {
    m.capped(Scope::Fit, || {
        pcurve_fitted(surface, curve, [t0, t1], at, target, max_samples, hit, m)
    })
}

#[allow(clippy::too_many_arguments)]
fn pcurve_fitted(
    surface: &Surface,
    curve: &Curve,
    [t0, t1]: [f64; 2],
    at: &dyn Fn(f64, Option<Point2>) -> Result<PcurveSample, Failure>,
    target: f64,
    max_samples: usize,
    hit: Option<&std::cell::Cell<bool>>,
    m: &Meter,
) -> Result<(NurbsCurve2, f64), Failure> {
    let note = || {
        if let Some(h) = hit {
            h.set(true);
        }
    };
    // A sample whose foot is found.
    let at = |t: f64, near: Option<Point2>| -> Result<PcurveSample, Failure> {
        m.charge(1)?;
        at(t, near)
    };
    // Each sample is unwrapped next to the one before, so no step may
    // turn a periodic parameter by a quarter period or more: a longer
    // step could unwrap the wrong way round and leave a jump of a whole
    // period that refining never closes.
    // Nor may it by its derivative at either end: unwrapping sees a step
    // only modulo the period, so a step of a turn and a bit (a helix of
    // ten turns at the first eight samples, issue #320) looks small.
    let (pu, pv) = surface.periods();
    let small = |a: &PcurveSample, b: &PcurveSample| {
        let h = (b.0 - a.0).abs();
        let under = |p: f64, d: f64, da: f64, db: f64| {
            d.abs() < p / 4.0 && (da * h).abs() < p / 4.0 && (db * h).abs() < p / 4.0
        };
        pu.is_none_or(|p| under(p, b.1.x - a.1.x, a.2.x, b.2.x))
            && pv.is_none_or(|p| under(p, b.1.y - a.1.y, a.2.y, b.2.y))
    };
    let n = 8;
    let mut samples = vec![at(t0, None)?];
    let mut ahead: Vec<f64> = (1..=n)
        .rev()
        .map(|i| t0 + (t1 - t0) * i as f64 / n as f64)
        .collect();
    while let Some(t) = ahead.pop() {
        let last = *samples.last().expect("one sample");
        let s = at(t, Some(last.1))?;
        let full = samples.len() + ahead.len() > max_samples;
        if small(&last, &s) || full {
            if full && !small(&last, &s) {
                note();
            }
            samples.push(s);
        } else {
            ahead.push(t);
            ahead.push((last.0 + t) / 2.0);
        }
    }
    let bound_of = |a: &(f64, Point2, Vector2), b: &(f64, Point2, Vector2)| {
        let h = b.0 - a.0;
        let p2 = piece(
            hermite(a.1.to_vector(), a.2, b.1.to_vector(), b.2, h),
            [a.0, b.0],
        );
        pcurve_bound(
            surface,
            &p2,
            &CurveTarget {
                curve,
                t: [a.0, b.0],
            },
            target,
            m,
        )
    };
    let mut bounds: Vec<Option<f64>> = vec![None; samples.len() - 1];
    for round in 0.. {
        let mut worst = 0.0f64;
        let mut split = Vec::new();
        for i in 0..samples.len() - 1 {
            let b = *bounds[i].get_or_insert_with(|| bound_of(&samples[i], &samples[i + 1]));
            worst = worst.max(b);
            if b > target {
                split.push(i);
            }
        }
        let full = samples.len() + split.len() > max_samples;
        if full && !split.is_empty() {
            note();
        }
        if split.is_empty() || round == MAX_ROUNDS || full {
            if worst > 10.0 * target || m.halted() {
                return Err(Failure::Uncertain);
            }
            let knots: Vec<f64> = samples.iter().map(|s| s.0).collect();
            let mut mults = vec![3; knots.len()];
            mults[0] = 4;
            mults[knots.len() - 1] = 4;
            let kv = KnotVector::clamped(3, &knots, &mults).map_err(|_| Failure::Uncertain)?;
            let mut pts = vec![samples[0].1];
            for w in samples.windows(2) {
                let h = w[1].0 - w[0].0;
                let c = hermite(w[0].1.to_vector(), w[0].2, w[1].1.to_vector(), w[1].2, h);
                pts.extend(c[1..].iter().map(|&v| Point2::ORIGIN + v));
            }
            let pc = NurbsCurve2::new(kv, pts, None).map_err(|_| Failure::Uncertain)?;
            return Ok((pc, worst.max(target)));
        }
        for &i in split.iter().rev() {
            let t = (samples[i].0 + samples[i + 1].0) / 2.0;
            let mid = at(t, Some(samples[i].1))?;
            samples.insert(i + 1, mid);
            bounds[i] = None;
            bounds.insert(i + 1, None);
        }
    }
    unreachable!("the loop returns")
}

/// Two curves fitted on shared knots (see [`fit_on`]).
#[derive(Clone, Debug)]
pub(crate) struct FitOn {
    pub(crate) curves: [NurbsCurve; 2],
    /// Each curve's certified bound from its surface.
    pub(crate) bounds: [f64; 2],
    /// Where either surface has no implicit form, each curve's pcurve by
    /// the same parameter and the certified bound on how far its image
    /// strays from the curve (`None` where that is past ten resolutions
    /// on a surface with one); else `None`.
    pub(crate) pcurves: [Option<(NurbsCurve2, f64)>; 2],
}

/// A curve fitted along a pcurve on a surface (see [`fit_along`]).
#[derive(Clone, Debug)]
pub(crate) struct Lifted {
    pub(crate) curve: NurbsCurve,
    /// The curve's own pcurve on the surface, by the same parameter.
    pub(crate) pcurve: NurbsCurve2,
    /// How far the pcurve's image may stray from the curve, certified (at
    /// least [`LINEAR_RESOLUTION`]).
    pub(crate) tolerance: f64,
}

/// The curve on `surface` along `pcurve` over `[t0, t1]`, where the
/// pcurve's parameter is `map[0] + map[1] t`: the image `S(P(t))` fitted
/// by cubic Hermite spans in `t`, with a polynomial pcurve fitted through
/// the same samples, and the certified bound on `|S(P̃(t)) - C(t)|` by
/// [`pcurve_bound`]. A span whose bound exceeds [`LINEAR_RESOLUTION`], or
/// whose pcurve's image is farther than that from the surface along the
/// given pcurve at its middle, gets a sample in its middle; a fit that
/// can't get within `10 × LINEAR_RESOLUTION` is [`Failure::Uncertain`].
/// The middle test is sampled: it keeps the fit near the given curve,
/// while the certified bound is what makes it an edge. A rail of a fillet
/// along a fitted spine is the face's surface along the spine's pcurve
/// on its offset.
pub(crate) fn fit_along(
    surface: &Surface,
    pcurve: &Curve2,
    map: [f64; 2],
    range: [f64; 2],
    m: &Meter,
) -> Result<Lifted, Failure> {
    m.capped(Scope::Fit, || {
        lifted(surface, pcurve, map, range, 8, m, false)
    })
}

/// [`fit_along`] starting from `n` equal spans rather than eight (plan
/// 29.D: a silhouette's span, one cubic piece of its pcurve, needs few),
/// each span bounded to third order about its middle where the surface
/// has third derivatives ([`sheet_pcurve_bound`], plan 31.E): the error
/// vanishes to second order where the lift follows the surface, so a
/// span needs fewer halvings. Only silhouettes take it, so `fit_along`'s
/// callers (booleans, blends, heal) keep their bits.
pub(crate) fn fit_along_from(
    surface: &Surface,
    pcurve: &Curve2,
    range: [f64; 2],
    n: usize,
    m: &Meter,
) -> Result<Lifted, Failure> {
    m.capped(Scope::Fit, || {
        lifted(surface, pcurve, [0.0, 1.0], range, n, m, true)
    })
}

fn lifted(
    surface: &Surface,
    pcurve: &Curve2,
    map: [f64; 2],
    [t0, t1]: [f64; 2],
    n: usize,
    m: &Meter,
    third: bool,
) -> Result<Lifted, Failure> {
    // Third order where the surface has third derivatives
    // ([`Sheet::jet3_box`]); analytic surfaces and pipes as before.
    let third = third
        && matches!(
            Sheet::of(surface),
            Sheet::Nurbs(_)
                | Sheet::Extrusion(_)
                | Sheet::Revolution(_)
                | Sheet::Sweep(_)
                | Sheet::Bent(_)
        );
    let at = |t: f64| -> Result<Sample, Failure> {
        // A sample whose foot is found.
        m.charge(1)?;
        let e = pcurve.eval(map[0] + map[1] * t);
        let duv = e.d1 * map[1];
        let s = surface.eval(e.point.x, e.point.y);
        let d = s.du * duv.x + s.dv * duv.y;
        if !(d.length().is_finite() && s.point.to_vector().length().is_finite()) {
            return Err(Failure::Uncertain);
        }
        Ok(Sample {
            s: t,
            p: s.point,
            d,
            uv: [e.point; 2],
            duv: [duv; 2],
            way: None,
        })
    };
    let mut samples = (0..=n)
        .map(|i| at(t0 + (t1 - t0) * i as f64 / n as f64))
        .collect::<Result<Vec<_>, _>>()?;
    let bound_of = |a: &Sample, b: &Sample| {
        let h = b.s - a.s;
        let span = piece(
            hermite(a.p.to_vector(), a.d, b.p.to_vector(), b.d, h),
            [a.s, b.s],
        );
        let p2 = piece(
            hermite(
                a.uv[0].to_vector(),
                a.duv[0],
                b.uv[0].to_vector(),
                b.duv[0],
                h,
            ),
            [a.s, b.s],
        );
        // Where the fit's pcurve has drifted from the given one, the span
        // counts as out of bounds.
        let (q, _) = eval(&p2, 0.5);
        let want = pcurve.point(map[0] + map[1] * (a.s + b.s) / 2.0);
        let drift = surface
            .point(q.x, q.y)
            .distance(surface.point(want.x, want.y));
        let bound = if third {
            sheet_pcurve_bound(surface, &p2, &span, LINEAR_RESOLUTION, m)
        } else {
            pcurve_bound(surface, &p2, &SpanTarget(&span), LINEAR_RESOLUTION, m)
        };
        if drift > LINEAR_RESOLUTION {
            (bound, true)
        } else {
            (bound, false)
        }
    };
    let mut bounds: Vec<Option<(f64, bool)>> = vec![None; samples.len() - 1];
    for round in 0.. {
        let mut worst = 0.0f64;
        let mut drifted = false;
        let mut split = Vec::new();
        for i in 0..samples.len() - 1 {
            let (b, drift) =
                *bounds[i].get_or_insert_with(|| bound_of(&samples[i], &samples[i + 1]));
            worst = worst.max(b);
            drifted |= drift;
            if b > LINEAR_RESOLUTION || drift {
                split.push(i);
            }
        }
        if split.is_empty() || round == MAX_ROUNDS || samples.len() + split.len() > MAX_SAMPLES {
            if worst > 10.0 * LINEAR_RESOLUTION || drifted || m.halted() {
                return Err(Failure::Uncertain);
            }
            let knots: Vec<f64> = samples.iter().map(|s| s.s).collect();
            let mut mults = vec![3; knots.len()];
            mults[0] = 4;
            mults[knots.len() - 1] = 4;
            let kv = KnotVector::clamped(3, &knots, &mults).map_err(|_| Failure::Uncertain)?;
            let mut pts3 = vec![samples[0].p];
            let mut pts2 = vec![samples[0].uv[0]];
            for w in samples.windows(2) {
                let (a, b) = (&w[0], &w[1]);
                let h = b.s - a.s;
                let c = hermite(a.p.to_vector(), a.d, b.p.to_vector(), b.d, h);
                pts3.extend(c[1..].iter().map(|&v| Point3::ORIGIN + v));
                let c = hermite(
                    a.uv[0].to_vector(),
                    a.duv[0],
                    b.uv[0].to_vector(),
                    b.duv[0],
                    h,
                );
                pts2.extend(c[1..].iter().map(|&v| Point2::ORIGIN + v));
            }
            return Ok(Lifted {
                curve: NurbsCurve::new(kv.clone(), pts3, None).map_err(|_| Failure::Uncertain)?,
                pcurve: NurbsCurve2::new(kv, pts2, None).map_err(|_| Failure::Uncertain)?,
                tolerance: worst.max(LINEAR_RESOLUTION),
            });
        }
        for &i in split.iter().rev() {
            let mid = at((samples[i].s + samples[i + 1].s) / 2.0)?;
            samples.insert(i + 1, mid);
            bounds[i] = None;
            bounds.insert(i + 1, None);
        }
    }
    unreachable!("the loop returns")
}

/// A certified bound on how far a Hermite span from `a` to `b` (points
/// with their derivatives by the span's parameter over `range`) strays
/// from a surface with no implicit form: the ends' feet on it, their
/// parameter velocities, the Hermite pcurve between them and its pcurve
/// bound against the span. Infinite where a velocity has no solution (a
/// pole).
fn span_bound(
    s: &Surface,
    (fa, da): (Point2, Vector3),
    (fb, db): (Point2, Vector3),
    range: [f64; 2],
    span: &Piece3,
    m: &Meter,
) -> f64 {
    let ua = fa;
    let ub = unwrapped(s, fb, ua);
    let (Some(va), Some(vb)) = (uv_velocity(s, ua, da), uv_velocity(s, ub, db)) else {
        return f64::INFINITY;
    };
    let h = range[1] - range[0];
    let p2 = piece(hermite(ua.to_vector(), va, ub.to_vector(), vb, h), range);
    pcurve_bound(s, &p2, &SpanTarget(span), LINEAR_RESOLUTION, m)
}

/// Two curves, each on its surface, through the points `at` gives over
/// `[t0, t1]`, each point with its derivative by `t`, fitted on shared
/// knots: cubic Hermite spans in `t`, each certified within its bound of
/// its surface through the surface's implicit form ([`surface_bound`]),
/// or for a surface with none through a pcurve: the Hermite span in its
/// parameters between the ends' feet, by their parameter velocities, and
/// its pcurve bound against the span ([`pcurve_bound`]),
/// split (in both curves) until both bounds are within
/// [`LINEAR_RESOLUTION`] and both spans' middles are within it of the
/// points `at` gives there (sampled: that keeps the fit near the given
/// points, the bound makes it an edge). A chamfer's rails are the points
/// at its setbacks in each section of its edge, and sharing knots makes
/// the ruled surface between them simple. Returns the curves and their
/// worst bounds, and where either surface has no implicit form both
/// curves' pcurves: the Hermite spans in their parameters between the
/// samples' feet, each foot found once, joined on the same knots and
/// certified (a rail on a spline has hundreds of spans, and fitting its
/// pcurves again from nothing cost several times the rails); `Uncertain` where `at` fails or a fit can't
/// get within `10 × LINEAR_RESOLUTION`.
pub(crate) fn fit_on(
    surfaces: [&Surface; 2],
    range: [f64; 2],
    at: &dyn Fn(f64) -> Option<[(Point3, Vector3); 2]>,
    m: &Meter,
) -> Result<FitOn, Failure> {
    let at = |t: f64| at(t).map(|x| (x, None));
    m.capped(Scope::Fit, || fitted_on(surfaces, range, &at, m))
}

/// [`fit_on`] where `at` also gives each point's parameters on both
/// surfaces, its feet, so a surface with no implicit form takes them
/// rather than projecting each sample (#408: an offset traced from a
/// closing edge's fins knows them, and projecting each sample onto a
/// spline's offset took seconds). The spans are certified as before.
pub(crate) fn fit_on_feet(
    surfaces: [&Surface; 2],
    range: [f64; 2],
    at: &dyn Fn(f64) -> Option<Feet>,
    m: &Meter,
) -> Result<FitOn, Failure> {
    let at = |t: f64| at(t).map(|(x, feet)| (x, Some(feet)));
    m.capped(Scope::Fit, || fitted_on(surfaces, range, &at, m))
}

/// A sample's points with their derivatives, and maybe its feet.
type Given = ([(Point3, Vector3); 2], Option<[Point2; 2]>);

/// A sample's points with their derivatives, and its feet.
type Feet = ([(Point3, Vector3); 2], [Point2; 2]);

fn fitted_on(
    surfaces: [&Surface; 2],
    [t0, t1]: [f64; 2],
    given: &dyn Fn(f64) -> Option<Given>,
    m: &Meter,
) -> Result<FitOn, Failure> {
    let at = |t: f64| given(t).map(|(x, _)| x);
    let imps = [Implicit::of(surfaces[0]), Implicit::of(surfaces[1])];
    // Where either surface has no implicit form, each sample with its
    // foot (as projection gives it) on both surfaces.
    let feet_too = imps.iter().any(Option::is_none);
    type S = (f64, [(Point3, Vector3); 2], [Option<Point2>; 2]);
    let sample = |t: f64| -> Result<S, Failure> {
        // A sample whose feet are found.
        m.charge(1)?;
        let (x, known) = given(t).ok_or(Failure::Uncertain)?;
        let feet = core::array::from_fn(|k| {
            feet_too.then(|| match known {
                Some(f) => f[k],
                None => {
                    m.projected();
                    uv_near(surfaces[k], x[k].0, None)
                }
            })
        });
        Ok((t, x, feet))
    };
    let n = 8;
    let mut samples = (0..=n)
        .map(|i| sample(t0 + (t1 - t0) * i as f64 / n as f64))
        .collect::<Result<Vec<_>, _>>()?;
    let span = |a: &S, b: &S, k: usize| {
        let h = b.0 - a.0;
        let (pa, da) = a.1[k];
        let (pb, db) = b.1[k];
        piece(
            hermite(pa.to_vector(), da, pb.to_vector(), db, h),
            [a.0, b.0],
        )
    };
    let bound_of = |a: &S, b: &S| -> ([f64; 2], bool) {
        let mid = at((a.0 + b.0) / 2.0);
        let mut drift = mid.is_none();
        let mut out = [0.0; 2];
        for (k, bound) in out.iter_mut().enumerate() {
            let sp = span(a, b, k);
            let (q, _) = eval(&sp, 0.5);
            if let Some(m) = mid {
                drift |= (Point3::ORIGIN + q).distance(m[k].0) > LINEAR_RESOLUTION;
            }
            *bound = match &imps[k] {
                Some(imp) => surface_bound(imp, &sp, LINEAR_RESOLUTION, MAX_HALVINGS, m),
                None => {
                    let foot = |x: &S| x.2[k].expect("a foot where there is no implicit form");
                    span_bound(
                        surfaces[k],
                        (foot(a), a.1[k].1),
                        (foot(b), b.1[k].1),
                        [a.0, b.0],
                        &sp,
                        m,
                    )
                }
            };
        }
        (out, drift)
    };
    let mut bounds: Vec<Option<([f64; 2], bool)>> = vec![None; samples.len() - 1];
    for round in 0.. {
        let mut worst = [0.0f64; 2];
        let mut drifted = false;
        let mut split = Vec::new();
        for i in 0..samples.len() - 1 {
            let (b, drift) =
                *bounds[i].get_or_insert_with(|| bound_of(&samples[i], &samples[i + 1]));
            worst = [worst[0].max(b[0]), worst[1].max(b[1])];
            drifted |= drift;
            if b[0].max(b[1]) > LINEAR_RESOLUTION || drift {
                split.push(i);
            }
        }
        if split.is_empty() || round == MAX_ROUNDS || samples.len() + split.len() > MAX_SAMPLES {
            if worst[0].max(worst[1]) > 10.0 * LINEAR_RESOLUTION || drifted || m.halted() {
                return Err(Failure::Uncertain);
            }
            let knots: Vec<f64> = samples.iter().map(|s| s.0).collect();
            let mut mults = vec![3; knots.len()];
            mults[0] = 4;
            mults[knots.len() - 1] = 4;
            let kv = KnotVector::clamped(3, &knots, &mults).map_err(|_| Failure::Uncertain)?;
            let curve = |k: usize| -> Result<NurbsCurve, Failure> {
                let mut pts = vec![samples[0].1[k].0];
                for w in samples.windows(2) {
                    let h = w[1].0 - w[0].0;
                    let (pa, da) = w[0].1[k];
                    let (pb, db) = w[1].1[k];
                    let c = hermite(pa.to_vector(), da, pb.to_vector(), db, h);
                    pts.extend(c[1..].iter().map(|&v| Point3::ORIGIN + v));
                }
                NurbsCurve::new(kv.clone(), pts, None).map_err(|_| Failure::Uncertain)
            };
            // The Hermite spans between the samples' feet, each foot
            // unwrapped next to the one before (each span's end was
            // unwrapped next to its start, so the spans are those
            // `span_bound` certifies moved by whole periods): on a surface
            // with no implicit form the spans the fit certified, on the
            // other surface certified here, in one pass (`None` past ten
            // resolutions, for the caller to fit).
            let pcurve = |k: usize| -> Result<Option<(NurbsCurve2, f64)>, Failure> {
                if !feet_too {
                    return Ok(None);
                }
                let s = surfaces[k];
                let bound = if imps[k].is_none() {
                    worst[k].max(LINEAR_RESOLUTION)
                } else {
                    let mut b = 0.0f64;
                    for w in samples.windows(2) {
                        let foot = |x: &S| x.2[k].expect("a foot on both surfaces");
                        let sp = span(&w[0], &w[1], k);
                        b = b.max(span_bound(
                            s,
                            (foot(&w[0]), w[0].1[k].1),
                            (foot(&w[1]), w[1].1[k].1),
                            [w[0].0, w[1].0],
                            &sp,
                            m,
                        ));
                    }
                    if b.is_nan() || b > 10.0 * LINEAR_RESOLUTION {
                        return Ok(None);
                    }
                    b.max(LINEAR_RESOLUTION)
                };
                let mut feet: Vec<(Point2, Vector2)> = Vec::with_capacity(samples.len());
                for x in &samples {
                    let raw = x.2[k].ok_or(Failure::Uncertain)?;
                    let uv = match feet.last() {
                        Some(&(prev, _)) => unwrapped(s, raw, prev),
                        None => raw,
                    };
                    let v = uv_velocity(s, raw, x.1[k].1).ok_or(Failure::Uncertain)?;
                    feet.push((uv, v));
                }
                let mut pts = vec![feet[0].0];
                for (w, f) in samples.windows(2).zip(feet.windows(2)) {
                    let h = w[1].0 - w[0].0;
                    let c = hermite(f[0].0.to_vector(), f[0].1, f[1].0.to_vector(), f[1].1, h);
                    pts.extend(c[1..].iter().map(|&v| Point2::ORIGIN + v));
                }
                NurbsCurve2::new(kv.clone(), pts, None)
                    .map(|pc| Some((pc, bound)))
                    .map_err(|_| Failure::Uncertain)
            };
            return Ok(FitOn {
                curves: [curve(0)?, curve(1)?],
                bounds: worst.map(|w| w.max(LINEAR_RESOLUTION)),
                pcurves: [pcurve(0)?, pcurve(1)?],
            });
        }
        for &i in split.iter().rev() {
            let mid = sample((samples[i].0 + samples[i + 1].0) / 2.0)?;
            samples.insert(i + 1, mid);
            bounds[i] = None;
            bounds.insert(i + 1, None);
        }
    }
    unreachable!("the loop returns")
}

#[cfg(test)]
mod tests {
    use super::super::ss_trace::trace;
    use super::*;
    use crate::geom::{Box3, Cylinder, Ellipse, Frame, Plane, Sphere, Torus};

    /// Plan 25.D's honest charges: a span bounded on a NURBS surface is
    /// charged one unit and what bounding the pieces its box meets costs
    /// (`derivative_bounds_cost`). A target of infinity certifies the
    /// first span, so the bound reads one box: a pcurve along the whole
    /// `u` domain of a torus's exact NURBS form.
    #[test]
    fn a_nurbs_spans_bound_is_charged_its_pieces() {
        let tau = core::f64::consts::TAU;
        let torus = Surface::Torus(Torus::new(Frame::WORLD, 2.0, 0.5).unwrap());
        let (n, _) = torus.to_nurbs([[0.0, tau], [0.0, tau]]).unwrap();
        let n = std::sync::Arc::new(n);
        let s = Surface::Nurbs(n.clone());
        let (a, b) = (Vector2::new(0.0, 0.3), Vector2::new(tau, 0.3));
        let d = b - a;
        let p = piece([a, a + d * (1.0 / 3.0), a + d * (2.0 / 3.0), b], [0.0, 1.0]);
        let span = piece(
            [
                Vector3::new(2.5, 0.0, 0.0),
                Vector3::new(2.5, 1.0, 0.0),
                Vector3::new(2.0, 2.0, 0.0),
                Vector3::new(1.0, 2.5, 0.0),
            ],
            [0.0, 1.0],
        );
        // unmetered: a unit test, counted by its own meter.
        let w = crate::work::Work::unlimited();
        let m = Meter::new(&w);
        let bound = pcurve_bound(&s, &p, &SpanTarget(&span), f64::INFINITY, &m);
        assert!(bound.is_finite());
        let cost = n.derivative_bounds_cost([[0.0, tau], [0.3, 0.3]]);
        assert!(cost > 1, "{cost}");
        assert_eq!(m.spent(), 1 + cost);
    }

    fn frame(o: (f64, f64, f64), z: (f64, f64, f64)) -> Frame {
        Frame::new(
            Point3::new(o.0, o.1, o.2),
            Vector3::new(z.0, z.1, z.2),
            Vector3::new(1.0, 0.2, 0.1),
        )
        .unwrap()
    }

    /// The fit lies on both surfaces and its pcurves on it, within its
    /// tolerance, at many parameters.
    fn sound(a: &Surface, b: &Surface, f: &Fitted) {
        assert!(f.tolerance >= LINEAR_RESOLUTION && f.tolerance <= 10.0 * LINEAR_RESOLUTION);
        let [s0, s1] = f.curve.domain();
        for k in 0..=1000 {
            let s = s0 + (s1 - s0) * f64::from(k) / 1000.0;
            let p = f.curve.point(s);
            assert!(
                a.distance(p) <= f.tolerance && b.distance(p) <= f.tolerance,
                "at {s}"
            );
            for (surf, pc) in [(a, &f.pcurves[0]), (b, &f.pcurves[1])] {
                let q = pc.point(s);
                assert!(
                    surf.point(q.x, q.y).distance(p) <= f.tolerance,
                    "pcurve at {s}"
                );
            }
        }
    }

    /// A 10 µm arc starting at a spline's pole (the corner patches of
    /// ST's NUCLEO board's capacitors, issue #434): a millionth of the way
    /// in still lies within resolution of the pole, where projection gives
    /// the pole's corner and the parameters no derivative, so the fit was
    /// `Uncertain` and healing found no pcurve. It steps further in.
    #[test]
    fn a_small_arc_from_a_splines_pole_is_fitted() {
        let r = 1e-5;
        let o = Point3::new(0.0, 0.0, 0.0);
        let z = Vector3::new(0.0, 0.0, 1.0);
        let sphere = Surface::Sphere(
            Sphere::new(Frame::new(o, z, Vector3::new(1.0, 0.0, 0.0)).unwrap(), r).unwrap(),
        );
        let (n, _) = sphere.to_nurbs([[0.0; 2]; 2]).unwrap();
        let surface = Surface::Nurbs(std::sync::Arc::new(n));
        // A meridian from the north pole down to the equator.
        let meridian = Curve::Circle(
            crate::geom::Circle::new(Frame::new(o, Vector3::new(0.0, 1.0, 0.0), z).unwrap(), r)
                .unwrap(),
        );
        let quarter = core::f64::consts::FRAC_PI_2;
        assert!(meridian.point(0.0).distance(Point3::new(0.0, 0.0, r)) < 1e-20);
        // From the pole, and to it.
        for range in [[0.0, quarter], [-quarter, 0.0]] {
            let (pc, bound) = fit_pcurve_within(
                &surface,
                &meridian,
                range,
                LINEAR_RESOLUTION,
                512,
                &Meter::free(), // unmetered: a test
            )
            .unwrap();
            assert!(bound <= 10.0 * LINEAR_RESOLUTION);
            for k in 0..=64 {
                let t = range[0] + (range[1] - range[0]) * f64::from(k) / 64.0;
                let q = pc.point(t);
                assert!(
                    surface.point(q.x, q.y).distance(meridian.point(t)) <= bound,
                    "at {t}"
                );
            }
        }
    }

    #[test]
    fn a_span_bounds_its_second_derivative_by_its_own_parameter() {
        // C(x) = (x³, 0, 0): C'' = 6x, at most 6 over [0.5, 1] whatever
        // part is bounded.
        let span = piece(
            [
                Vector3::ZERO,
                Vector3::ZERO,
                Vector3::ZERO,
                Vector3::new(1.0, 0.0, 0.0),
            ],
            [0.0, 1.0],
        );
        let t = SpanTarget(&span);
        assert!(t.second(0.5, 1.0) >= 6.0 * (1.0 - 1e-12));
        assert!(t.second(0.0, 1.0) >= 6.0 * (1.0 - 1e-12));
        assert!(t.second(0.75, 0.875) >= 5.25 * (1.0 - 1e-12));
    }

    #[test]
    fn branches_on_pipes() {
        // The plane x = 1.5 across the tube rolling on a plane: one loop,
        // fitted with the pipe's side certified through its pcurve.
        let pipe = crate::geom::pipe::tests::on_plane();
        let plane = Surface::Plane(crate::geom::Plane::new(
            crate::geom::Frame::new(
                Point3::new(1.5, 0.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
            )
            .unwrap(),
        ));
        let region = crate::geom::Box3::new(
            Point3::new(-10.0, -10.0, -10.0),
            Point3::new(10.0, 10.0, 10.0),
        );
        let topo = super::super::sheet_trace::trace(
            &Surface::Pipe(std::sync::Arc::new(pipe.clone())),
            &plane,
            &region,
            &crate::work::Meter::free(), // unmetered: a test
        )
        .unwrap();
        let ps = Surface::Pipe(std::sync::Arc::new(pipe));
        // unmetered: a test
        let f = fit_branch(
            [&ps, &plane],
            &topo.branches[0],
            Way::Told,
            // unmetered: a test
            &crate::work::Meter::free(),
        )
        .unwrap();
        assert!(f.tolerance <= 10.0 * LINEAR_RESOLUTION);
        let [d0, d1] = f.curve.domain();
        for i in 0..=100 {
            let t = d0 + (d1 - d0) * f64::from(i) / 100.0;
            let p = f.curve.point(t);
            assert!(ps.distance(p) <= f.tolerance && plane.distance(p) <= f.tolerance);
            for (k, s) in [&ps, &plane].into_iter().enumerate() {
                let uv = f.pcurves[k].point(t);
                assert!(s.point(uv.x, uv.y).distance(p) <= f.tolerance, "{k} at {t}");
            }
        }
        // Closed: it ends where it starts.
        assert!(f.curve.point(d0).distance(f.curve.point(d1)) <= f.tolerance);
    }

    #[test]
    fn a_step_that_overflows_is_uncertain() {
        // #2197: a straight pipe along x on the plane z = 0, and a plane
        // tilted by 1e-310 from the one square to the pipe's foot. The
        // three rows' determinant is that tilt, neither zero nor infinite,
        // and the step across it overflows. Taken, it asked the pipe for
        // the foot of no point, which it has none of.
        let knots = crate::geom::KnotVector::clamped(3, &[0.0, 1.0], &[4, 4]).unwrap();
        let points = (0..4)
            .map(|i| Point3::new(f64::from(i), 0.0, 1.0))
            .collect();
        let spine = crate::geom::NurbsCurve::new(knots, points, None).unwrap();
        let pipe = Pipe::new(
            Curve::Nurbs(std::sync::Arc::new(spine)),
            1.0,
            Surface::Plane(Plane::new(Frame::WORLD)),
        )
        .unwrap();
        let x = Vector3::new(1.0, 0.0, 0.0);
        let plane = Surface::Plane(Plane::new(
            Frame::new(Point3::ORIGIN, Vector3::new(0.0, 1e-310, 1.0), x).unwrap(),
        ));
        let ps = Surface::Pipe(std::sync::Arc::new(pipe));
        let surfaces = [&ps, &plane];
        // unmetered: a unit test
        let meter = Meter::free();
        let branch = Branch {
            surfaces,
            imps: surfaces.map(Side::of),
            told: true,
            meter: &meter,
        };
        let sample = |s: f64| Sample {
            s,
            p: Point3::new(1.5 + s, 0.0, 3.0),
            d: x,
            uv: [Point2::new(0.5, 0.0), Point2::new(0.0, 0.0)],
            duv: [Vector2::new(1.0, 0.0); 2],
            way: None,
        };
        assert!(matches!(
            branch.between(&sample(-1e-3), &sample(1e-3)),
            Err(Failure::Uncertain)
        ));
    }

    #[test]
    fn traced_branches_fit_within_resolution() {
        let region = Box3::new(Point3::new(-6.0, -6.0, -6.0), Point3::new(6.0, 6.0, 6.0));
        let pairs = [
            (
                Surface::Cylinder(
                    Cylinder::new(frame((0.0, 0.0, 0.0), (0.0, 0.0, 1.0)), 2.0).unwrap(),
                ),
                Surface::Cylinder(
                    Cylinder::new(frame((0.0, 0.3, 0.0), (1.0, 0.0, 0.0)), 1.0).unwrap(),
                ),
            ),
            (
                Surface::Plane(Plane::new(frame((0.0, 0.0, 0.3), (0.2, 0.1, 1.0)))),
                Surface::Torus(
                    Torus::new(frame((0.0, 0.0, 0.0), (0.0, 0.0, 1.0)), 3.0, 1.0).unwrap(),
                ),
            ),
            (
                Surface::Cylinder(
                    Cylinder::new(frame((0.0, 0.0, 0.0), (0.0, 0.0, 1.0)), 1.0).unwrap(),
                ),
                Surface::Sphere(Sphere::new(frame((1.2, 0.0, 0.0), (0.0, 0.0, 1.0)), 1.0).unwrap()),
            ),
        ];
        for (a, b) in pairs {
            let topo = trace(&a, &b, &region, &crate::work::Meter::free()).unwrap(); // unmetered: a test
            assert!(!topo.branches.is_empty());
            for br in &topo.branches {
                // unmetered: a test
                let f = fit_branch([&a, &b], br, Way::Told, &crate::work::Meter::free()).unwrap();
                sound(&a, &b, &f);
                if br.closed {
                    let [s0, s1] = f.curve.domain();
                    assert!(f.curve.point(s0).distance(f.curve.point(s1)) <= 1e-12);
                }
            }
        }
    }

    #[test]
    fn a_latitude_lifted_off_a_sphere_is_its_circle() {
        use crate::geom::{Curve2, Line2, Vector2};
        let s = Surface::Sphere(Sphere::new(frame((1.0, 2.0, 3.0), (0.0, 0.6, 0.8)), 2.0).unwrap());
        let lat = 0.4;
        let line =
            Curve2::Line2(Line2::new(Point2::new(0.0, lat), Vector2::new(1.0, 0.0)).unwrap());
        let tau = core::f64::consts::TAU;
        // The circle's parameter is half the pcurve's, from 1.
        // unmetered: a test
        let lifted = fit_along(
            &s,
            &line,
            [-2.0, 2.0],
            [1.0, 1.0 + tau / 2.0],
            // unmetered: a test
            &crate::work::Meter::free(),
        )
        .unwrap();
        assert!(lifted.tolerance <= LINEAR_RESOLUTION * 1.0001);
        let [a, b] = lifted.curve.domain();
        assert_eq!([a, b], [1.0, 1.0 + tau / 2.0]);
        assert!(lifted.curve.point(a).distance(lifted.curve.point(b)) < 1e-12);
        for i in 0..=50 {
            let t = a + (b - a) * i as f64 / 50.0;
            let want = s.point(-2.0 + 2.0 * t, lat);
            assert!(lifted.curve.point(t).distance(want) <= lifted.tolerance);
            let uv = lifted.pcurve.point(t);
            assert!(s.point(uv.x, uv.y).distance(lifted.curve.point(t)) <= lifted.tolerance);
        }
    }

    #[test]
    fn a_pcurve_for_an_oblique_ellipse_on_a_cylinder() {
        let cyl = Surface::Cylinder(Cylinder::new(Frame::WORLD, 1.0).unwrap());
        let f = Frame::new(
            Point3::ORIGIN,
            Vector3::new(0.0, 0.6, 1.0),
            Vector3::new(0.0, 1.0, -0.6),
        )
        .unwrap();
        let cz = 1.0 / Vector3::new(0.0, 0.6, 1.0).length();
        let e = Curve::Ellipse(Ellipse::new(f, 1.0 / cz, 1.0).unwrap());
        // unmetered: a test
        let (pc, tol) = fit_pcurve(
            &cyl,
            &e,
            [0.0, core::f64::consts::TAU],
            // unmetered: a test
            &crate::work::Meter::free(),
        )
        .unwrap();
        assert!(tol <= 10.0 * LINEAR_RESOLUTION);
        for k in 0..=500 {
            let t = core::f64::consts::TAU * f64::from(k) / 500.0;
            let q = pc.point(t);
            assert!(cyl.point(q.x, q.y).distance(e.point(t)) <= tol);
        }
        // Once round the cylinder: the pcurve winds a whole period in u.
        let (a, b) = (pc.point(0.0), pc.point(core::f64::consts::TAU));
        assert!(((b.x - a.x).abs() - core::f64::consts::TAU).abs() < 1e-9);
    }

    #[test]
    fn a_pcurve_on_a_spline_surface() {
        // The same ellipse on the cylinder's exact rational form: the fit
        // is certified through the spline's first derivatives.
        let cyl = Surface::Cylinder(Cylinder::new(Frame::WORLD, 1.0).unwrap());
        let (n, _) = cyl
            .to_nurbs([[0.0, core::f64::consts::TAU], [-2.0, 2.0]])
            .unwrap();
        let spline = Surface::Nurbs(std::sync::Arc::new(n));
        let f = Frame::new(
            Point3::ORIGIN,
            Vector3::new(0.0, 0.6, 1.0),
            Vector3::new(0.0, 1.0, -0.6),
        )
        .unwrap();
        let cz = 1.0 / Vector3::new(0.0, 0.6, 1.0).length();
        let e = Curve::Ellipse(Ellipse::new(f, 1.0 / cz, 1.0).unwrap());
        // unmetered: a test
        let (pc, tol) = fit_pcurve(&spline, &e, [0.5, 2.5], &crate::work::Meter::free()).unwrap();
        assert!(tol <= 10.0 * LINEAR_RESOLUTION);
        for k in 0..=500 {
            let t = 0.5 + 2.0 * f64::from(k) / 500.0;
            let q = pc.point(t);
            assert!(spline.point(q.x, q.y).distance(e.point(t)) <= tol);
        }
    }

    #[test]
    fn the_third_order_bound_holds_and_is_tight() {
        // A cubic pcurve on the cylinder's exact rational form, and a
        // span through its image's ends with their derivatives (a cubic
        // Hermite span, as a fit makes), pushed off by `push`: the bound
        // over every part holds against samples, and for the span on the
        // surface certifies at resolution with no halving.
        let cyl = Surface::Cylinder(Cylinder::new(Frame::WORLD, 1.0).unwrap());
        let (n, _) = cyl
            .to_nurbs([[0.0, core::f64::consts::TAU], [-2.0, 2.0]])
            .unwrap();
        let spline = Surface::Nurbs(std::sync::Arc::new(n));
        let sheet = Sheet::of(&spline);
        let p = piece(
            [
                Vector2::new(0.4, -0.3),
                Vector2::new(0.43, -0.28),
                Vector2::new(0.47, -0.27),
                Vector2::new(0.5, -0.25),
            ],
            [0.0, 1.0],
        );
        let image = |x: f64| {
            let (q, dq) = eval(&p, x);
            let e = spline.eval(q.x, q.y);
            (e.point.to_vector(), e.du * dq.x + e.dv * dq.y)
        };
        let ((a, da), (b, db)) = (image(0.0), image(1.0));
        for push in [0.0, 1e-9, 1e-6] {
            let off = Vector3::new(push, -push, 0.5 * push);
            let c = piece(hermite(a + off, da, b, db, 1.0), [0.0, 1.0]);
            for [x0, x1] in [[0.0, 1.0], [0.0, 0.5], [0.3, 0.45], [0.9, 1.0]] {
                let (pp, cc) = (sub(&p, x0, x1), sub(&c, x0, x1));
                for jets in [Jets::Cut, Jets::Cells] {
                    let (bound, _) =
                        third_order(&spline, &sheet, &p, &c, (&pp, &cc), [x0, x1], jets).unwrap();
                    let worst = (0..=400)
                        .map(|k| {
                            let x = x0 + (x1 - x0) * f64::from(k) / 400.0;
                            let (q, _) = eval(&p, x);
                            let (cp, _) = eval(&c, x);
                            (spline.point(q.x, q.y).to_vector() - cp).length()
                        })
                        .fold(0.0, f64::max);
                    assert!(
                        worst <= bound,
                        "{jets:?} {push} [{x0}, {x1}]: {worst} > {bound}"
                    );
                    if push == 0.0 && [x0, x1] == [0.0, 1.0] {
                        // The Hermite span's own error, not the enclosures'.
                        assert!(
                            bound <= 1e3 * worst.max(LINEAR_RESOLUTION),
                            "{jets:?} {bound}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_pcurve_round_a_cone_far_from_its_axis_does_not_jump_a_period() {
        // A plane cutting a frustum's cone obliquely, as a block's side
        // does: round the far side of its ellipse, u turns more than half a
        // period between the first coarse samples.
        let cone = Surface::Cone(
            crate::geom::Cone::new(
                Frame::new(
                    Point3::new(
                        -0.008608865348833917,
                        -0.08458643353936435,
                        -0.5818371950286672,
                    ),
                    Vector3::new(
                        -0.014640514631474661,
                        -0.14385042252113564,
                        -0.9894911375408151,
                    ),
                    Vector3::new(
                        0.9943270645299778,
                        0.10217408365665531,
                        -0.029565949538618703,
                    ),
                )
                .unwrap(),
                0.6382232064294462,
                0.30070550424513104,
            )
            .unwrap(),
        );
        let plane = Surface::Plane(Plane::new(
            Frame::new(
                Point3::new(
                    -0.34557856925691477,
                    -0.1495225089465062,
                    -0.3751246083485936,
                ),
                Vector3::new(
                    -0.7905403965321923,
                    -0.47628647730274276,
                    0.38496372944638296,
                ),
                Vector3::new(
                    -0.28374551106380286,
                    0.8419254014805647,
                    0.45896634222231497,
                ),
            )
            .unwrap(),
        ));
        let region = Box3::new(Point3::new(-2.0, -2.0, -2.0), Point3::new(2.0, 2.0, 2.0));
        let super::super::ss::SurfaceHit::Meet { branches, .. } =
            super::super::ss::surface_surface(&plane, &cone, &region).unwrap()
        else {
            panic!("the plane cuts the cone");
        };
        let br = &branches[0];
        // Most of a turn, wrapping past the end of the branch's period.
        let range = [2.8968530636395937, 9.154404442385939];
        // unmetered: a test
        let (pc, tol) = fit_pcurve(&cone, &br.curve, range, &crate::work::Meter::free()).unwrap();
        assert!(tol <= 10.0 * LINEAR_RESOLUTION);
        for k in 0..=1000 {
            let t = range[0] + (range[1] - range[0]) * f64::from(k) / 1000.0;
            let q = pc.point(t);
            assert!(
                cone.point(q.x, q.y).distance(br.curve.point(t)) <= tol,
                "at {t}"
            );
        }
    }

    #[test]
    fn a_branch_circling_a_cone_near_its_apex_fits() {
        // Traced points far apart in the cone's u, where the branch
        // circles close to the apex: the fit once unwrapped one of them a
        // whole turn off.
        let cyl = Surface::Cylinder(
            Cylinder::new(
                Frame::new(
                    Point3::new(
                        -0.8946768561859982,
                        -0.3615966316378397,
                        0.009269854858855286,
                    ),
                    Vector3::new(
                        0.9593409230085277,
                        -0.10535328343257638,
                        0.26185048999595406,
                    ),
                    Vector3::new(-0.1623643923734811, 0.5528694784616957, 0.8172962399734156),
                )
                .unwrap(),
                0.4851043671149046,
            )
            .unwrap(),
        );
        let cone = Surface::Cone(
            crate::geom::Cone::new(
                Frame::new(
                    Point3::new(-0.48069991826021563, 0.56441049213183, -0.1300870642674332),
                    Vector3::new(-0.0608342608644305, 0.973382288344374, 0.22096631743898965),
                    Vector3::new(
                        -0.44890637296677166,
                        -0.22440518028775924,
                        0.8649424162161525,
                    ),
                )
                .unwrap(),
                0.28,
                0.23690987726266408,
            )
            .unwrap(),
        );
        let region = Box3::new(
            Point3::new(
                -0.6106052900341638,
                -0.4974128179537064,
                -0.3959755072762124,
            ),
            Point3::new(
                -0.29050023515201845,
                0.11878921127194264,
                -0.08320369748928888,
            ),
        );
        let topo = trace(&cyl, &cone, &region, &crate::work::Meter::free()).unwrap(); // unmetered: a test
        assert!(!topo.branches.is_empty());
        for br in &topo.branches {
            // unmetered: a test
            let f = fit_branch([&cyl, &cone], br, Way::Told, &crate::work::Meter::free()).unwrap();
            sound(&cyl, &cone, &f);
        }
    }

    #[test]
    fn a_branch_traced_there_and_back_is_refused() {
        // The points of an open stretch of a branch, then back again,
        // claimed closed: they lie on both surfaces, but the curve through
        // them doubles back on itself.
        let cyl =
            Surface::Cylinder(Cylinder::new(frame((0.0, 0.0, 0.0), (0.0, 0.0, 1.0)), 1.0).unwrap());
        let sphere =
            Surface::Sphere(Sphere::new(frame((1.2, 0.0, 0.0), (0.0, 0.0, 1.0)), 1.0).unwrap());
        let region = Box3::new(Point3::new(-6.0, -6.0, -6.0), Point3::new(6.0, 6.0, 6.0));
        let topo = trace(&cyl, &sphere, &region, &crate::work::Meter::free()).unwrap(); // unmetered: a test
        let br = &topo.branches[0];
        let n = br.points.len();
        assert!(n >= 6);
        let half = &br.points[..n / 2];
        let mut there_and_back: Vec<Point3> = half.to_vec();
        there_and_back.extend(half[1..half.len() - 1].iter().rev());
        let folded = Traced {
            points: there_and_back,
            closed: true,
            params: Vec::new(),
        };
        assert_eq!(
            fit_branch(
                [&cyl, &sphere],
                &folded,
                Way::Told,
                &crate::work::Meter::free() // unmetered: a test
            )
            .err(),
            Some(Failure::Uncertain)
        );
        // The branch as traced still fits.
        // unmetered: a test
        sound(
            &cyl,
            &sphere,
            // unmetered: a test
            &fit_branch([&cyl, &sphere], br, Way::Told, &crate::work::Meter::free()).unwrap(),
        );
    }

    #[test]
    fn a_fit_halts_at_its_budget() {
        use crate::work::Work;
        // The oblique ellipse on a cylinder of the pcurve test.
        let cyl = Surface::Cylinder(Cylinder::new(Frame::WORLD, 1.0).unwrap());
        let f = Frame::new(
            Point3::ORIGIN,
            Vector3::new(0.0, 0.6, 1.0),
            Vector3::new(0.0, 1.0, -0.6),
        )
        .unwrap();
        let cz = 1.0 / Vector3::new(0.0, 0.6, 1.0).length();
        let e = Curve::Ellipse(Ellipse::new(f, 1.0 / cz, 1.0).unwrap());
        let range = [0.0, core::f64::consts::TAU];
        let w = Work::unlimited();
        let m = Meter::new(&w);
        assert!(fit_pcurve(&cyl, &e, range, &m).is_ok());
        assert!(m.spent() > 0);
        let w = Work::unlimited().with_budget(0);
        let m = Meter::new(&w);
        assert!(fit_pcurve(&cyl, &e, range, &m).is_err());
        assert!(m.halted());
    }
}

#[cfg(test)]
mod helix_tests {
    use super::*;
    use crate::geom::{Cylinder, Frame, Hand, Helix};
    use std::sync::Arc;

    /// Issue #320: a helix of many turns on its cylinder (KiCad's Würth
    /// inductors wind 10 to 28). The first eight samples are each several
    /// turns apart, and unwrapped next to each other they look a fraction
    /// of a turn apart: the fit kept a jump of a whole period between
    /// them that refining never closed, and healing found no pcurve.
    #[test]
    fn a_helix_of_many_turns_fits_on_its_cylinder() {
        let frame = Frame::WORLD;
        let cylinder = Surface::Cylinder(Cylinder::new(frame, 7.2e-3).unwrap());
        for turns in [10.0] {
            let helix = Helix {
                frame,
                radius: 7.2e-3,
                pitch: 1e-3,
                taper: 0.0,
                turns,
                hand: Hand::Right,
            };
            let (n, bound) = helix.to_nurbs(1e-7).unwrap();
            let curve = Curve::Nurbs(Arc::new(n));
            let range = match &curve {
                Curve::Nurbs(n) => n.domain(),
                _ => unreachable!(),
            };
            let pieces = match &curve {
                Curve::Nurbs(n) => n.pieces().len(),
                _ => unreachable!(),
            };
            let target = 2.0 * bound.max(LINEAR_RESOLUTION);
            let (pc, b) = fit_pcurve_within(
                &cylinder,
                &curve,
                range,
                target,
                16 * pieces,
                &Meter::free(), // unmetered: a test
            )
            .unwrap_or_else(|e| panic!("{turns} turns: {e:?}"));
            assert!(b <= 10.0 * target, "{turns} turns: {b}");
            // It winds round as the helix does.
            let (a, z) = (pc.point(range[0]), pc.point(range[1]));
            assert!(((z.x - a.x).abs() - turns * core::f64::consts::TAU).abs() < 1e-6);
            for k in 0..=500 {
                let t = range[0] + (range[1] - range[0]) * f64::from(k) / 500.0;
                let q = pc.point(t);
                assert!(cylinder.point(q.x, q.y).distance(curve.point(t)) <= b);
            }
        }
    }
}

#[cfg(test)]
mod stalled_row_tests {
    use super::*;
    use crate::geom::{Frame, KnotVector, Line, NurbsSurface, Sphere, Torus};
    use std::sync::Arc;

    /// Issue #240: a spline whose `v` direction repeats its first row of
    /// control points has no speed across that row (`S_v = 0` all along
    /// it, while `S_u` doesn't vanish: no pole). Here it is the plane
    /// `(u, v², 0)` in millimetres. An edge ending on the row has no
    /// parameter derivative there, and a point a millionth in still
    /// projects onto the row, so the fit found no sample at the end, and
    /// healing no pcurve (the Voron's quarter ellipses on spline fillets).
    #[test]
    fn an_edge_ending_on_a_row_without_speed_fits() {
        let k1 = KnotVector::clamped(1, &[0.0, 1.0], &[2, 2]).unwrap();
        let k2 = KnotVector::clamped(2, &[0.0, 1.0], &[3, 3]).unwrap();
        // A millimetre across, as the fillets are (a tenth of one there).
        let p = |x: f64, y: f64| Point3::new(1e-3 * x, 1e-3 * y, 0.0);
        let points = vec![
            p(0.0, 0.0),
            p(0.0, 0.0),
            p(0.0, 1.0),
            p(1.0, 0.0),
            p(1.0, 0.0),
            p(1.0, 1.0),
        ];
        let s = Surface::Nurbs(Arc::new(NurbsSurface::new([k1, k2], points, None).unwrap()));
        assert_eq!(s.eval(0.5, 0.0).dv.length(), 0.0);
        let line = Curve::Line(Line::through(p(0.5, 0.5), p(0.5, 0.0)).unwrap());
        let range = [0.0, 0.5e-3];
        let (pc, b) = fit_pcurve_within(
            &s,
            &line,
            range,
            LINEAR_RESOLUTION,
            512,
            &Meter::free(), // unmetered: a test
        )
        .expect("a pcurve");
        assert!(b <= 10.0 * LINEAR_RESOLUTION, "{b}");
        let end = pc.point(range[1]);
        assert!((end.x - 0.5).abs() < 1e-9 && end.y.abs() < 1e-4, "{end:?}");
        for k in 0..=500 {
            let t = range[0] + (range[1] - range[0]) * f64::from(k) / 500.0;
            let q = pc.point(t);
            assert!(s.point(q.x, q.y).distance(line.point(t)) <= b);
        }
    }

    /// Plan 31.E, Task 4: a contour's span lifted to third order
    /// (`sheet_pcurve_bound`) is certified as the second order's is, at
    /// resolution, with fewer bound calls: the error vanishes to second
    /// order where the fit follows the surface.
    #[test]
    fn a_contour_lift_is_certified_to_third_order() {
        let tau = core::f64::consts::TAU;
        let torus = Surface::Torus(Torus::new(Frame::WORLD, 2.0, 0.5).unwrap());
        let (n, _) = torus.to_nurbs([[0.0, tau], [0.0, tau]]).unwrap();
        let s = Surface::Nurbs(std::sync::Arc::new(n));
        let pc = NurbsCurve2::new(
            KnotVector::clamped(3, &[0.0, 1.0], &[4, 4]).unwrap(),
            vec![
                Point2::new(0.2, 0.3),
                Point2::new(0.6, 0.5),
                Point2::new(1.0, 0.8),
                Point2::new(1.4, 1.1),
            ],
            None,
        )
        .unwrap();
        let c = Curve2::Nurbs2(std::sync::Arc::new(pc));
        let mut got = Vec::new();
        for third in [false, true] {
            BOUND_CALLS.with(|n| n.set(0));
            // unmetered: a test
            let m = crate::work::Meter::free();
            let l = lifted(&s, &c, [0.0, 1.0], [0.0, 1.0], 1, &m, third).unwrap();
            assert!(l.tolerance <= LINEAR_RESOLUTION, "{third}: {}", l.tolerance);
            got.push(BOUND_CALLS.with(|n| n.get()));
        }
        assert!(
            got[1] < got[0],
            "bound calls, second order then third: {got:?}"
        );
    }

    /// Plan 31.E, Task 4: seeded cubic pcurves on spline tori and spheres,
    /// lifted to third order: the lifted curve stays within its certified
    /// tolerance of the surface along its pcurve, at 1,001 samples.
    #[test]
    fn third_order_contour_lifts_bound_the_error() {
        let tau = core::f64::consts::TAU;
        let torus = Surface::Torus(Torus::new(Frame::WORLD, 2.0, 0.5).unwrap());
        let (nt, _) = torus.to_nurbs([[0.0, tau], [0.0, tau]]).unwrap();
        let sphere = Surface::Sphere(Sphere::new(Frame::WORLD, 1.0).unwrap());
        let (ns, _) = sphere.to_nurbs([[0.0; 2]; 2]).unwrap();
        let surfaces = [
            (
                Surface::Nurbs(std::sync::Arc::new(nt)),
                [[0.1, 6.0], [0.1, 6.0]],
            ),
            (
                Surface::Nurbs(std::sync::Arc::new(ns)),
                [[0.1, 6.0], [-1.2, 1.2]],
            ),
        ];
        let mut state = 0x31e_u64;
        let mut next = |lo: f64, hi: f64| {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            lo + (hi - lo) * ((state >> 11) as f64 / (1u64 << 53) as f64)
        };
        let mut lifted_count = 0;
        for k in 0..64 {
            let (s, [ru, rv]) = &surfaces[k % 2];
            let u0 = next(ru[0], ru[1] - 0.6);
            let v0 = next(rv[0], rv[1] - 0.6);
            let pts: Vec<Point2> = (0..4)
                .map(|i| {
                    let t = f64::from(i) / 3.0;
                    Point2::new(
                        u0 + 0.5 * t + next(-0.03, 0.03),
                        v0 + 0.4 * t + next(-0.03, 0.03),
                    )
                })
                .collect();
            let pc = NurbsCurve2::new(
                KnotVector::clamped(3, &[0.0, 1.0], &[4, 4]).unwrap(),
                pts,
                None,
            )
            .unwrap();
            let c = Curve2::Nurbs2(std::sync::Arc::new(pc));
            // unmetered: a test
            let m = crate::work::Meter::free();
            let Ok(l) = lifted(s, &c, [0.0, 1.0], [0.0, 1.0], 1, &m, true) else {
                continue;
            };
            lifted_count += 1;
            for i in 0..=1000 {
                let t = f64::from(i) / 1000.0;
                let q = l.pcurve.point(t);
                let gap = s.point(q.x, q.y).distance(l.curve.point(t));
                assert!(gap <= l.tolerance, "case {k}: {gap} past {}", l.tolerance);
            }
        }
        assert!(lifted_count >= 60, "{lifted_count} of 64 lifted");
    }
}
