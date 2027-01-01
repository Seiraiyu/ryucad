//! Moving the seam of a closed branch.
//!
//! A traced intersection that closes up (a pipe cut all round, the
//! spine of a small fillet round a pipe's end, an edge round a spline
//! bore that healing tightens) is fitted as a clamped spline that starts
//! and ends at the same point, somewhere the tracer chose. A blend that
//! needs a stretch across that point, or a closed edge that must start at
//! its vertex, gets it by moving the start: the spline is cut there and
//! its two pieces joined the other way round, the second's parameters a
//! period on. Its pcurves move with it, the second piece shifted by
//! however far the pcurve winds in the surface's parameters over the
//! period (round a pipe, a turn in its angle).

use crate::geom::{Curve, Curve2, KnotVector, NurbsCurve, NurbsCurve2, Point2, Point3, Vector2};
use crate::intersect::Branch;
use crate::tol::LINEAR_RESOLUTION;
use std::sync::Arc;

/// The flat knots and weights of two clamped splines of one degree joined
/// end to start, the second's parameters moved by `shift`: the joint
/// keeps the first's last control point, the second's weights scaled to
/// match it.
fn join(
    degree: usize,
    (ka, wa): (&KnotVector, &[f64]),
    (kb, wb): (&KnotVector, &[f64]),
    shift: f64,
) -> (Vec<f64>, Vec<f64>) {
    let p = degree;
    let (fa, fb) = (ka.flat(), kb.flat());
    let end = fa[fa.len() - 1];
    let mut flat: Vec<f64> = fa[..fa.len() - (p + 1)].to_vec();
    flat.extend(std::iter::repeat_n(end, p));
    flat.extend(fb[p + 1..].iter().map(|k| k + shift));
    let scale = wa[wa.len() - 1] / wb[0];
    let mut weights = wa.to_vec();
    weights.extend(wb[1..].iter().map(|w| w * scale));
    (flat, weights)
}

/// The closed clamped curve over `[t0, t1]`, its ends within resolution,
/// over `[s, s + t1 - t0]` instead.
fn reseam3(c: &NurbsCurve, s: f64) -> Option<NurbsCurve> {
    let [t0, t1] = c.domain();
    let (left, right) = c.split(s).ok()?;
    let (flat, weights) = join(
        c.degree(),
        (right.knots(), right.weights()),
        (left.knots(), left.weights()),
        t1 - t0,
    );
    let mut points: Vec<Point3> = right.control_points().collect();
    points.extend(left.control_points().skip(1));
    let knots = KnotVector::clamped_flat(c.degree(), &flat);
    NurbsCurve::new(knots, points, Some(weights)).ok()
}

/// The clamped plane curve over `[t0, t1]` over `[s, s + t1 - t0]`
/// instead, the piece moved on shifted by `wind`, how far its end is
/// from its start.
fn reseam2(c: &NurbsCurve2, s: f64, wind: Vector2) -> Option<NurbsCurve2> {
    let [t0, t1] = c.domain();
    let (left, right) = c.split(s).ok()?;
    let (flat, weights) = join(
        c.degree(),
        (right.knots(), right.weights()),
        (left.knots(), left.weights()),
        t1 - t0,
    );
    let mut points: Vec<Point2> = right.control_points().collect();
    points.extend(left.control_points().skip(1).map(|p| p + wind));
    let knots = KnotVector::clamped_flat(c.degree(), &flat);
    NurbsCurve2::new(knots, points, Some(weights)).ok()
}

/// `b` with its start moved to the parameter `s` inside its range, when
/// it is a closed clamped spline (its ends within its tolerance) with
/// spline pcurves, or pcurves on a line; otherwise unchanged.
pub(crate) fn reseamed(mut b: Branch, s: f64) -> Branch {
    let [r0, r1] = b.range;
    let tol = b.tolerance.max(LINEAR_RESOLUTION);
    let Curve::Nurbs(n) = &b.curve else {
        return b;
    };
    let edge = (r1 - r0) * 1e-6;
    if n.period().is_some()
        || n.domain() != [r0, r1]
        || n.point(r0).distance(n.point(r1)) > tol
        || !(r0 + edge < s && s < r1 - edge)
    {
        return b;
    }
    let Some(curve) = reseam3(n, s) else {
        return b;
    };
    let mut pcurves = b.pcurves.clone();
    for (pc, m) in &mut pcurves {
        match pc {
            Curve2::Line2(_) => {}
            Curve2::Nurbs2(c) => {
                let [a, z] = [r0, r1].map(|t| m[0] + m[1] * t);
                let wind = c.point(z.max(a)) - c.point(z.min(a));
                if m[1] <= 0.0 || c.domain() != [a, z] {
                    return b;
                }
                let Some(moved) = reseam2(c, m[0] + m[1] * s, wind) else {
                    return b;
                };
                *pc = Curve2::Nurbs2(Arc::new(moved));
            }
            _ => return b,
        }
    }
    b.curve = Curve::Nurbs(Arc::new(curve));
    b.pcurves = pcurves;
    b.range = [s, s + (r1 - r0)];
    b
}

