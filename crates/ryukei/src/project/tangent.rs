//! A touch at a shared tangent endpoint, certified (ryukei 36.E, #2035).
//!
//! Where a silhouette ends on its rim, its image ends tangent to the
//! rim's, and the two stay within the tolerance over a band about
//! `√(2·tol/Δκ)` long: far longer than a touch, so the subdivision of
//! [`crate::geom::intersect2`] spends its whole budget on the band's edge.
//! Here the meeting is decided once. Both images are written as graphs
//! over their common tangent at the shared point `Q`; where the
//! difference of the graphs `h` is certified convex (or concave) with a
//! margin, small at `Q` and past the tolerance at the neighbourhood's far
//! end, the curves come within the tolerance only in one band at `Q`:
//! one touch, reported at `Q`. Every check is an interval range of a
//! Bernstein polynomial of the pieces' homogeneous coordinates; floats
//! only choose the frame and the neighbourhood.

use crate::geom::bernstein::Bernstein;
use crate::geom::chain2::{Chain2, Piece2};
use crate::geom::intersect2::SLACK_2D;
use crate::geom::{Curve2, Vector2};
use crate::interval::Interval;
use crate::work::Meter;

/// A touch at a shared tangent endpoint, certified.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct TangentEnd {
    /// The image parameters of the touch, on `a` and on `b`.
    pub(super) ta: f64,
    pub(super) tb: f64,
    pub(super) at: Vector2,
    /// The image parameter stretches about it the certificate covers,
    /// each within its curve's range, increasing.
    pub(super) na: [f64; 2],
    pub(super) nb: [f64; 2],
    /// The band's half-width bound `√(2·tol/μ)`, `μ` the certified least
    /// `|h''|`: how far from the point the curves can stay within the
    /// tolerance.
    pub(super) band: f64,
}

/// The largest sine between the two tangents at a candidate: a filter
/// only, the certificate decides.
const TANGENT_SINE: f64 = 1e-4;

/// The least curvature difference the neighbourhood ladder plans for.
const LEAST_DK: f64 = 1e-3;

/// How many equal parts each piece is cut into for its bounds: 2⁴.
const PARTS: usize = 16;

/// How far apart, in tolerances, `a`'s neighbourhood ends must be from
/// `b`'s in the tangent's direction.
const MARGIN: f64 = 4.0;

/// The touch where an end of `b` lies on `a`'s interior, tangent, or an
/// end of `a` on `b`'s, when it can be certified; ranges may run either
/// way. `None` leaves the pair to the subdivision.
pub(super) fn tangent_end(
    a: (&Curve2, [f64; 2]),
    b: (&Curve2, [f64; 2]),
    tol: f64,
    m: &Meter,
) -> Option<TangentEnd> {
    let sorted = |r: [f64; 2]| [r[0].min(r[1]), r[0].max(r[1])];
    let (ra, rb) = (sorted(a.1), sorted(b.1));
    for q in rb {
        if let Some(t) = end_on(a.0, ra, b.0, rb, q, tol, m) {
            return Some(t);
        }
    }
    for q in ra {
        if let Some(t) = end_on(b.0, rb, a.0, ra, q, tol, m) {
            return Some(TangentEnd {
                ta: t.tb,
                tb: t.ta,
                at: t.at,
                na: t.nb,
                nb: t.na,
                band: t.band,
            });
        }
    }
    None
}

