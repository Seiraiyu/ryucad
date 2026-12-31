//! NURBS curves in model space.

use super::KnotVector;
use super::bezier::BezierCurve;
use super::eval::Spline;
use super::project::nearest;
use crate::Error;
use crate::geom::{Box3, CurveEval, Point3, Projection, Rigid, UnitVector3, Vector3};
use std::sync::OnceLock;

/// A rational B-spline curve in model space. Immutable once built.
///
/// Its Bézier pieces are built the first time something needs them
/// (bounds, projection) and kept; building them is deterministic, so the
/// cache never changes a result, and it takes no part in equality.
#[derive(Clone, Debug)]
pub struct NurbsCurve {
    spline: Spline<Vector3>,
    pieces: OnceLock<Box<[BezierCurve<Vector3>]>>,
}

impl PartialEq for NurbsCurve {
    fn eq(&self, other: &Self) -> bool {
        self.spline == other.spline
    }
}

impl NurbsCurve {
    /// A curve from its knots, control points and weights (`None` for all
    /// 1). Fails with `NonFinite`, `OutsideSizeBox` for a control point
    /// outside the size box, or `InvalidNurbs`: `ControlCount` when the
    /// point or weight count doesn't match the knots, `Weight` for a weight
    /// that is not positive.
    pub fn new(
        knots: KnotVector,
        points: Vec<Point3>,
        weights: Option<Vec<f64>>,
    ) -> Result<Self, Error> {
        let points = points
            .iter()
            .map(|p| Point3::try_new(p.x, p.y, p.z).map(Point3::to_vector))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self::from_spline(Spline::new(knots, points, weights)?))
    }

    fn from_spline(spline: Spline<Vector3>) -> Self {
        Self {
            spline,
            pieces: OnceLock::new(),
        }
    }

    pub fn knots(&self) -> &KnotVector {
        &self.spline.knots
    }

    /// The same curve carried on past its clamped domain's ends by
    /// `margins` (exactly its end pieces' polynomials; see
    /// [`super::NurbsSurface::extended`]). `None` for a periodic curve, or
    /// where an extrapolated weight isn't positive.
    pub(crate) fn extended(&self, margins: [f64; 2]) -> Option<Self> {
        let kv = &self.spline.knots;
        if kv.is_periodic() {
            return None;
        }
        let p = kv.degree();
        let (flat, hom) = super::refine::clamp(kv, &self.spline.hom());
        let (flat, hom) = super::refine::extend_flat(&flat, p, &hom, margins)?;
        Some(Self::from_spline(Spline::from_flat(p, &flat, &hom)))
    }

    pub fn degree(&self) -> usize {
        self.spline.knots.degree()
    }

    pub fn control_points(&self) -> impl ExactSizeIterator<Item = Point3> + '_ {
        self.spline.points.iter().map(|&v| Point3::ORIGIN + v)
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

    /// Whether `[t0, t1]` runs over the whole domain, each end past the
    /// domain's own end or within `reach` of it, measured in parameter
    /// (`reach` over the curve's speed there): an edge of a closed curve
    /// whose interval starts a rounding residue inside the domain
    /// (`1.7e-16` past `0`, a dome's rim after a boolean, #1717) is the
    /// whole curve, and its fill takes the curve's period. Each end is
    /// held to its own end of the domain, so a sliver beside a closed
    /// curve's closing point, whose ends both lie there in space, isn't.
    pub fn covers(&self, [t0, t1]: [f64; 2], reach: f64) -> bool {
        let [d0, d1] = self.domain();
        // Where the speed vanishes at an end there is no parameter reach:
        // only an end at or past the domain's covers it.
        let near = |t: f64, d: f64| {
            let speed = self.eval(d).d1.length();
            speed > 0.0 && (t - d).abs() * speed <= reach
        };
        (t0 <= d0 || near(t0, d0)) && (t1 >= d1 || near(t1, d1))
    }

    pub fn point(&self, t: f64) -> Point3 {
        self.eval(t).point
    }

    /// The point and its first two derivatives. Periodic curves wrap `t`;
    /// clamped ones extrapolate their end spans outside the domain.
    pub fn eval(&self, t: f64) -> CurveEval {
        let [c, d1, d2] = self.spline.eval(t);
        CurveEval {
            point: Point3::ORIGIN + c,
            d1,
            d2,
        }
    }

    /// The derivatives against the domain normalized to length 1, so
    /// vanishing is judged in metres whatever the knots' units.
    fn unit_eval(&self, t: f64) -> CurveEval {
        let [a, b] = self.domain();
        self.eval(t).scaled(b - a)
    }

    /// The same curve over one period with clamped knots; a clamped curve
    /// is returned unchanged.
    pub fn to_clamped(&self) -> Self {
        Self::from_spline(self.spline.clamped())
    }

    /// The same curve with each of `knots` inserted once (The NURBS Book,
    /// A5.1), in clamped form. Fails with `NonFinite`, or `InvalidNurbs`:
    /// `KnotOrder` for a knot not strictly inside the domain,
    /// `KnotMultiplicity` for a knot that would exceed the degree.
    pub fn refine(&self, knots: &[f64]) -> Result<Self, Error> {
        Ok(Self::from_spline(self.spline.refine(knots)?))
    }

    /// The curve cut at `t` into two clamped curves covering `[t0, t]` and
    /// `[t, t1]`. Fails with `NonFinite`, or `InvalidNurbs(ShortDomain)`
    /// unless both pieces are at least [`crate::tol::LINEAR_RESOLUTION`]
    /// long in parameter.
    pub fn split(&self, t: f64) -> Result<(Self, Self), Error> {
        let [a, b] = self.spline.split(t)?;
        Ok((Self::from_spline(a), Self::from_spline(b)))
    }

    /// The curve run backwards in clamped form: `t` becomes `a + b - t`
    /// over the clamped domain `[a, b]`.
    pub fn reversed(&self) -> Self {
        Self::from_spline(self.spline.reversed())
    }

    /// A clamped curve in Bézier form (every interior knot of multiplicity
    /// `degree`) whose ends meet within [`crate::tol::LINEAR_RESOLUTION`],
    /// as the periodic curve with the same pieces over the same domain:
    /// the last control point is dropped for the first. `None` for any
    /// other curve.
    pub(crate) fn bezier_periodic(&self) -> Option<Self> {
        let kv = &self.spline.knots;
        let p = kv.degree();
        let (knots, mults) = (kv.knots(), kv.mults());
        let r = knots.len() - 1;
        if kv.is_periodic() || mults[1..r].iter().any(|&m| m != p) {
            return None;
        }
        let pts = &self.spline.points;
        let n = pts.len() - 1;
        if (pts[0] - pts[n]).length() > crate::tol::LINEAR_RESOLUTION
            || self.spline.weights[0] != self.spline.weights[n]
        {
            return None;
        }
        let periodic = KnotVector::periodic(p, knots, &vec![p; knots.len()]).ok()?;
        // Clamped control point j weighs the periodic basis function
        // starting `p - 1` knots later.
        let mut points = vec![Vector3::ZERO; n];
        let mut weights = vec![1.0; n];
        for j in 0..n {
            points[(j + p - 1) % n] = pts[j];
            weights[(j + p - 1) % n] = self.spline.weights[j];
        }
        let spline = Spline::new(periodic, points, Some(weights)).ok()?;
        Some(Self::from_spline(spline))
    }

    /// The curve over `range` alone, in clamped form. Fails with
    /// `InvalidNurbs(KnotOrder)` for a range that is empty, leaves a
    /// clamped domain, or is longer than a period.
    pub fn part(&self, range: [f64; 2]) -> Result<Self, Error> {
        Ok(Self::from_spline(self.spline.part(range)?))
    }

    /// The curve moved by a rigid transform: control points moved, weights
    /// and knots kept, so parameters are unchanged.
    pub fn transformed(&self, r: &Rigid) -> Self {
        self.mapped(|p| r.apply_point(p))
    }

    /// The curve with every control point moved by `f`, weights and knots
    /// kept, so parameters are unchanged. For maps a NURBS commutes with:
    /// rigid motions and reflections.
    pub(crate) fn mapped(&self, f: impl Fn(Point3) -> Point3) -> Self {
        let mut spline = self.spline.clone();
        for p in spline.points.iter_mut() {
            *p = f(Point3::ORIGIN + *p).to_vector();
        }
        Self::from_spline(spline)
    }

    /// The nearest point of the curve to `p`: within
    /// [`crate::tol::LINEAR_RESOLUTION`] of the true global minimum. Of
    /// minima that close to each other the lowest parameter wins; a periodic
    /// curve's parameter is in `[t0, t0 + period)`.
    pub fn project(&self, p: Point3) -> Projection<f64, Point3> {
        let feet = self.spline.minima(self.pieces(), p.to_vector(), true);
        let (param, v, distance) = nearest(&feet);
        Projection {
            param,
            point: Point3::ORIGIN + v,
            distance,
        }
    }

    /// The distance from `p` to the curve: [`NurbsCurve::project`]'s.
    pub fn distance(&self, p: Point3) -> f64 {
        self.project(p).distance
    }

    /// Every local minimum of the distance from `p`, sorted by parameter:
    /// interior ones and, on a clamped curve, ends where the curve moves
    /// away from `p`. Where the distance is constant along a stretch, its
    /// start stands for all of it.
    pub fn local_minima(&self, p: Point3) -> Vec<Projection<f64, Point3>> {
        self.spline
            .minima(self.pieces(), p.to_vector(), false)
            .into_iter()
            .map(|(param, v, distance)| Projection {
                param,
                point: Point3::ORIGIN + v,
                distance,
            })
            .collect()
    }

    /// Every parameter where the distance from `p` is stationary, minima
    /// and maxima, sorted (see `Spline::stationary`); a clamped curve's
    /// domain ends only where they are such points.
    pub(crate) fn stationary(&self, p: Point3) -> Vec<f64> {
        self.spline.stationary(self.pieces(), p.to_vector())
    }

    /// The Bézier pieces, in parameter order, built once.
    pub(crate) fn pieces(&self) -> &[BezierCurve<Vector3>] {
        self.pieces.get_or_init(|| self.spline.pieces().into())
    }

    /// The box of the control hulls of the pieces over `[t0, t1]`, each
    /// cut to it: tighter than [`Self::bounds`], which takes whole pieces,
    /// though cutting rounds (callers grow it). The 3D twin of
    /// [`super::NurbsCurve2::clipped_bounds`].
    pub(crate) fn clipped_bounds(&self, [t0, t1]: [f64; 2]) -> Box3 {
        let ranges = match self.period() {
            Some(period) if t1 - t0 < period => {
                let a = self.spline.knots.wrap(t0);
                let b = a + (t1 - t0);
                vec![[a, b], [a - period, b - period]]
            }
            Some(_) => vec![self.domain()],
            None => vec![[t0, t1]],
        };
        self.pieces()
            .iter()
            .flat_map(|p| ranges.iter().filter_map(|&r| p.clipped(r)))
            .map(|p| p.bounds())
            .reduce(|x, y| x.union(&y))
            .unwrap_or_else(|| self.bounds([t0, t1]))
    }

    /// A box holding the curve over the parts of `[t0, t1]` inside the
    /// domain (a periodic range wraps): the union of the control-hull boxes
    /// of the Bézier pieces it overlaps.
    pub fn bounds(&self, [t0, t1]: [f64; 2]) -> Box3 {
        let ranges = match self.period() {
            Some(period) if t1 - t0 < period => {
                let a = self.spline.knots.wrap(t0);
                let b = a + (t1 - t0);
                vec![[a, b], [a - period, b - period]]
            }
            Some(_) => vec![self.domain()],
            None => vec![[t0, t1]],
        };
        let pieces = self.pieces();
        let hit = pieces
            .iter()
            .filter(|p| {
                ranges
                    .iter()
                    .any(|&[a, b]| p.range[0] <= b && p.range[1] >= a)
            })
            .map(BezierCurve::bounds)
            .reduce(|x, y| x.union(&y));
        hit.unwrap_or_else(|| {
            pieces
                .iter()
                .map(BezierCurve::bounds)
                .fold(pieces[0].bounds(), |x, y| x.union(&y))
        })
    }

    /// The unit tangent; see [`CurveEval::tangent`].
    pub fn tangent(&self, t: f64) -> Option<UnitVector3> {
        self.unit_eval(t).tangent()
    }

    /// The curvature; see [`CurveEval::curvature`].
    pub fn curvature(&self, t: f64) -> Option<f64> {
        self.unit_eval(t).curvature()
    }

    /// The point and its first three derivatives at `t`, from the Bézier
    /// piece holding it: the derivatives of its homogeneous numerator
    /// `A = Σ B w P` and denominator `W = Σ B w`, each by de Casteljau's
    /// algorithm on its difference net, then the quotient rule. Periodic
    /// curves wrap `t`; clamped ones extrapolate their end pieces.
    pub(crate) fn jet3(&self, t: f64) -> [Vector3; 4] {
        let [c, d1, d2, d3, _] = self.jet4(t);
        [c, d1, d2, d3]
    }

    /// [`NurbsCurve::jet3`] and the fourth derivative, which a sweep's
    /// offset needs: its frame's third derivatives read the path's
    /// fourth.
    pub(crate) fn jet4(&self, t: f64) -> [Vector3; 5] {
        let t = self.spline.knots.wrap(t);
        let pieces = self.pieces();
        let k = pieces
            .partition_point(|p| p.range[1] <= t)
            .min(pieces.len() - 1);
        let piece = &pieces[k];
        let [r0, r1] = piece.range;
        let h = r1 - r0;
        let x = (t - r0) / h;
        let mut a: Vec<Vector3> = piece.pts.iter().map(|q| q.p * q.w).collect();
        let mut w: Vec<f64> = piece.pts.iter().map(|q| q.w).collect();
        let (mut av, mut wv) = ([Vector3::ZERO; 5], [0.0; 5]);
        let mut scale = 1.0;
        for k in 0..5 {
            if a.is_empty() {
                break;
            }
            av[k] = casteljau(&a, x) * scale;
            wv[k] = casteljau(&w, x) * scale;
            let n = (a.len() - 1) as f64;
            a = a.windows(2).map(|p| (p[1] - p[0]) * n).collect();
            w = w.windows(2).map(|p| (p[1] - p[0]) * n).collect();
            scale /= h;
        }
        // C = A / W, and C⁽ᵏ⁾ = (A⁽ᵏ⁾ - Σ binom(k, j) W⁽ʲ⁾ C⁽ᵏ⁻ʲ⁾) / W.
        let c = av[0] / wv[0];
        let d1 = (av[1] - c * wv[1]) / wv[0];
        let d2 = (av[2] - d1 * (2.0 * wv[1]) - c * wv[2]) / wv[0];
        let d3 = (av[3] - d2 * (3.0 * wv[1]) - d1 * (3.0 * wv[2]) - c * wv[3]) / wv[0];
        let d4 = (av[4] - d3 * (4.0 * wv[1]) - d2 * (6.0 * wv[2]) - d1 * (4.0 * wv[3]) - c * wv[4])
            / wv[0];
        [c, d1, d2, d3, d4]
    }
}

