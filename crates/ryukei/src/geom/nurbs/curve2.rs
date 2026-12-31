//! NURBS curves in a surface's parameter plane.

use super::KnotVector;
use super::bezier::{BezierCurve, PieceRef, Pieces};
use super::eval::Spline;
use super::project::nearest;
use crate::Error;
use crate::geom::{Box2, CurveEval2, Point2, Projection, Vector2};
use std::sync::OnceLock;

/// A rational B-spline curve in the parameter plane, the counterpart of
/// [`super::NurbsCurve`]. Control points only need to be finite.
#[derive(Clone, Debug)]
pub struct NurbsCurve2 {
    spline: Spline<Vector2>,
    pieces: OnceLock<Pieces<Vector2>>,
}

impl PartialEq for NurbsCurve2 {
    fn eq(&self, other: &Self) -> bool {
        self.spline == other.spline
    }
}

impl NurbsCurve2 {
    /// Fails with `NonFinite`, or `InvalidNurbs` as for
    /// [`super::NurbsCurve::new`].
    pub fn new(
        knots: KnotVector,
        points: Vec<Point2>,
        weights: Option<Vec<f64>>,
    ) -> Result<Self, Error> {
        if points.iter().any(|p| !(p.x.is_finite() && p.y.is_finite())) {
            return Err(Error::NonFinite);
        }
        let points = points.iter().map(|p| p.to_vector()).collect();
        Ok(Self::from_spline(Spline::new(knots, points, weights)?))
    }

    fn from_spline(spline: Spline<Vector2>) -> Self {
        Self {
            spline,
            pieces: OnceLock::new(),
        }
    }

    /// The curve with every control point moved by `f`, weights and knots
    /// kept, so parameters are unchanged. For maps a NURBS commutes with:
    /// here, reflections of the parameter plane.
    pub(crate) fn mapped(&self, f: impl Fn(Point2) -> Point2) -> Self {
        let mut spline = self.spline.clone();
        for p in spline.points.iter_mut() {
            *p = f(Point2::ORIGIN + *p).to_vector();
        }
        Self::from_spline(spline)
    }

    pub fn knots(&self) -> &KnotVector {
        &self.spline.knots
    }

    pub fn degree(&self) -> usize {
        self.spline.knots.degree()
    }