/// `b`'s end at `q` on `a`'s interior, certified.
#[allow(clippy::too_many_arguments)]
fn end_on(
    a: &Curve2,
    ra: [f64; 2],
    b: &Curve2,
    rb: [f64; 2],
    q: f64,
    tol: f64,
    m: &Meter,
) -> Option<TangentEnd> {
    let q_pt = b.point(q);
    let mut u = a.project(q_pt).param;
    if let Some(p) = a.period() {
        // Into the range, if a turn of the period gets it there.
        let k = ((ra[0] - u) / p).ceil();
        u += k * p;
    }
    if !(ra[0] < u && u < ra[1]) || a.point(u).distance(q_pt) > tol {
        return None;
    }
    let (ea, eb) = (a.eval(u), b.eval(q));
    let (sa, sb) = (ea.d1.length(), eb.d1.length());
    if sa == 0.0 || sb == 0.0 {
        return None;
    }
    let e = ea.d1 / sa;
    if (e.x * eb.d1.y - e.y * eb.d1.x).abs() > TANGENT_SINE * sb {
        return None;
    }
    let n = Vector2::new(-e.y, e.x);
    // The float curvature difference of the two graphs, for the ladder.
    let graph = |d1: Vector2, d2: Vector2| {
        let x1 = d1.dot(e);
        (x1 * d2.dot(n) - d1.dot(n) * d2.dot(e)) / (x1 * x1 * x1)
    };
    let dk = (graph(eb.d1, eb.d2) - graph(ea.d1, ea.d2))
        .abs()
        .max(LEAST_DK);
    let least = 8.0 * crate::math::sqrt(2.0 * tol / dk);
    let diag = |c: &Curve2, r: [f64; 2]| {
        let bx = c.bounds(r);
        bx.min().distance(bx.max())
    };
    let mut rho = diag(a, ra).min(diag(b, rb)) / 8.0;
    // `b` runs from `q` into its range.
    let inward = if q == rb[0] { 1.0 } else { -1.0 };
    while rho >= least {
        m.charge(1).ok()?;
        let du = rho / sa;
        let na = [(u - du).max(ra[0]), (u + du).min(ra[1])];
        let dt = rho / (2.0 * sb);
        let far = (q + inward * dt).clamp(rb[0], rb[1]);
        let nb = [q.min(far), q.max(far)];
        if na[0] < na[1] && nb[0] < nb[1] {
            let frame = Frame {
                e,
                n,
                q: q_pt.to_vector(),
            };
            // `b` from `q`, so its chain starts at `q`.
            if let Some(mu) = certified(&frame, a, na, u, b, [q, far], tol) {
                return Some(TangentEnd {
                    ta: u,
                    tb: q,
                    at: q_pt.to_vector(),
                    na,
                    nb,
                    band: crate::math::sqrt(2.0 * tol / mu),
                });
            }
        }
        rho /= 2.0;
    }
    None
}

/// The tangent frame at the shared point: `e` along the tangent, `n`
/// across it, `q` the point.
struct Frame {
    e: Vector2,
    n: Vector2,
    q: Vector2,
}

/// A piece's homogeneous coordinates in the frame, `x̂ = e·(p − q) w`,
/// `ŷ = n·(p − q) w` and `w`, as Bernstein polynomials, and what the
/// graph bounds read: `D = x̂' W − x̂ W'` (`W² dx/ds`), `N = ŷ' W − ŷ W'`
/// (`W² dy/ds`) and `K = det(H, H', H'')` (`W³ (x'y'' − y'x'')`), so the
/// graph's slope is `N / D` and its second derivative `K W³ / D³`.
struct Graph {
    w: Bernstein,
    d: Bernstein,
    nn: Bernstein,
    k: Bernstein,
}

impl Graph {
    fn new(f: &Frame, p: &Piece2) -> Self {
        let iv = Interval::point;
        let coord = |dir: Vector2| {
            Bernstein::new(
                p.pts
                    .iter()
                    .map(|h| {
                        (iv(dir.x) * (iv(h.p.x) - iv(f.q.x)) + iv(dir.y) * (iv(h.p.y) - iv(f.q.y)))
                            * iv(h.w)
                    })
                    .collect(),
            )
        };
        let (x, y) = (coord(f.e), coord(f.n));
        let w = Bernstein::new(p.pts.iter().map(|h| iv(h.w)).collect());
        let (x1, y1, w1) = (x.deriv(), y.deriv(), w.deriv());
        let (x2, y2, w2) = (x1.deriv(), y1.deriv(), w1.deriv());
        let d = x1.mul(&w).sub(&x.mul(&w1));
        let nn = y1.mul(&w).sub(&y.mul(&w1));
        let k = x
            .mul(&y1.mul(&w2).sub(&w1.mul(&y2)))
            .sub(&y.mul(&x1.mul(&w2).sub(&w1.mul(&x2))))
            .add(&w.mul(&x1.mul(&y2).sub(&y1.mul(&x2))));
        Self { w, d, nn, k }
    }

