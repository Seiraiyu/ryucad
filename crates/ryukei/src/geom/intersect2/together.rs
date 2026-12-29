//! Images that run along each other, met by rule before the subdivision
//! (#2284).
//!
//! Seen along a cylinder's axis, every curve on the cylinder lies on its
//! rim's circle: a crossing hole's edges, and each other's images. The
//! subdivision can certify nothing where two curves run together, so it
//! spends its whole budget on every halving of such a pair. Here both
//! curves are certified to run round one circle, each cut into runs that
//! go one way, with bounds on how far inside and outside it they lie. Where those bounds put the two
//! within the tolerance of each other at every angle, they run together
//! just where their arcs overlap. Two
//! splines that are one curve but for rounding (mirror images in a plane
//! holding the view) are certified by a bound on their distance from
//! their control points and weights.

use super::{Conic, Meet2, OVERLAP, SLACK_2D, half_turn};
use crate::geom::bernstein::Bernstein;
use crate::geom::chain2::{Chain2, Piece2};
use crate::geom::{Curve2, Vector2};
use crate::interval::Interval;
use crate::math;
use crate::tol::LINEAR_RESOLUTION;
use core::f64::consts::{PI, TAU};

/// How far, in all, a run may go back along its circle and still count
/// as going one way: at a fold of an image (where the curve's tangent
/// passes along the view) its speed vanishes, and the cut there is known
/// only to rounding.
const BACK: f64 = LINEAR_RESOLUTION / 16.0;

/// The pair's meetings where both run along one circle, or are one
/// spline. `None` leaves the pair to the subdivision.
pub(super) fn run_together(
    a: (&Curve2, [f64; 2]),
    b: (&Curve2, [f64; 2]),
    tol: f64,
) -> Option<Vec<Meet2>> {
    use Curve2::Nurbs2;
    if a.1[0] == a.1[1] || b.1[0] == b.1[1] {
        return None;
    }
    if matches!((a.0, b.0), (Nurbs2(_), Nurbs2(_)))
        && let Some(found) = one_spline(a, b, tol)
    {
        return Some(found);
    }
    let circle = match (Circle::of(a.0, tol), Circle::of(b.0, tol)) {
        (Some(c), _) | (_, Some(c)) => c,
        (None, None) => match (a.0, b.0) {
            (Nurbs2(_), Nurbs2(_)) => Circle::through(a)?,
            _ => return None,
        },
    };
    // Cheap misses first: the certificate reads every piece.
    if !circle.near(a, tol) || !circle.near(b, tol) {
        return None;
    }
    let (xs, ys) = (circle.runs(a, tol)?, circle.runs(b, tol)?);
    let mut out = Vec::new();
    for x in &xs {
        for y in &ys {
            // At one angle, the two are no farther apart than this.
            let gap = (x.off[1] - y.off[0]).max(y.off[1] - x.off[0]);
            if gap > tol {
                return None;
            }
            out.extend(circle.meets(x, y, tol)?);
        }
    }
    Some(out)
}

/// Two splines that agree piece by piece, either way round, within a
/// bound at every local parameter ([`agree`]) under `tol`: an overlap all
/// along.
fn one_spline(a: (&Curve2, [f64; 2]), b: (&Curve2, [f64; 2]), tol: f64) -> Option<Vec<Meet2>> {
    let ca = Chain2::new(a.0, a.1[0], a.1[1]);
    if (ca.hi - ca.lo).length() <= OVERLAP * tol {
        return None;
    }
    [b.1, [b.1[1], b.1[0]]].into_iter().find_map(|rb| {
        let cb = Chain2::new(b.0, rb[0], rb[1]);
        let same = ca.pieces.len() == cb.pieces.len()
            && (ca.pieces.iter().zip(&cb.pieces))
                .all(|(p, q)| agree(p, q).is_some_and(|d| d + 4.0 * SLACK_2D <= tol));
        same.then(|| vec![Meet2::Overlap { ta: a.1, tb: rb }])
    })
}