/// A polynomial in Bernstein form over `[0, 1]` at `x`, by de Casteljau's
/// algorithm.
fn casteljau<V>(c: &[V], x: f64) -> V
where
    V: Copy + core::ops::Add<Output = V> + core::ops::Mul<f64, Output = V>,
{
    let mut q = c.to_vec();
    for k in 1..q.len() {
        for i in 0..q.len() - k {
            q[i] = q[i] * (1.0 - x) + q[i + 1] * x;
        }
    }
    q[0]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::NurbsError;
    use core::f64::consts::FRAC_1_SQRT_2;

    /// A linear rational segment with weights a hundredfold apart, seen
    /// from a kilometre away: the foot is inside it, near the light end,
    /// not at that end (the `nurbs` fuzz target, 2026-11-04).
    #[test]
    fn a_segment_crushed_by_its_weights() {
        let k = KnotVector::clamped(1, &[3.0, 5.0], &[2, 2]).unwrap();
        let c = NurbsCurve::new(
            k,
            vec![
                Point3::new(6.0, 6.0, 5.952941176470588),
                Point3::new(5.952941176470588, 6.0, 6.0),
            ],
            Some(vec![5.0, 0.05]),
        )
        .unwrap();
        let p = Point3::new(-600.0, -600.0, -600.0);
        let foot = c.project(p);
        let end = c.point(5.0).distance(p);
        assert!(foot.param < 4.99 && foot.param > 4.97, "{foot:?}");
        assert!(foot.distance < end - 4e-7, "{foot:?} against {end}");
    }

    fn close(a: Vector3, b: Vector3, tol: f64) -> bool {
        (a - b).length() <= tol
    }

    #[test]
    fn a_closed_bezier_chain_becomes_periodic() {
        let kv = KnotVector::clamped(3, &[0.0, 1.0, 3.0], &[4, 3, 4]).unwrap();
        let pts = vec![
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(1.0, -1.0, 0.0),
            Point3::new(2.0, 0.0, 0.5),
            Point3::new(2.0, 1.0, 0.0),
            Point3::new(2.0, 2.0, -0.5),
            Point3::new(-1.0, 1.0, 0.0),
            Point3::new(0.0, 0.0, 0.0),
        ];
        let c = NurbsCurve::new(kv, pts, Some(vec![1.0, 2.0, 1.0, 0.5, 1.0, 3.0, 1.0])).unwrap();
        let p = c.bezier_periodic().unwrap();
        assert_eq!(p.period(), Some(3.0));
        assert_eq!(p.domain(), [0.0, 3.0]);
        for i in 0..=30 {
            let t = 3.0 * i as f64 / 30.0;
            assert!(p.point(t).distance(c.point(t)) < 1e-12, "{t}");
        }
        let open = c.split(2.0).unwrap().0;
        assert!(open.bezier_periodic().is_none());
    }

    #[test]
    fn third_derivatives() {
        // A cubic polynomial piece over [1, 3], so h = 2: its third
        // derivative is 6 (P3 - 3 P2 + 3 P1 - P0) / h³.
        let k = KnotVector::clamped(3, &[1.0, 3.0], &[4, 4]).unwrap();
        let p = [
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(1.0, 2.0, 0.0),
            Point3::new(3.0, -1.0, 1.0),
            Point3::new(4.0, 0.0, 2.0),
        ];
        let c = NurbsCurve::new(k, p.to_vec(), None).unwrap();
        let v = |i: usize| p[i].to_vector();
        let d3 = (v(3) - v(2) * 3.0 + v(1) * 3.0 - v(0)) * (6.0 / 8.0);
        for t in [1.0, 1.3, 2.0, 2.9, 3.0] {
            let [x, a, b, d] = c.jet3(t);
            let e = c.eval(t);
            assert!(close(x, e.point.to_vector(), 1e-14));
            assert!(close(a, e.d1, 1e-13) && close(b, e.d2, 1e-13));
            assert!(close(d, d3, 1e-13), "{t}");
        }
        // A rational curve against differences of its second derivative.
        let q = quarter();
        for t in [0.1, 0.5, 0.8] {
            let eps = 1e-5;
            let fd = (q.eval(t + eps).d2 - q.eval(t - eps).d2) / (2.0 * eps);
            assert!(close(q.jet3(t)[3], fd, 1e-7), "{t}");
            assert!(close(q.jet3(t)[2], q.eval(t).d2, 1e-13));
        }
    }

    #[test]
    fn fourth_derivatives() {
        // A quartic polynomial piece over [0, 2]: its fourth derivative
        // is 24 (P4 - 4 P3 + 6 P2 - 4 P1 + P0) / h⁴.
        let k = KnotVector::clamped(4, &[0.0, 2.0], &[5, 5]).unwrap();
        let p = [
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(1.0, 2.0, 0.0),
            Point3::new(3.0, -1.0, 1.0),
            Point3::new(4.0, 0.0, 2.0),
            Point3::new(5.0, 3.0, -1.0),
        ];
        let c = NurbsCurve::new(k, p.to_vec(), None).unwrap();
        let v = |i: usize| p[i].to_vector();
        let d4 = (v(4) - v(3) * 4.0 + v(2) * 6.0 - v(1) * 4.0 + v(0)) * (24.0 / 16.0);
        for t in [0.0, 0.7, 2.0] {
            let j = c.jet4(t);
            assert!(close(j[4], d4, 1e-12), "{t}");
            assert_eq!(c.jet3(t), [j[0], j[1], j[2], j[3]]);
        }
        // A rational curve against differences of its third derivative.
        let q = quarter();
        for t in [0.1, 0.5, 0.8] {
            let eps = 1e-5;
            let fd = (q.jet3(t + eps)[3] - q.jet3(t - eps)[3]) / (2.0 * eps);
            assert!(close(q.jet4(t)[4], fd, 1e-6), "{t}");
        }
    }

    /// The quarter of the unit circle from +x to +y, exactly.
    fn quarter() -> NurbsCurve {
        let k = KnotVector::clamped(2, &[0.0, 1.0], &[3, 3]).unwrap();
        let p = vec![
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(1.0, 1.0, 0.0),
            Point3::new(0.0, 1.0, 0.0),
        ];
        NurbsCurve::new(k, p, Some(vec![1.0, FRAC_1_SQRT_2, 1.0])).unwrap()
    }

    #[test]
    fn a_rational_quarter_circle() {
        let c = quarter();
        assert_eq!(c.degree(), 2);
        assert_eq!(c.domain(), [0.0, 1.0]);
        assert_eq!(c.period(), None);
        assert_eq!(c.point(0.0), Point3::new(1.0, 0.0, 0.0));
        assert_eq!(c.point(1.0), Point3::new(0.0, 1.0, 0.0));
        let mid = c.point(0.5);
        assert!(close(
            mid.to_vector(),
            Vector3::new(FRAC_1_SQRT_2, FRAC_1_SQRT_2, 0.0),
            2e-16
        ));
        for i in 0..=16 {
            let p = c.point(f64::from(i) / 16.0);
            assert!((p.to_vector().length() - 1.0).abs() <= 2e-16);
        }
        // C'(0) = 2 (w1 / w0) (P1 - P0).
        let e = c.eval(0.0);
        assert!(close(
            e.d1,
            Vector3::new(0.0, 2.0 * FRAC_1_SQRT_2, 0.0),
            1e-15
        ));
        assert_eq!(e.point, c.point(0.0));
    }

    #[test]
    fn a_cubic_bezier_matches_bernstein() {
        let k = KnotVector::clamped(3, &[0.0, 1.0], &[4, 4]).unwrap();
        let p = [
            Vector3::new(0.0, 0.0, 0.0),
            Vector3::new(1.0, 2.0, 0.0),
            Vector3::new(3.0, 2.0, 1.0),
            Vector3::new(4.0, 0.0, 2.0),
        ];
        let pts = p.iter().map(|v| Point3::ORIGIN + *v).collect();
        let c = NurbsCurve::new(k, pts, None).unwrap();
        assert_eq!(c.weights(), [1.0; 4]);
        assert_eq!(
            c.control_points().collect::<Vec<_>>()[2],
            Point3::new(3.0, 2.0, 1.0)
        );
        let t = 0.3;
        let s = 1.0 - t;
        let point = p[0] * (s * s * s)
            + p[1] * (3.0 * s * s * t)
            + p[2] * (3.0 * s * t * t)
            + p[3] * (t * t * t);
        let d1 =
            ((p[1] - p[0]) * (s * s) + (p[2] - p[1]) * (2.0 * s * t) + (p[3] - p[2]) * (t * t))
                * 3.0;
        let d2 = ((p[2] - p[1] * 2.0 + p[0]) * s + (p[3] - p[2] * 2.0 + p[1]) * t) * 6.0;
        let e = c.eval(t);
        assert!(close(e.point.to_vector(), point, 1e-15));
        assert!(close(e.d1, d1, 1e-14));
        assert!(close(e.d2, d2, 1e-13));
    }

    #[test]
    fn rational_derivatives_match_finite_differences() {
        let k = KnotVector::clamped(3, &[0.0, 0.4, 1.0, 2.5], &[4, 1, 2, 4]).unwrap();
        let pts = vec![
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(1.0, 3.0, -1.0),
            Point3::new(2.0, -1.0, 0.5),
            Point3::new(4.0, 2.0, 2.0),
            Point3::new(5.0, 0.0, 1.0),
            Point3::new(6.0, 1.0, -2.0),
            Point3::new(8.0, 0.0, 0.0),
        ];
        let w = vec![1.0, 0.5, 2.0, 0.8, 1.5, 0.3, 1.0];
        let c = NurbsCurve::new(k, pts, Some(w)).unwrap();
        let h = 1e-5;
        for t in [0.1, 0.39, 0.7, 1.2, 2.0, 2.45] {
            let e = c.eval(t);
            let (a, m, b) = (c.point(t - h), c.point(t), c.point(t + h));
            let fd1 = (b - a) / (2.0 * h);
            let fd2 = ((b - m) - (m - a)) / (h * h);
            assert!(close(e.d1, fd1, 1e-7 * e.d1.length().max(1.0)), "t={t}");
            assert!(close(e.d2, fd2, 1e-3 * e.d2.length().max(1.0)), "t={t}");
        }
    }

    #[test]
    fn periodic_curves_repeat() {
        // A uniform periodic quadratic over a square: a closed, smooth loop.
        let k = KnotVector::periodic(2, &[0.0, 1.0, 2.0, 3.0, 4.0], &[1, 1, 1, 1, 1]).unwrap();
        let pts = vec![
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(0.0, 1.0, 0.0),
            Point3::new(-1.0, 0.0, 0.0),
            Point3::new(0.0, -1.0, 0.0),
        ];
        let c = NurbsCurve::new(k, pts, None).unwrap();
        assert_eq!(c.period(), Some(4.0));
        assert!(c.point(0.0).distance(c.point(4.0)) <= 1e-15);
        for t in [0.0, 0.3, 1.7, 3.9] {
            let (a, b) = (c.eval(t), c.eval(t + 4.0));
            assert!(a.point.distance(b.point) <= 1e-15);
            assert!(close(a.d1, b.d1, 1e-14) && close(a.d2, b.d2, 1e-14));
            let c2 = c.eval(t - 8.0);
            assert!(a.point.distance(c2.point) <= 1e-14);
        }
        // Smooth across the seam.
        let (a, b) = (c.eval(4.0 - 1e-9), c.eval(1e-9));
        assert!(close(a.d1, b.d1, 1e-7));
    }

    #[test]
    fn tangent_at_a_stationary_point() {
        // P0 = P1: the curve starts with zero speed and leaves along P2 - P0.
        let k = KnotVector::clamped(2, &[0.0, 1.0], &[3, 3]).unwrap();
        let pts = vec![Point3::ORIGIN, Point3::ORIGIN, Point3::new(1.0, 0.0, 0.0)];
        let c = NurbsCurve::new(k, pts, None).unwrap();
        assert_eq!(c.tangent(0.0), Some(crate::geom::UnitVector3::X));
        assert_eq!(c.curvature(0.0), None);
        assert_eq!(c.curvature(0.5), Some(0.0));
    }

    #[test]
    fn tangents_do_not_depend_on_the_parameter_scale() {
        // One metre over a billion parameter units: |d1| is 1e-9.
        let k = KnotVector::clamped(1, &[0.0, 1e9], &[2, 2]).unwrap();
        let pts = vec![Point3::ORIGIN, Point3::new(1.0, 0.0, 0.0)];
        let c = NurbsCurve::new(k, pts, None).unwrap();
        assert_eq!(c.tangent(5e8), Some(crate::geom::UnitVector3::X));
    }

    #[test]
    fn rejections() {
        let k = || KnotVector::clamped(1, &[0.0, 1.0], &[2, 2]).unwrap();
        let p = |x: f64| Point3::new(x, 0.0, 0.0);
        let invalid = |e| Err(Error::InvalidNurbs(e));
        assert_eq!(
            NurbsCurve::new(k(), vec![p(0.0)], None),
            invalid(NurbsError::ControlCount)
        );
        assert_eq!(
            NurbsCurve::new(k(), vec![p(0.0), p(1.0)], Some(vec![1.0])),
            invalid(NurbsError::ControlCount)
        );
        assert_eq!(
            NurbsCurve::new(k(), vec![p(0.0), p(1.0)], Some(vec![1.0, 0.0])),
            invalid(NurbsError::Weight)
        );
        assert_eq!(
            NurbsCurve::new(k(), vec![p(0.0), p(1.0)], Some(vec![1.0, f64::NAN])),
            Err(Error::NonFinite)
        );
        assert_eq!(
            NurbsCurve::new(k(), vec![p(0.0), p(f64::INFINITY)], None),
            Err(Error::NonFinite)
        );
        assert_eq!(
            NurbsCurve::new(k(), vec![p(0.0), p(600.0)], None),
            Err(Error::OutsideSizeBox)
        );
        assert!(NurbsCurve::new(k(), vec![p(0.0), p(1.0)], None).is_ok());
    }

    /// #1717: an interval a rounding residue inside a closed curve's
    /// domain covers it; one a micrometre inside doesn't.
    #[test]
    fn an_interval_a_residue_inside_the_domain_covers_it() {
        let kv = KnotVector::clamped(1, &[0.0, 1.0, 2.0, 3.0], &[2, 1, 1, 2]).unwrap();
        let p = |x: f64, y: f64| Point3::new(x, y, 0.0);
        let c = NurbsCurve::new(
            kv,
            vec![p(0.0, 0.0), p(1.0, 0.0), p(0.0, 1.0), p(0.0, 0.0)],
            None,
        )
        .unwrap();
        let r = crate::tol::LINEAR_RESOLUTION;
        assert!(c.covers([0.0, 3.0], r));
        assert!(c.covers([1.7e-16, 3.0], r));
        assert!(c.covers([-1.0, 4.0], r));
        assert!(!c.covers([1e-6, 3.0], r));
        assert!(!c.covers([0.0, 3.0 - 1e-6], r));
    }

    /// A sliver at either end of a closed curve's domain doesn't cover
    /// it, though its ends lie within `reach` of the curve's one closing
    /// point (review of #1717's fix).
    #[test]
    fn a_sliver_at_a_closed_curves_end_doesnt_cover_it() {
        let kv = KnotVector::clamped(1, &[0.0, 1.0, 2.0, 3.0], &[2, 1, 1, 2]).unwrap();
        let p = |x: f64, y: f64| Point3::new(x, y, 0.0);
        let c = NurbsCurve::new(
            kv,
            vec![p(0.0, 0.0), p(1.0, 0.0), p(0.0, 1.0), p(0.0, 0.0)],
            None,
        )
        .unwrap();
        let r = crate::tol::LINEAR_RESOLUTION;
        assert!(!c.covers([3.0 - 1e-9, 3.0], r));
        assert!(!c.covers([0.0, 1e-9], r));
        assert!(!c.covers([3.0 - 1e-9, 3.0 + 1.0], r));
    }
}