    /// The hulls of the slope and the second derivative over the piece,
    /// part by part; `None` where `D` isn't one-signed (`dir`) on a part.
    fn bounds(&self, dir: f64) -> Option<(Interval, Interval)> {
        let mut out: Option<(Interval, Interval)> = None;
        for i in 0..PARTS {
            let (s0, s1) = (i as f64 / PARTS as f64, (i + 1) as f64 / PARTS as f64);
            let d = self.d.part(s0, s1).range();
            if !(d.lo() * dir > 0.0 && d.hi() * dir > 0.0) {
                return None;
            }
            let w = self.w.part(s0, s1).range();
            let slope = self.nn.part(s0, s1).range().checked_div(d)?;
            let curv = (self.k.part(s0, s1).range() * w * w * w).checked_div(d * d * d)?;
            out = Some(match out {
                None => (slope, curv),
                Some((a, b)) => (a.hull(slope), b.hull(curv)),
            });
        }
        out
    }
}

/// The hulls of slope and second derivative over every piece of `c`,
/// with the common sign of `dx/ds` (`None` where it has none).
fn chain_bounds(f: &Frame, c: &Chain2) -> Option<(f64, Interval, Interval)> {
    let first = Graph::new(f, &c.pieces[0]);
    let d0 = first.d.eval(0.5);
    let dir = if d0.lo() > 0.0 {
        1.0
    } else if d0.hi() < 0.0 {
        -1.0
    } else {
        return None;
    };
    let mut out: Option<(Interval, Interval)> = None;
    for p in &c.pieces {
        let (s, k) = Graph::new(f, p).bounds(dir)?;
        out = Some(match out {
            None => (s, k),
            Some((a, b)) => (a.hull(s), b.hull(k)),
        });
    }
    let (s, k) = out?;
    Some((dir, s, k))
}

/// `e·(p − q)` and `n·(p − q)` of a point, as intervals.
fn local(f: &Frame, p: Vector2) -> (Interval, Interval) {
    let iv = Interval::point;
    let (dx, dy) = (iv(p.x) - iv(f.q.x), iv(p.y) - iv(f.q.y));
    (
        iv(f.e.x) * dx + iv(f.e.y) * dy,
        iv(f.n.x) * dx + iv(f.n.y) * dy,
    )
}