/// How far apart two pieces of one degree can be at one local parameter:
/// `D + 2 ω R / (1 − ω)`, where `D` is the most two control points of one
/// index lie apart, `ω < 1` the most two weights of one index differ
/// relative to the first piece's, and `R` the most a control point of the
/// second lies from its first one.
///
/// Proof. With weights `w` and `v`, let `λᵢ = Bᵢ wᵢ / Σ B w` and
/// `μᵢ = Bᵢ vᵢ / Σ B v`, each summing to one. Then `Σ λᵢ pᵢ − Σ μᵢ qᵢ =
/// Σ λᵢ (pᵢ − qᵢ) + Σ (λᵢ − μᵢ)(qᵢ − q₀)`. The first sum is at most `D`.
/// As `|vᵢ − wᵢ| ≤ ω wᵢ`, `Σ |λᵢ − μᵢ| ≤ 2 ω / (1 − ω)`, so the second is
/// at most `2 ω R / (1 − ω)`.
///
/// `None` for pieces of two degrees, a weight that isn't positive, or
/// `ω ≥ 1`. Rounding here is far under the slack the caller adds.
fn agree(p: &Piece2, q: &Piece2) -> Option<f64> {
    if p.pts.len() != q.pts.len() {
        return None;
    }
    let (mut d, mut omega, mut r): (f64, f64, f64) = (0.0, 0.0, 0.0);
    for (h, k) in p.pts.iter().zip(&q.pts) {
        if !(h.w > 0.0 && k.w > 0.0) {
            return None;
        }
        d = d.max((h.p - k.p).length());
        omega = omega.max((h.w - k.w).abs() / h.w);
        r = r.max((k.p - q.pts[0].p).length());
    }
    (omega < 1.0).then(|| d + 2.0 * omega * r / (1.0 - omega))
}

/// A circle both images run along.
struct Circle {
    c: Vector2,
    r: f64,
}

/// A run of a curve round a circle: joints `(parameter, angle)` with the
/// angle lifted, going one way.
struct Arc<'a> {
    curve: &'a Curve2,
    at: Vec<[f64; 2]>,
    /// The least and the most its points' distances from the centre
    /// exceed the radius, rounding included.
    off: [f64; 2],
}

impl Arc<'_> {
    fn ends(&self) -> [f64; 2] {
        let (x, y) = (self.at[0][1], self.at[self.at.len() - 1][1]);
        [x.min(y), x.max(y)]
    }
}

impl Circle {
    /// A circle, or an ellipse whose axes differ by less than `tol` (two
    /// equal cylinders crossing at right angles meet in ellipses that
    /// are circles seen along either axis, but for rounding).
    fn of(c: &Curve2, tol: f64) -> Option<Self> {
        let k = Conic::of(c)?;
        ((k.ax - k.ay).abs() < tol).then_some(Self {
            c: k.c,
            r: if k.ax == k.ay {
                k.ax
            } else {
                (k.ax + k.ay) / 2.0
            },
        })
    }

    /// Through a stretch's ends and middle: only a candidate, which
    /// [`Circle::arc`] certifies.
    fn through((c, [t0, t1]): (&Curve2, [f64; 2])) -> Option<Self> {
        let [p, q, s] = [t0, (t0 + t1) / 2.0, t1].map(|t| c.point(t).to_vector());
        let (u, v) = (q - p, s - p);
        let d = 2.0 * u.cross(v);
        if d.abs() <= 1e-9 * u.length() * v.length() {
            return None;
        }
        let (uu, vv) = (u.dot(u), v.dot(v));
        let o = Vector2::new(v.y * uu - u.y * vv, u.x * vv - v.x * uu) / d;
        Some(Self {
            c: p + o,
            r: o.length(),
        })
    }

    /// Whether a stretch's ends and middle lie within `tol` of it.
    fn near(&self, (c, [t0, t1]): (&Curve2, [f64; 2]), tol: f64) -> bool {
        [t0, (t0 + t1) / 2.0, t1]
            .into_iter()
            .all(|t| ((c.point(t).to_vector() - self.c).length() - self.r).abs() <= tol)
    }