/// [`reseamed`] for a caller free to start the branch anywhere about `s`
/// (a blend's spine, whose start only has to be far from the edge's
/// middle): where `s` lies closer than `least`, along the curve, to a
/// knot the spline already has, the start is that knot, the nearest. So
/// the branch gains no span shorter than `least` (ryukei 38.B, #1952):
/// such a sliver divides its points' rounding by its length cubed, and a
/// pipe about it can't be certified or meshes in millions of triangles.
/// `least` doesn't depend on where the branch is
/// ([`crate::geom::pipe::least_span`]), so placed copies choose alike.
///
/// A caller whose start must be a vertex uses [`reseamed`].
pub(crate) fn reseamed_clear(b: Branch, s: f64, least: f64) -> Branch {
    let mut at = s;
    if let Curve::Nurbs(n) = &b.curve
        && n.period().is_none()
        && let Some(&knot) = n
            .knots()
            .knots()
            .iter()
            .min_by(|x, y| (*x - s).abs().total_cmp(&(*y - s).abs()))
        && (knot - s).abs() * n.eval(s).d1.length() < least
    {
        at = knot;
    }
    reseamed(b, at)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::{Circle, Frame};

    /// A unit circle fitted as a clamped spline, with two pcurves on it:
    /// itself flattened, by its own parameter and by one twice as fast.
    fn fitted() -> Branch {
        let circle = Curve::Circle(Circle::new(Frame::WORLD, 1.0).unwrap());
        let n = circle
            .to_nurbs([0.0, core::f64::consts::TAU])
            .unwrap()
            .0
            .to_clamped();
        let flat = |k: f64| {
            let flat: Vec<f64> = n.knots().flat().iter().map(|t| 0.7 + k * t).collect();
            let pts = n.control_points().map(|p| Point2::new(p.x, p.y)).collect();
            let knots = KnotVector::clamped_flat(n.degree(), &flat);
            Curve2::Nurbs2(Arc::new(
                NurbsCurve2::new(knots, pts, Some(n.weights().to_vec())).unwrap(),
            ))
        };
        Branch {
            range: n.domain(),
            pcurves: [(flat(1.0), [0.7, 1.0]), (flat(1.9), [0.7, 1.9])],
            curve: Curve::Nurbs(Arc::new(n)),
            tolerance: 1e-12,
            tangent: false,
            unsampled: false,
            regained: false,
        }
    }

    fn spline(b: &Branch) -> &NurbsCurve {
        let Curve::Nurbs(n) = &b.curve else {
            unreachable!()
        };
        n
    }

    /// The same curve as before over a period, its pcurves with it.
    fn same_curve(moved: &Branch, b: &Branch) {
        let [r0, r1] = b.range;
        for i in 0..=40 {
            let t = moved.range[0] + (r1 - r0) * f64::from(i) / 40.0;
            let back = if t > r1 { t - (r1 - r0) } else { t };
            let p = moved.curve.point(t);
            assert!(p.distance(b.curve.point(back)) < 1e-12, "{t}");
            for (pc, m) in &moved.pcurves {
                let q = pc.point(m[0] + m[1] * t);
                assert!(p.distance(Point3::new(q.x, q.y, 0.0)) < 1e-12, "{t}");
            }
        }
    }

    #[test]
    fn a_free_seam_starts_at_the_knot_it_would_crowd() {
        let b = fitted();
        let ks = spline(&b).knots().knots().to_vec();
        let (knot, least) = (ks[ks.len() / 2], 1e-4);
        let speed = b.curve.eval(knot).d1.length();
        for off in [0.5, -0.5, 1e-9, 0.0] {
            let m = reseamed_clear(b.clone(), knot + off * least / speed, least);
            assert_eq!(m.range[0], knot, "{off}");
            assert_eq!(spline(&m).knots().knots().len(), ks.len(), "{off}");
            same_curve(&m, &b);
        }
    }

    #[test]
    fn a_free_seam_clear_of_knots_stays() {
        let b = fitted();
        let ks = spline(&b).knots().knots().to_vec();
        let s = 0.5 * (ks[1] + ks[2]);
        let (m, plain) = (reseamed_clear(b.clone(), s, 1e-4), reseamed(b.clone(), s));
        assert_eq!(m.range, plain.range);
        assert_eq!(m.curve, plain.curve);
        assert_eq!(m.pcurves, plain.pcurves);
        same_curve(&m, &b);
        // Beside the start it already has, it stays where it is.
        let m = reseamed_clear(b.clone(), b.range[0] + 1e-5, 1e-4);
        assert_eq!((m.range, m.curve), (b.range, b.curve));
    }

    #[test]
    fn a_circle_fitted_as_a_spline_starts_where_it_is_told() {
        let circle = Curve::Circle(Circle::new(Frame::WORLD, 1.0).unwrap());
        let n = circle
            .to_nurbs([0.0, core::f64::consts::TAU])
            .unwrap()
            .0
            .to_clamped();
        let [t0, t1] = n.domain();
        let s = t0 + 0.3 * (t1 - t0);
        let moved = reseam3(&n, s).unwrap();
        assert_eq!(moved.domain(), [s, s + (t1 - t0)]);
        for i in 0..=20 {
            let t = s + (t1 - t0) * f64::from(i) / 20.0;
            let back = if t > t1 { t - (t1 - t0) } else { t };
            assert!(moved.point(t).distance(n.point(back)) < 1e-12, "{t}");
        }
    }
}