/// The certificate over `a` on `na` (about `u`) and `b` from `tb[0]` (its
/// end, the shared point) to `tb[1]`: the certified least `|h''|` when it
/// holds.
fn certified(
    f: &Frame,
    a: &Curve2,
    na: [f64; 2],
    u: f64,
    b: &Curve2,
    tb: [f64; 2],
    tol: f64,
) -> Option<f64> {
    let iv = Interval::point;
    let slack = iv(SLACK_2D);
    let ca = Chain2::new(a, na[0], na[1]);
    let cb = Chain2::new(b, tb[0], tb[1]);
    // 1. Both are graphs over `e`.
    let (Some((_, _, fa)), Some((_, slope_t, fb))) = (chain_bounds(f, &ca), chain_bounds(f, &cb))
    else {
        return None;
    };
    // 2. `b`'s x-extent, from its control points; `a`'s ends past it on
    // either side by the margin.
    let xs = |c: &Chain2| -> Interval {
        let mut x: Option<Interval> = None;
        for p in &c.pieces {
            for h in &p.pts {
                let px = local(f, h.p).0;
                x = Some(x.map_or(px, |y| y.hull(px)));
            }
        }
        x.expect("a chain has points")
    };
    let xt = xs(&cb);
    let gap = iv(MARGIN * tol) + slack;
    let (a0, a1) = (local(f, ca.start()).0, local(f, ca.end()).0);
    let (lo_a, hi_a) = if a0.hi() < a1.lo() {
        (a0, a1)
    } else {
        (a1, a0)
    };
    if !((lo_a + gap).hi() < xt.lo() && xt.hi() < (hi_a - gap).lo()) {
        return None;
    }
    // 3. `h = f_b − f_a` is convex or concave over `b`'s extent, at least
    // `mu` in magnitude.
    let h2 = fb - fa;
    let mu = if h2.lo() > 0.0 {
        h2.lo()
    } else if h2.hi() < 0.0 {
        -h2.hi()
    } else {
        return None;
    };
    // 4. `h` and `h'` at `Q` (x = 0): `b` starts at `Q`, so `f_b(0)` is
    // `0` within the slack; `a` over a stretch about `u` holding x = 0
    // bounds `f_a(0)` by its hull and `f_a'(0)` by its slopes.
    let eta = 4.0 * (tol + SLACK_2D) / a.eval(u).d1.length();
    let near = [(u - eta).max(na[0]), (u + eta).min(na[1])];
    if !(near[0] < near[1]) {
        return None;
    }
    let cn = Chain2::new(a, near[0], near[1]);
    let mut hx: Option<(Interval, Interval)> = None;
    for p in &cn.pieces {
        for h in &p.pts {
            let (x, y) = local(f, h.p);
            hx = Some(hx.map_or((x, y), |(a, b)| (a.hull(x), b.hull(y))));
        }
    }
    let Some((nx, ny)) = hx else {
        return None;
    };
    // The stretch must straddle x = 0 for its hull to bound `f_a(0)`.
    if !(nx.lo() < -SLACK_2D && SLACK_2D < nx.hi()) {
        return None;
    }
    let Some((_, slope_near, _)) = chain_bounds(f, &cn) else {
        return None;
    };
    // `b` starts at `Q` up to rounding: within `|x₀|` of x = 0, so
    // `f_b(0)` is its start's height within `|x₀|` times its slopes, and
    // `f_b'(0)` its start's slope within `|x₀|` times its `f''`.
    let p0 = cb.pieces[0].pts[0].p;
    let p1 = cb.pieces[0].pts[1].p;
    let (b0x, b0y) = local(f, p0);
    let tan = (local(f, p1).0 - b0x, local(f, p1).1 - b0y);
    let Some(slope_b) = tan.1.checked_div(tan.0) else {
        return None;
    };
    let x0 = iv(b0x.mag());
    // |h(0)| ≤ h0, |h'(0)| ≤ h1.
    let h0 = (b0y.abs() + ny.abs() + x0 * iv(slope_t.mag()) + slack).hi();
    let h1 = ((slope_b - slope_near).abs() + x0 * iv(fb.mag())).hi();
    // 5. One band: `σh ≥ −tol` throughout, and past `tol` at the far end.
    let least = mu;
    let mu = iv(mu);
    let Some(dip) = (iv(h1) * iv(h1)).checked_div(iv(2.0) * mu) else {
        return None;
    };
    if !((iv(h0) + dip).hi() < tol) {
        return None;
    }
    // `b`'s far end, the end of its chain.
    let xf = local(f, cb.end()).0.abs();
    let far = mu * xf * xf * iv(0.5) - iv(h0) - iv(h1) * xf;
    (far.lo() > tol).then_some(least)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::{Circle2, Curve2, Frame2, KnotVector, Line2, NurbsCurve2, Point2, Vector2};
    use crate::work::Meter;
    use core::f64::consts::FRAC_PI_2;
    use std::sync::Arc;

    const TOL: f64 = 1e-8;

    /// A unit circle about `(0, 1)`: at `-π/2` it passes through the origin
    /// with tangent `+x` and curvature 1.
    fn circle() -> Curve2 {
        let f = Frame2::new(Point2::new(0.0, 1.0), Vector2::new(1.0, 0.0), true).unwrap();
        Curve2::Circle2(Circle2::new(f, 1.0).unwrap())
    }

    fn rim() -> (Curve2, [f64; 2]) {
        (circle(), [-FRAC_PI_2 - 0.5, -FRAC_PI_2 + 0.5])
    }

    /// `y = k x² / 4` over `x ∈ [0, 1]` as a quadratic Bézier: it starts at
    /// the origin with tangent `+x` and curvature `k / 2`.
    fn parabola_by(k: f64, d: Vector2) -> Curve2 {
        let kv = KnotVector::clamped(2, &[0.0, 1.0], &[3, 3]).unwrap();
        let pts = [(0.0, 0.0), (0.5, 0.0), (1.0, k / 4.0)]
            .map(|(x, y)| Point2::new(x, y) + d)
            .to_vec();
        Curve2::Nurbs2(Arc::new(NurbsCurve2::new(kv, pts, None).unwrap()))
    }

    fn parabola(k: f64) -> Curve2 {
        parabola_by(k, Vector2::new(0.0, 0.0))
    }

    fn certify(a: (&Curve2, [f64; 2]), b: (&Curve2, [f64; 2])) -> Option<TangentEnd> {
        // unmetered: a unit test
        tangent_end(a, b, TOL, &Meter::free())
    }

    #[test]
    fn a_curve_ending_tangent_on_a_rim_is_certified() {
        let (c, rc) = rim();
        let p = parabola(1.0);
        let t = certify((&c, rc), (&p, [0.0, 1.0])).expect("certified");
        assert!(t.at.length() < 1e-12, "{:?}", t.at);
        assert_eq!(t.tb, 0.0);
        assert!((t.ta + FRAC_PI_2).abs() < 1e-12, "{}", t.ta);
        let band = (2.0 * TOL / 0.5).sqrt();
        // The certified band holds the true one (`μ ≤ 0.5`).
        assert!(t.band >= band && t.band < 2.0 * band, "{} {band}", t.band);
        assert!(t.na[0] <= t.ta && t.ta <= t.na[1], "{:?}", t.na);
        assert!(t.nb[0] <= t.tb && t.tb <= t.nb[1], "{:?}", t.nb);
        // Each neighbourhood reaches past the band, in the image.
        assert!(c.point(t.na[1]).distance(c.point(t.na[0])) > band);
        assert!(p.point(t.nb[1]).distance(p.point(t.nb[0])) > band);
    }

    #[test]
    fn swapped_it_is_certified_too() {
        let (c, rc) = rim();
        let p = parabola(1.0);
        let t = certify((&p, [0.0, 1.0]), (&c, rc)).expect("certified");
        assert!(t.at.length() < 1e-12);
        assert_eq!(t.ta, 0.0);
        assert!((t.tb + FRAC_PI_2).abs() < 1e-12);
    }

    #[test]
    fn a_reversed_range_is_certified_too() {
        let (c, rc) = rim();
        let p = parabola(1.0);
        let t = certify((&c, [rc[1], rc[0]]), (&p, [1.0, 0.0])).expect("certified");
        assert_eq!(t.tb, 0.0);
        assert!((t.ta + FRAC_PI_2).abs() < 1e-12);
    }

    #[test]
    fn equal_curvatures_are_not_certified() {
        let (c, rc) = rim();
        assert!(certify((&c, rc), (&parabola(2.0), [0.0, 1.0])).is_none());
    }

    #[test]
    fn a_crossing_end_is_not_certified() {
        let (c, rc) = rim();
        let d = Vector2::new(1.0, 0.5);
        let l = Curve2::Line2(Line2::new(Point2::new(0.0, 0.0), d / d.length()).unwrap());
        assert!(certify((&c, rc), (&l, [0.0, d.length()])).is_none());
    }

    #[test]
    fn an_end_within_the_tolerance_of_the_rim_is_certified() {
        let (c, rc) = rim();
        let p = parabola_by(1.0, Vector2::new(0.0, 5e-9));
        let t = certify((&c, rc), (&p, [0.0, 1.0])).expect("certified");
        assert_eq!(t.tb, 0.0);
    }

    #[test]
    fn an_end_off_the_rim_is_not_certified() {
        let (c, rc) = rim();
        let p = parabola_by(1.0, Vector2::new(0.0, 1e-6));
        assert!(certify((&c, rc), (&p, [0.0, 1.0])).is_none());
    }

    #[test]
    fn an_end_to_end_tangency_is_left_alone() {
        let c = circle();
        let p = parabola(1.0);
        assert!(certify((&c, [-FRAC_PI_2, -FRAC_PI_2 + 0.5]), (&p, [0.0, 1.0])).is_none());
    }
}