    fn angle(&self, p: Vector2) -> f64 {
        math::atan2(p.y - self.c.y, p.x - self.c.x)
    }

    /// The point's angle, the turn nearest `near`.
    fn angle_near(&self, p: Vector2, near: f64) -> f64 {
        let d = (self.angle(p) - near).rem_euclid(TAU);
        near + if d > PI { d - TAU } else { d }
    }

    /// `curve`'s stretch as runs round this circle, each going one way,
    /// or `None` where it isn't within `tol` of it all along. A spline
    /// turns back where its image folds in a hairpin too thin for
    /// [`crate::project`] to cut as a fold.
    fn runs<'a>(
        &self,
        (curve, [t0, t1]): (&'a Curve2, [f64; 2]),
        tol: f64,
    ) -> Option<Vec<Arc<'a>>> {
        let first = self.angle(curve.point(t0).to_vector());
        if let Some(k) = Conic::of(curve) {
            // Its points lie between its axes' lengths from its centre,
            // and its parameter is its angle, one way or the other.
            let far = (k.c - self.c).length() + k.slack(k.c);
            let off = [k.small() - self.r - far, k.big() - self.r + far];
            let way = if k.x.cross(k.y) > 0.0 { 1.0 } else { -1.0 };
            return (off[0] >= -tol && off[1] <= tol).then(|| {
                vec![Arc {
                    curve,
                    at: vec![[t0, first], [t1, first + way * (t1 - t0)]],
                    off,
                }]
            });
        }
        let k = Conic {
            c: self.c,
            x: Vector2::new(1.0, 0.0),
            y: Vector2::new(0.0, 1.0),
            ax: self.r,
            ay: self.r,
        };
        let start = |at: [f64; 2]| Arc {
            curve,
            at: vec![at],
            off: [f64::INFINITY, f64::NEG_INFINITY],
        };
        let mut done = Vec::new();
        let mut run = start([t0, first]);
        // The most the run's angle goes up, and down, in all.
        let (mut up, mut down): (f64, f64) = (0.0, 0.0);
        let one_way = |up: f64, down: f64| up.min(down) * self.r <= BACK;
        for whole in &Chain2::new(curve, t0, t1).pieces {
            for p in &Round::new(whole, self).one_way_parts(whole) {
                let round = Round::new(p, self);
                let slack = k.slack(p.pts[0].p);
                let [lo, hi] = round.off()?;
                let (lo, hi) = (lo - slack, hi + slack);
                // (Or NaN.)
                if !(lo >= -tol && hi <= tol) {
                    return None;
                }
                let [u, d] = round.turns()?;
                if !one_way(u, d) {
                    return None;
                }
                let last = run.at[run.at.len() - 1];
                if !one_way(up + u, down + d) {
                    done.push(core::mem::replace(&mut run, start(last)));
                    (up, down) = (0.0, 0.0);
                }
                (up, down) = (up + u, down + d);
                run.off = [run.off[0].min(lo), run.off[1].max(hi)];
                run.at.push([p.range[1], last[1] + half_turn(p, &k)?]);
            }
        }
        done.push(run);
        Some(done)
    }

    /// The parameter where `arc` passes the angle `a` (within its ends):
    /// a joint's own, or found by bisection between two.
    fn param(&self, arc: &Arc, a: f64) -> f64 {
        for j in &arc.at {
            if j[1] == a {
                return j[0];
            }
        }
        let between = |w: &&[[f64; 2]]| (w[0][1] - a) * (w[1][1] - a) < 0.0;
        let Some(w) = arc.at.windows(2).find(between) else {
            // Past an end by rounding.
            let (s, e) = (arc.at[0], arc.at[arc.at.len() - 1]);
            return if (s[1] - a).abs() <= (e[1] - a).abs() {
                s[0]
            } else {
                e[0]
            };
        };
        let ([mut lo, a0], [mut hi, a1]) = (w[0], w[1]);
        if Conic::of(arc.curve).is_some() {
            return lo + (hi - lo) * ((a - a0) / (a1 - a0));
        }
        // The piece turns less than half a turn, so its angles lift to
        // the turn nearest its middle one.
        let rising = a1 > a0;
        for _ in 0..60 {
            let mid = (lo + hi) / 2.0;
            let at = self.angle_near(arc.curve.point(mid).to_vector(), (a0 + a1) / 2.0);
            if (at < a) == rising {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        (lo + hi) / 2.0
    }

    /// Where two arcs' angles overlap: an overlap past the touch's length,
    /// a touch under it, nothing where they are certified past `tol`
    /// apart. `None` between the two.
    fn meets(&self, x: &Arc, y: &Arc, tol: f64) -> Option<Vec<Meet2>> {
        let ([x0, x1], [y0, y1]) = (x.ends(), y.ends());
        let mut out = Vec::new();
        // Both within `tol` of the circle: past `4 tol` along it, apart.
        let apart = 4.0 * tol / self.r;
        let from = ((x0 - y1 - apart) / TAU).ceil() as i64;
        let to = ((x1 - y0 + apart) / TAU).floor() as i64;
        for k in from..=to {
            let turn = k as f64 * TAU;
            let (lo, hi) = (x0.max(y0 + turn), x1.min(y1 + turn));
            if (hi - lo) * self.r > OVERLAP * tol {
                let (px, py) = (
                    [lo, hi].map(|a| self.param(x, a)),
                    [lo, hi].map(|a| self.param(y, a - turn)),
                );
                out.push(Meet2::Overlap { ta: px, tb: py });
            } else {
                let a = (lo + hi) / 2.0;
                let ta = self.param(x, a.clamp(x0, x1));
                let tb = self.param(y, (a - turn).clamp(y0, y1));
                let at = x.curve.point(ta).to_vector();
                if (at - y.curve.point(tb).to_vector()).length() > tol {
                    return None;
                }
                out.push(Meet2::Point { ta, tb, at });
            }
        }
        Some(out)
    }
}

/// How many equal parts of a piece are bounded each on its own: over a
/// whole piece the control points' bound is several times the distance
/// (an arc's cubic piece lies within 5e-9 m of it, bounded past 1e-8).
const PARTS: u32 = 8;

/// A spline's piece about a circle: `X` and `Y` from its centre and the
/// weight `W`, all times the weight, and the circle's radius.
struct Round {
    x: Bernstein,
    y: Bernstein,
    w: Bernstein,
    r: Interval,
}

impl Round {
    fn new(p: &Piece2, circle: &Circle) -> Self {
        let i = Interval::point;
        let of = |f: &dyn Fn(Vector2) -> Interval| {
            Bernstein::new(p.pts.iter().map(|h| f(h.p) * i(h.w)).collect())
        };
        Self {
            x: of(&|v| i(v.x) - i(circle.c.x)),
            y: of(&|v| i(v.y) - i(circle.c.y)),
            w: of(&|_| i(1.0)),
            r: i(circle.r),
        }
    }

    /// The hull of `num / W²` over the piece, part by part.
    fn over(&self, num: &Bernstein) -> Option<Interval> {
        let mut out: Option<Interval> = None;
        for k in 0..PARTS {
            let (s0, s1) = (
                f64::from(k) / f64::from(PARTS),
                f64::from(k + 1) / f64::from(PARTS),
            );
            let w = self.w.part(s0, s1).range();
            if w.lo() <= 0.0 {
                return None;
            }
            let q = num.part(s0, s1).range().checked_div(w.square())?;
            out = Some(out.map_or(q, |o| o.hull(q)));
        }
        out
    }

    /// Bounds on the points' distances from the centre less the radius:
    /// with `e = (X² + Y²) / (W r)² − 1`, the distance is `r √(1 + e)`,
    /// and `1 + e/2 − e²/2 ≤ √(1 + e) ≤ 1 + e/2` for `e ≥ −1`.
    fn off(&self) -> Option<[f64; 2]> {
        let r2 = self.r.square();
        let num = (self.x.mul(&self.x))
            .add(&self.y.mul(&self.y))
            .sub(&self.w.mul(&self.w).scale(r2));
        let e = self.over(&num)?.checked_div(r2)?;
        let half = Interval::point(0.5) * self.r;
        Some([(half * (e - e.square())).lo(), (half * e).hi()])
    }

    /// `X Y' − Y X'` (the weights cancel): positive where the angle about
    /// the centre rises.
    fn turning(&self) -> Bernstein {
        let (x, y) = (&self.x, &self.y);
        x.mul(&y.deriv()).sub(&y.mul(&x.deriv()))
    }

    /// `p`, the piece this is of, cut where its angle turns back. Where
    /// it is cut proves nothing: [`Round::turns`] judges each part.
    fn one_way_parts(&self, p: &Piece2) -> Vec<Piece2> {
        let turning = self.turning();
        let c = turning.coefficients();
        if c.iter().all(|x| x.lo() >= 0.0) || c.iter().all(|x| x.hi() <= 0.0) {
            return vec![p.clone()];
        }
        let mut out = Vec::new();
        let (mut rest, mut from) = (p.clone(), 0.0);
        for root in turning.roots(1e-12) {
            let [lo, hi] = root.range();
            let s = (lo + hi) / 2.0;
            // (Not at an end, nor twice at one place.)
            if s - from <= 1e-9 || 1.0 - s <= 1e-9 {
                continue;
            }
            let [head, tail] = rest.split((s - from) / (1.0 - from));
            out.push(head);
            (rest, from) = (tail, s);
        }
        out.push(rest);
        out
    }

    /// The most the angle about the centre runs up over the piece, and
    /// down: its rate is [`Round::turning`] over `X² + Y²`, and the
    /// piece's parameter runs over one.
    fn turns(&self) -> Option<[f64; 2]> {
        let turning = self.turning();
        let [lo, _] = self.off()?;
        let near = (self.r + Interval::point(lo)).square();
        // (A piece reaching the centre has no bound.)
        if self.r.lo() + lo <= 0.0 {
            return None;
        }
        let rate = self.over(&turning)?.checked_div(near)?;
        Some([rate.hi().max(0.0), (-rate.lo()).max(0.0)])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::{Circle2, Ellipse2, Frame2, KnotVector, NurbsCurve2, Point2};
    use std::sync::Arc as Shared;

    const TOL: f64 = 1e-8;
    const R: f64 = 0.002;

    fn frame(turn: f64) -> Frame2 {
        let (s, c) = math::sin_cos(turn);
        Frame2::new(Point2::new(0.01, 0.02), Vector2::new(c, s), true).unwrap()
    }

    fn circle(r: f64) -> Curve2 {
        Curve2::Circle2(Circle2::new(frame(0.0), r).unwrap())
    }

    /// A cubic spline (parameter 0 to 1, `n` equal spans) through the
    /// points at the angles `angle(t)`, `out` off the circle, each span
    /// a Hermite piece along the circle.
    fn spline(n: usize, out: f64, angle: impl Fn(f64) -> f64, rate: impl Fn(f64) -> f64) -> Curve2 {
        let at = |t: f64| {
            let (s, c) = math::sin_cos(angle(t));
            let r = R + out;
            (
                Point2::new(0.01 + r * c, 0.02 + r * s),
                Vector2::new(-r * s, r * c) * rate(t),
            )
        };
        let h = 1.0 / n as f64;
        let mut pts = vec![at(0.0).0];
        let mut knots = vec![0.0];
        let mut mults = vec![4];
        for i in 0..n {
            let (t0, t1) = (i as f64 * h, (i + 1) as f64 * h);
            let ((p, d), (q, e)) = (at(t0), at(t1));
            pts.extend([p + d * (h / 3.0), q - e * (h / 3.0), q]);
            knots.push(t1);
            mults.push(if i + 1 == n { 4 } else { 3 });
        }
        let kv = KnotVector::clamped(3, &knots, &mults).unwrap();
        Curve2::Nurbs2(Shared::new(NurbsCurve2::new(kv, pts, None).unwrap()))
    }

    fn steady(n: usize, out: f64, a: f64, b: f64) -> Curve2 {
        spline(n, out, |t| a + (b - a) * t, |_| b - a)
    }

    fn met(a: (&Curve2, [f64; 2]), b: (&Curve2, [f64; 2])) -> Option<Vec<Meet2>> {
        let found = run_together(a, b, TOL)?;
        // What is claimed holds: the ends of every overlap, and its
        // middle, lie on both curves.
        for m in &found {
            let pairs = match *m {
                Meet2::Point { ta, tb, .. } => vec![(ta, tb)],
                Meet2::Overlap { ta, tb } => vec![(ta[0], tb[0]), (ta[1], tb[1])],
            };
            for (s, t) in pairs {
                let d = a.0.point(s).distance(b.0.point(t));
                assert!(d <= TOL, "{m:?}: {d}");
            }
        }
        Some(found)
    }

    #[test]
    fn a_circle_and_a_nearly_round_ellipse_overlap_over_the_arc() {
        let e = Curve2::Ellipse2(Ellipse2::new(frame(0.7), R + 2e-10, R).unwrap());
        let found = met((&circle(R), [0.0, TAU]), (&e, [0.5, 2.0])).unwrap();
        let [Meet2::Overlap { ta, tb }] = found[..] else {
            panic!("{found:?}");
        };
        assert!(
            (ta[0] - 1.2).abs() < 1e-6 && (ta[1] - 2.7).abs() < 1e-6,
            "{ta:?}"
        );
        assert!(
            (tb[0] - 0.5).abs() < 1e-6 && (tb[1] - 2.0).abs() < 1e-6,
            "{tb:?}"
        );
        // One rounder than the tolerance only: not a circle.
        let e = Curve2::Ellipse2(Ellipse2::new(frame(0.7), R + 3e-8, R).unwrap());
        assert_eq!(
            run_together((&circle(R), [0.0, TAU]), (&e, [0.5, 2.0]), TOL),
            None
        );
    }

    #[test]
    fn splines_along_one_circle_meet_where_their_arcs_do() {
        // Neither is on a circle the pair knows: one is found.
        let (a, b) = (steady(12, -4e-9, 0.2, 1.4), steady(9, -1e-9, 2.0, 1.0));
        let found = met((&a, [0.0, 1.0]), (&b, [0.0, 1.0])).unwrap();
        let [Meet2::Overlap { ta, tb }] = found[..] else {
            panic!("{found:?}");
        };
        // Angles 1.0 to 1.4, `b` running down them.
        assert!((ta[0] - 0.8 / 1.2).abs() < 1e-5 && ta[1] == 1.0, "{ta:?}");
        assert!(tb[0] == 1.0 && (tb[1] - 0.6).abs() < 1e-5, "{tb:?}");
        // Apart along the circle: certified to meet nowhere.
        let c = steady(9, 0.0, 1.5, 2.0);
        assert_eq!(met((&a, [0.0, 1.0]), (&c, [0.0, 1.0])), Some(vec![]));
        // End to end: a touch.
        let c = steady(9, 0.0, 1.4, 2.0);
        let found = met((&a, [0.0, 1.0]), (&c, [0.0, 1.0])).unwrap();
        assert!(matches!(found[..], [Meet2::Point { .. }]), "{found:?}");
    }

    #[test]
    fn a_spline_off_the_circle_is_left_to_the_subdivision() {
        let c = circle(R);
        let on = steady(12, 9e-9, 0.2, 1.4);
        assert!(met((&c, [0.0, TAU]), (&on, [0.0, 1.0])).is_some());
        let off = steady(12, 1.1e-8, 0.2, 1.4);
        assert_eq!(
            run_together((&c, [0.0, TAU]), (&off, [0.0, 1.0]), TOL),
            None
        );
        // Either side of it, each within the tolerance and the two not.
        let (x, y) = (steady(12, 6e-9, 0.2, 1.4), steady(9, -6e-9, 0.3, 1.5));
        assert_eq!(run_together((&x, [0.0, 1.0]), (&y, [0.0, 1.0]), TOL), None);
    }

    #[test]
    fn a_spline_turning_back_is_met_run_by_run() {
        // Up from 0.2 to 1.2 and back, at rest where it turns.
        let up = |t: f64| 0.2 + 4.0 * t * (1.0 - t);
        let s = spline(40, 0.0, up, |t| 4.0 - 8.0 * t);
        let found = met((&circle(R), [0.0, TAU]), (&s, [0.0, 1.0])).unwrap();
        let runs: Vec<[f64; 2]> = found
            .iter()
            .filter_map(|m| match m {
                Meet2::Overlap { tb, .. } => Some(*tb),
                Meet2::Point { .. } => None,
            })
            .collect();
        assert_eq!(runs.len(), 2, "{found:?}");
        assert!(
            runs.iter().flatten().any(|t| (t - 0.5).abs() < 1e-3),
            "{runs:?}"
        );
    }

    #[test]
    fn one_arc_across_the_circles_start_is_two_overlaps() {
        let s = steady(9, 0.0, -0.3, 0.4);
        let found = met((&circle(R), [0.0, TAU]), (&s, [0.0, 1.0])).unwrap();
        let long = found.iter().filter(|m| matches!(m, Meet2::Overlap { .. }));
        assert_eq!(long.count(), 2, "{found:?}");
    }

    /// The bound [`agree`] proves holds at sampled parameters, and one
    /// spline's copy overlaps it either way round.
    #[test]
    fn two_pieces_are_no_farther_apart_than_their_bound() {
        let piece = |d: f64, w: f64| {
            let h = |x: f64, y: f64, w: f64| crate::geom::Hom {
                p: Vector2::new(x + d, y - d),
                w,
            };
            Piece2 {
                range: [0.0, 1.0],
                pts: vec![h(0.0, 0.0, 1.0), h(1.0, 2.0, 2.0 + w), h(3.0, 0.0, 1.0 - w)],
            }
        };
        let p = piece(0.0, 0.0);
        for (d, w) in [(0.0, 0.0), (1e-3, 0.0), (0.0, 0.05), (1e-3, -0.05)] {
            let q = piece(d, w);
            let bound = agree(&p, &q).unwrap();
            for i in 1..64 {
                let s = f64::from(i) / 64.0;
                let at = |p: &Piece2| p.split(s)[1].pts[0].p;
                let gap = (at(&p) - at(&q)).length();
                assert!(gap <= bound + 1e-15, "{d} {w} {s}: {gap} {bound}");
            }
        }
        assert_eq!(agree(&p, &piece(0.0, 1.5)), None, "a weight below zero");
        // Not along a circle: a wave.
        let wave = |lift: f64| {
            let kv = KnotVector::clamped(3, &[0.0, 1.0], &[4, 4]).unwrap();
            let pts = [(0.0, 0.0), (1.0, 2.0), (2.0, -2.0), (3.0, 0.0)]
                .map(|(x, y)| Point2::new(x * 1e-3, y * 1e-3 + lift))
                .to_vec();
            Curve2::Nurbs2(Shared::new(NurbsCurve2::new(kv, pts, None).unwrap()))
        };
        let found = met((&wave(0.0), [0.0, 1.0]), (&wave(5e-9), [0.0, 1.0])).unwrap();
        assert_eq!(
            found,
            vec![Meet2::Overlap {
                ta: [0.0, 1.0],
                tb: [0.0, 1.0]
            }]
        );
        assert_eq!(
            run_together((&wave(0.0), [0.0, 1.0]), (&wave(2e-8), [0.0, 1.0]), TOL),
            None
        );
    }
}