    pub fn control_points(&self) -> impl ExactSizeIterator<Item = Point2> + '_ {
        self.spline.points.iter().map(|&v| Point2::ORIGIN + v)
    }

    pub fn weights(&self) -> &[f64] {
        &self.spline.weights
    }

    pub fn domain(&self) -> [f64; 2] {
        self.spline.knots.domain()
    }

    pub fn period(&self) -> Option<f64> {
        self.spline.knots.period()
    }

    pub fn point(&self, t: f64) -> Point2 {
        self.eval(t).point
    }

    pub fn eval(&self, t: f64) -> CurveEval2 {
        let [c, d1, d2] = self.spline.eval(t);
        CurveEval2 {
            point: Point2::ORIGIN + c,
            d1,
            d2,
        }
    }

    fn unit_eval(&self, t: f64) -> CurveEval2 {
        let [a, b] = self.domain();
        self.eval(t).scaled(b - a)
    }

    pub fn tangent(&self, t: f64) -> Option<Vector2> {
        self.unit_eval(t).tangent()
    }

    pub fn curvature(&self, t: f64) -> Option<f64> {
        self.unit_eval(t).curvature()
    }

    pub fn to_clamped(&self) -> Self {
        Self::from_spline(self.spline.clamped())
    }

    /// See [`super::NurbsCurve::refine`].
    pub fn refine(&self, knots: &[f64]) -> Result<Self, Error> {
        Ok(Self::from_spline(self.spline.refine(knots)?))
    }

    /// See [`super::NurbsCurve::split`].
    pub fn split(&self, t: f64) -> Result<(Self, Self), Error> {
        let [a, b] = self.spline.split(t)?;
        Ok((Self::from_spline(a), Self::from_spline(b)))
    }

    /// The Bézier pieces over the domain, in parameter order, built on
    /// first use.
    /// The part over `[t0, t1]` as a clamped curve with the same
    /// parameters. On a periodic curve `t0` is first wrapped into the
    /// domain and the part may run on past its end, at most one period, so
    /// the result's domain is `[wrap(t0), wrap(t0) + t1 - t0]`; a start
    /// within a few ulps of the domain's start is taken as it, and a range
    /// a few ulps over a period as one period. Fails with `NonFinite`, or
    /// `InvalidNurbs(KnotOrder)` for a range that is empty, leaves a
    /// clamped domain, or is longer than a period.
    pub fn part(&self, range: [f64; 2]) -> Result<Self, Error> {
        Ok(Self::from_spline(self.spline.part(range)?))
    }

    /// The curve run backwards in clamped form: `t` becomes `a + b - t`
    /// over the clamped domain `[a, b]`.
    pub fn reversed(&self) -> Self {
        Self::from_spline(self.spline.reversed())
    }

    /// The Bézier pieces over the domain, in parameter order, built on
    /// first use.
    pub(crate) fn pieces(&self) -> &Pieces<Vector2> {
        self.pieces.get_or_init(|| self.spline.pieces())
    }

    /// See [`super::NurbsCurve::bounds`].
    pub fn bounds(&self, [t0, t1]: [f64; 2]) -> Box2 {
        let ranges = match self.period() {
            Some(period) if t1 - t0 < period => {
                let a = self.spline.knots.wrap(t0);
                let b = a + (t1 - t0);
                vec![[a, b], [a - period, b - period]]
            }
            Some(_) => vec![self.domain()],
            None => vec![[t0, t1]],
        };
        let boxed = |p: PieceRef<'_, Vector2>| {
            let (lo, hi) = p.hull();
            Box2::new(Point2::ORIGIN + lo, Point2::ORIGIN + hi)
        };
        let pieces = self.pieces();
        let hit = pieces
            .iter()
            .filter(|p| {
                ranges
                    .iter()
                    .any(|&[a, b]| p.range[0] <= b && p.range[1] >= a)
            })
            .map(boxed)
            .reduce(|x, y| x.union(&y));
        hit.unwrap_or_else(|| {
            pieces
                .iter()
                .map(boxed)
                .fold(boxed(pieces.at(0)), |x, y| x.union(&y))
        })
    }

    /// The box of the control hulls of the pieces over `[t0, t1]`, each
    /// cut to it: tighter than [`Self::bounds`], which takes whole pieces,
    /// though cutting rounds (callers grow it).
    pub(crate) fn clipped_bounds(&self, [t0, t1]: [f64; 2]) -> Box2 {
        let ranges = match self.period() {
            Some(period) if t1 - t0 < period => {
                let a = self.spline.knots.wrap(t0);
                let b = a + (t1 - t0);
                vec![[a, b], [a - period, b - period]]
            }
            Some(_) => vec![self.domain()],
            None => vec![[t0, t1]],
        };
        let boxed = |p: &BezierCurve<Vector2>| {
            let (lo, hi) = p.hull();
            Box2::new(Point2::ORIGIN + lo, Point2::ORIGIN + hi)
        };
        self.pieces()
            .iter()
            .flat_map(|p| ranges.iter().filter_map(move |&r| p.clipped(r)))
            .map(|p| boxed(&p))
            .reduce(|x, y| x.union(&y))
            .unwrap_or_else(|| self.bounds([t0, t1]))
    }

    /// See [`super::NurbsCurve::project`].
    pub fn project(&self, p: Point2) -> Projection<f64, Point2> {
        let feet = self.spline.minima(self.pieces(), p.to_vector(), true);
        let (param, v, distance) = nearest(&feet);
        Projection {
            param,
            point: Point2::ORIGIN + v,
            distance,
        }
    }

    pub fn distance(&self, p: Point2) -> f64 {
        self.project(p).distance
    }

    /// See [`super::NurbsCurve::local_minima`].
    pub fn local_minima(&self, p: Point2) -> Vec<Projection<f64, Point2>> {
        self.spline
            .minima(self.pieces(), p.to_vector(), false)
            .into_iter()
            .map(|(param, v, distance)| Projection {
                param,
                point: Point2::ORIGIN + v,
                distance,
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::{Circle2, Curve2, Ellipse2, Frame2, Line2, Reparam, Vector2};
    use core::f64::consts::{FRAC_1_SQRT_2, TAU};
    use std::sync::Arc;

    fn quarter() -> NurbsCurve2 {
        let k = KnotVector::clamped(2, &[0.0, 1.0], &[3, 3]).unwrap();
        let p = vec![
            Point2::new(1.0, 0.0),
            Point2::new(1.0, 1.0),
            Point2::new(0.0, 1.0),
        ];
        NurbsCurve2::new(k, p, Some(vec![1.0, FRAC_1_SQRT_2, 1.0])).unwrap()
    }

    #[test]
    fn a_quarter_circle_in_the_plane() {
        let c = quarter();
        assert_eq!(c.degree(), 2);
        assert_eq!(c.domain(), [0.0, 1.0]);
        let mid = c.point(0.5);
        assert!((mid.to_vector().length() - 1.0).abs() <= 2e-16);
        let e = c.eval(0.0);
        assert!((e.d1 - Vector2::new(0.0, 2.0 * FRAC_1_SQRT_2)).length() <= 1e-15);
        assert!((c.curvature(0.3).unwrap() - 1.0).abs() <= 1e-14);
        let foot = c.project(Point2::new(2.0, 2.0));
        assert!((foot.param - 0.5).abs() <= 1e-12);
        assert!((foot.distance - (8.0f64.sqrt() - 1.0)).abs() <= 1e-15);
        assert_eq!(c.local_minima(Point2::new(3.0, -1.0))[0].param, 0.0);
        let b = c.bounds([0.0, 1.0]);
        assert_eq!((b.min(), b.max()), (Point2::ORIGIN, Point2::new(1.0, 1.0)));
        let (a, rest) = c.split(0.25).unwrap();
        assert!(a.point(0.25).distance(rest.point(0.25)) <= 1e-15);
        let r = c.refine(&[0.5]).unwrap();
        assert!(r.point(0.7).distance(c.point(0.7)) <= 1e-15);
        assert_eq!(c.to_clamped(), c);
    }

    #[test]
    fn rejections() {
        let k = KnotVector::clamped(1, &[0.0, 1.0], &[2, 2]).unwrap();
        let bad = vec![Point2::ORIGIN, Point2::new(f64::NAN, 0.0)];
        assert_eq!(
            NurbsCurve2::new(k.clone(), bad, None),
            Err(crate::Error::NonFinite)
        );
        // Parameter space has no size box.
        let far = vec![Point2::ORIGIN, Point2::new(1e6, 0.0)];
        assert!(NurbsCurve2::new(k, far, None).is_ok());
    }

    /// The analytic pcurve and its conversion agree through the
    /// reparameterization.
    fn agree(c: &Curve2) {
        let (n, r) = c.to_nurbs([-1.0, 2.0]).unwrap();
        let n = Curve2::Nurbs2(Arc::new(n));
        for i in 0..=100 {
            let t = -1.0 + 3.0 * f64::from(i) / 100.0;
            let d = n.point(r.to_nurbs(t)).distance(c.point(t));
            assert!(d <= 1e-14, "{c:?} at {t}: {d}");
        }
    }

    #[test]
    fn every_pcurve_converts_exactly() {
        let o = Point2::new(1.0, -2.0);
        agree(&Curve2::Line2(
            Line2::new(o, Vector2::new(1.0, 2.0)).unwrap(),
        ));
        for ccw in [true, false] {
            let f = Frame2::new(o, Vector2::new(1.0, 1.0), ccw).unwrap();
            agree(&Curve2::Circle2(Circle2::new(f, 2.0).unwrap()));
            agree(&Curve2::Ellipse2(Ellipse2::new(f, 3.0, 1.5).unwrap()));
        }
        let n = Curve2::Nurbs2(Arc::new(quarter()));
        let (same, r) = n.to_nurbs([0.0, 1.0]).unwrap();
        assert_eq!((Curve2::Nurbs2(Arc::new(same)), r), (n, Reparam::Identity));
    }

    #[test]
    fn the_enum_reaches_the_nurbs() {
        let n = Curve2::Nurbs2(Arc::new(quarter()));
        assert_eq!(n.domain(), [0.0, 1.0]);
        assert_eq!(n.period(), None);
        assert!((n.curvature(0.4).unwrap() - 1.0).abs() <= 1e-14);
        let foot = n.project(Point2::new(2.0, 2.0));
        assert!((foot.param - 0.5).abs() <= 1e-12);
        assert_eq!(n.bounds([0.0, 1.0]).max(), Point2::new(1.0, 1.0));
        let f = Frame2::new(Point2::ORIGIN, Vector2::new(1.0, 0.0), true).unwrap();
        let (c, _) = Curve2::Circle2(Circle2::new(f, 1.0).unwrap())
            .to_nurbs([0.0, 1.0])
            .unwrap();
        assert_eq!(c.period(), Some(TAU));
    }

    #[test]
    fn parts_and_reversals() {
        let near = |a: Point2, b: Point2| a.distance(b) <= 1e-14;
        // A clamped curve cut inside its domain.
        let c = quarter();
        let part = c.part([0.25, 0.75]).unwrap();
        assert_eq!(part.domain(), [0.25, 0.75]);
        for t in [0.25, 0.4, 0.75] {
            assert!(near(part.point(t), c.point(t)));
        }
        let back = part.reversed();
        assert_eq!(back.domain(), [0.25, 0.75]);
        for t in [0.25, 0.4, 0.75] {
            assert!(near(back.point(1.0 - t), c.point(t)));
        }
        assert!(c.part([0.5, 1.5]).is_err());
        assert!(c.part([0.5, 0.5]).is_err());
        // A periodic circle cut across its seam, past the end of its
        // domain.
        let frame = Frame2::new(Point2::new(1.0, 2.0), Vector2::new(1.0, 0.0), true).unwrap();
        let circle = Curve2::Circle2(Circle2::new(frame, 3.0).unwrap());
        let (n, _) = circle.to_nurbs([0.0, 0.0]).unwrap();
        let part = n.part([TAU - 1.0, TAU + 2.0]).unwrap();
        let [a, b] = part.domain();
        assert_eq!((a, b), (TAU - 1.0, TAU + 2.0));
        assert!(part.period().is_none());
        for i in 0..=20 {
            let t = a + (b - a) * f64::from(i) / 20.0;
            assert!(near(part.point(t), n.point(t)), "at {t}");
        }
        // Starting before the domain wraps into it.
        let wrapped = n.part([-1.0, 0.5]).unwrap();
        assert_eq!(wrapped.domain(), [TAU - 1.0, TAU + 0.5]);
        assert!(near(wrapped.point(TAU), n.point(0.0)));
        // A whole period from anywhere.
        let whole = n.part([1.0, 1.0 + TAU]).unwrap();
        assert!(near(whole.point(1.0), whole.point(1.0 + TAU)));
        assert!(n.part([0.0, TAU + 0.1]).is_err());
        // A start a rounding error past the seam is the seam: the sliver
        // would otherwise collapse to a repeated knot when moved round.
        let seam = n.part([1e-16, 1.0]).unwrap();
        assert_eq!(seam.domain(), [0.0, 1.0]);
        let end = n.part([TAU - 1e-16, TAU + 1.0]).unwrap();
        assert_eq!(end.domain()[0], 0.0);
        // A whole period that overshoots by a rounding error is a period.
        let over = n.part([0.5, 0.5 + TAU + 2e-15]).unwrap();
        let [a, b] = over.domain();
        assert!(b - a <= TAU);
    }

    /// A range ending exactly at a knot takes nothing of the piece after
    /// it, which it only touches there: a blend's convexity halves a
    /// tolerant edge's range towards a knot, and took the next piece's
    /// whole hull every time (plan 14.B).
    #[test]
    fn clipped_bounds_stop_at_a_knot() {
        let frame = Frame2::new(Point2::new(1.0, 2.0), Vector2::new(1.0, 0.0), true).unwrap();
        let circle = Curve2::Circle2(Circle2::new(frame, 3.0).unwrap());
        let (n, _) = circle.to_nurbs([0.0, 0.0]).unwrap();
        let n = n.part([0.5, 5.5]).unwrap();
        let knot = n.pieces().at(0).range[1];
        for range in [[knot - 1e-6, knot], [knot, knot + 1e-6]] {
            let b = n.clipped_bounds(range);
            assert!((b.max() - b.min()).length() < 1e-4, "{range:?}: {b:?}");
        }
    }

    /// A piece's hull over part of its range is the hull of that part,
    /// not of the whole piece.
    #[test]
    fn clipped_bounds_hold_the_part_only() {
        let c = quarter();
        let whole = c.bounds([0.0, 0.25]);
        assert_eq!(whole.max(), Point2::new(1.0, 1.0));
        let part = c.clipped_bounds([0.0, 0.25]);
        let end = c.point(0.25);
        assert!(part.max().y < 0.6 && part.max().y >= end.y - 1e-15);
        assert!(part.min().x >= end.x - 1e-15);
        for i in 0..=16 {
            let p = c.point(0.25 * f64::from(i) / 16.0);
            assert!(p.x >= part.min().x - 1e-15 && p.x <= part.max().x + 1e-15);
            assert!(p.y >= part.min().y - 1e-15 && p.y <= part.max().y + 1e-15);
        }
    }
}
