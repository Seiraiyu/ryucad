//! NURBS surfaces.

use super::KnotVector;
use super::bezier::{BezierPatch, patches};
use super::eval::{Spline, check_weights};
use super::project::nearest;
use super::refine::{Hom, check_split, clamp, extend_flat, refine_flat, split_at};
use crate::geom::{
    Box3, Point3, PrincipalCurvatures, Projection, Rigid, SurfaceEval, UnitVector3, Vector3,
};
use crate::{Error, NurbsError};
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, OnceLock};

/// One of a surface's two parameter directions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    U,
    V,
}

/// A rational B-spline surface, tensor product of a `u` and a `v` knot
/// vector. Control points are row-major: point `(i, j)` (the `i`-th along
/// `u`, the `j`-th along `v`) is at index `i * counts[1] + j`. Immutable
/// once built.
///
/// Like [`super::NurbsCurve`], it builds and keeps its Bézier patches the
/// first time they are needed; the cache takes no part in equality.
///
/// It also keeps, built the first time it is projected onto, what every
/// projection reads and no point changes (`project_surface::Prep`): the
/// patches' nets, the boundary curves' and the crease lines' Bézier
/// pieces. Neither cache takes part in equality or the `Debug` text.
///
/// Each surface made has an id of its own, shared by its clones, which
/// keys an operation's table of enclosures (`memo::Enclosures`); like the
/// cache, it takes no part in equality or the `Debug` text.
#[derive(Clone)]
pub struct NurbsSurface {
    knots: [KnotVector; 2],
    points: Box<[Vector3]>,
    weights: Box<[f64]>,
    patches: OnceLock<Box<[BezierPatch]>>,
    prep: OnceLock<Box<super::project_surface::Prep>>,
    spans: OnceLock<[Box<[[f64; 2]]>; 2]>,
    id: u64,
}

impl core::fmt::Debug for NurbsSurface {
    // As derived before the id: the same text, which the goldens read.
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("NurbsSurface")
            .field("knots", &self.knots)
            .field("points", &self.points)
            .field("weights", &self.weights)
            .field("patches", &self.patches)
            .finish()
    }
}

/// A new surface's id: distinct for every NURBS, extrusion, offset and pipe made in this process,
/// shared by clones.
pub(crate) fn next_id() -> u64 {
    static NEXT: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, core::sync::atomic::Ordering::Relaxed)
}

impl PartialEq for NurbsSurface {
    fn eq(&self, other: &Self) -> bool {
        (&self.knots, &self.points, &self.weights) == (&other.knots, &other.points, &other.weights)
    }
}

impl NurbsSurface {
    /// This surface's id (see the type's documentation).
    pub(crate) fn id(&self) -> u64 {
        self.id
    }

    /// A surface from its knots, row-major control points and weights
    /// (`None` for all 1). Fails like [`super::NurbsCurve::new`].
    pub fn new(
        knots: [KnotVector; 2],
        points: Vec<Point3>,
        weights: Option<Vec<f64>>,
    ) -> Result<Self, Error> {
        if points.len() != knots[0].control_count() * knots[1].control_count() {
            return Err(Error::InvalidNurbs(NurbsError::ControlCount));
        }
        let points = points
            .iter()
            .map(|p| Point3::try_new(p.x, p.y, p.z).map(Point3::to_vector))
            .collect::<Result<Box<[_]>, _>>()?;
        let weights = check_weights(points.len(), weights)?;
        Ok(Self {
            knots,
            points,
            weights,
            patches: OnceLock::new(),
            prep: OnceLock::new(),
            spans: OnceLock::new(),
            id: next_id(),
        })
    }

    pub fn knots(&self) -> &[KnotVector; 2] {
        &self.knots
    }

    pub fn degrees(&self) -> [usize; 2] {
        [self.knots[0].degree(), self.knots[1].degree()]
    }

    /// The number of control points along `u` and `v`.
    pub fn counts(&self) -> [usize; 2] {
        [self.knots[0].control_count(), self.knots[1].control_count()]
    }

    /// The control point `(i, j)`.
    pub fn control_point(&self, i: usize, j: usize) -> Point3 {
        Point3::ORIGIN + self.points[i * self.counts()[1] + j]
    }

    /// The points where a clamped boundary row collapses (a pole): each
    /// boundary row of control points all within
    /// [`crate::tol::LINEAR_RESOLUTION`] of its first, which the row's
    /// whole edge of the surface then is too.
    pub(crate) fn collapsed_rows(&self) -> Vec<Point3> {
        let [nu, nv] = self.counts();
        let (pu, pv) = self.periods();
        let mut rows: Vec<Vec<Point3>> = Vec::new();
        if pu.is_none() {
            for i in [0, nu - 1] {
                rows.push((0..nv).map(|j| self.control_point(i, j)).collect());
            }
        }
        if pv.is_none() {
            for j in [0, nv - 1] {
                rows.push((0..nu).map(|i| self.control_point(i, j)).collect());
            }
        }
        rows.into_iter()
            .filter(|r| {
                r.iter()
                    .all(|p| p.distance(r[0]) <= crate::tol::LINEAR_RESOLUTION)
            })
            .map(|r| r[0])
            .collect()
    }

    /// The genus of the closed surface the spline is, if it closes up:
    /// 1 periodic both ways (a torus's topology), 0 periodic one way with
    /// both ends of the other collapsed to poles (a sphere's).
    pub(crate) fn closed_genus(&self) -> Option<u32> {
        let [nu, nv] = self.counts();
        let row = |pts: Vec<Point3>| {
            pts.iter()
                .all(|p| p.distance(pts[0]) <= crate::tol::LINEAR_RESOLUTION)
        };
        let u_row = |i: usize| row((0..nv).map(|j| self.control_point(i, j)).collect());
        let v_row = |j: usize| row((0..nu).map(|i| self.control_point(i, j)).collect());
        match self.periods() {
            (Some(_), Some(_)) => Some(1),
            (Some(_), None) if v_row(0) && v_row(nv - 1) => Some(0),
            (None, Some(_)) if u_row(0) && u_row(nu - 1) => Some(0),
            _ => None,
        }
    }

    /// Every control point, row-major.
    pub fn control_points(&self) -> impl ExactSizeIterator<Item = Point3> + '_ {
        self.points.iter().map(|&v| Point3::ORIGIN + v)
    }

    /// The weights, row-major.
    pub fn weights(&self) -> &[f64] {
        &self.weights
    }

    pub fn domain(&self) -> [[f64; 2]; 2] {
        [self.knots[0].domain(), self.knots[1].domain()]
    }

    pub fn periods(&self) -> (Option<f64>, Option<f64>) {
        (self.knots[0].period(), self.knots[1].period())
    }

    pub fn point(&self, u: f64, v: f64) -> Point3 {
        self.eval_to(u, v, 0).0
    }

    /// The point and its first partial derivatives, as [`Self::eval`]
    /// gives them, bit for bit, without the second's work.
    pub fn eval_first(&self, u: f64, v: f64) -> (Point3, Vector3, Vector3) {
        self.eval_to(u, v, 1)
    }

    /// [`Self::eval`]'s point and, for `order` 1, its first partial
    /// derivatives (zero for `order` 0): the same sums in the same order,
    /// each running alone, so the same bits, without the higher orders'
    /// basis functions and sums (#308: the mesher places every new point,
    /// and mass integrates the coarse mesh, by these).
    fn eval_to(&self, u: f64, v: f64, order: usize) -> (Point3, Vector3, Vector3) {
        let (bu, bv) = (
            self.knots[0].basis_to(u, order),
            self.knots[1].basis_to(v, order),
        );
        let [p, q] = self.degrees();
        let [nu, nv] = self.counts();
        let n = order + 1;
        let mut a = [[Vector3::ZERO; 2]; 2];
        let mut w = [[0.0; 2]; 2];
        for i in 0..=p {
            let row = (bu.span() - p + i) % nu;
            let mut ta = [Vector3::ZERO; 2];
            let mut tw = [0.0; 2];
            for j in 0..=q {
                let idx = row * nv + (bv.span() - q + j) % nv;
                let wi = self.weights[idx];
                let pw = self.points[idx] * wi;
                for l in 0..n {
                    let nl = bv.values(l)[j];
                    ta[l] += pw * nl;
                    tw[l] += wi * nl;
                }
            }
            for k in 0..n {
                let nk = bu.values(k)[i];
                for l in 0..n - k {
                    a[k][l] += ta[l] * nk;
                    w[k][l] += tw[l] * nk;
                }
            }
        }
        let w0 = w[0][0];
        let s = a[0][0] / w0;
        if order == 0 {
            return (Point3::ORIGIN + s, Vector3::ZERO, Vector3::ZERO);
        }
        let su = (a[1][0] - s * w[1][0]) / w0;
        let sv = (a[0][1] - s * w[0][1]) / w0;
        (Point3::ORIGIN + s, su, sv)
    }

    /// The point and its partial derivatives up to second order (The NURBS
    /// Book, A3.6 and A4.4): weighted sums over the `v` basis first, then
    /// the `u` basis, then the quotient rule.
    pub fn eval(&self, u: f64, v: f64) -> SurfaceEval {
        let (bu, bv) = (self.knots[0].basis(u), self.knots[1].basis(v));
        let [p, q] = self.degrees();
        let [nu, nv] = self.counts();
        let mut a = [[Vector3::ZERO; 3]; 3];
        let mut w = [[0.0; 3]; 3];
        for i in 0..=p {
            let row = (bu.span() - p + i) % nu;
            let mut ta = [Vector3::ZERO; 3];
            let mut tw = [0.0; 3];
            for j in 0..=q {
                let idx = row * nv + (bv.span() - q + j) % nv;
                let wi = self.weights[idx];
                let pw = self.points[idx] * wi;
                for l in 0..3 {
                    let nl = bv.values(l)[j];
                    ta[l] += pw * nl;
                    tw[l] += wi * nl;
                }
            }
            for k in 0..3 {
                let nk = bu.values(k)[i];
                for l in 0..3 - k {
                    a[k][l] += ta[l] * nk;
                    w[k][l] += tw[l] * nk;
                }
            }
        }
        let w0 = w[0][0];
        let s = a[0][0] / w0;
        let su = (a[1][0] - s * w[1][0]) / w0;
        let sv = (a[0][1] - s * w[0][1]) / w0;
        let suu = (a[2][0] - su * (2.0 * w[1][0]) - s * w[2][0]) / w0;
        let svv = (a[0][2] - sv * (2.0 * w[0][1]) - s * w[0][2]) / w0;
        let suv = (a[1][1] - s * w[1][1] - sv * w[1][0] - su * w[0][1]) / w0;
        SurfaceEval {
            point: Point3::ORIGIN + s,
            du: su,
            dv: sv,
            duu: suu,
            duv: suv,
            dvv: svv,
        }
    }

    /// The parameter line at `t` in direction `dir`, as a curve along the
    /// other direction with that direction's knots and parameter: at
    /// `u = t` for [`Direction::U`], at `v = t` for [`Direction::V`].
    /// Exact: each control point of the curve is a row of the surface's
    /// combined by the basis at `t` in homogeneous coordinates, its weight
    /// the combined weights. Fails like [`super::NurbsCurve::new`].
    pub fn iso(&self, dir: Direction, t: f64) -> Result<super::NurbsCurve, Error> {
        let [nu, nv] = self.counts();
        let (k, across, along) = match dir {
            Direction::U => (0, nu, nv),
            Direction::V => (1, nv, nu),
        };
        let b = self.knots[k].basis(t);
        let p = self.knots[k].degree();
        let idx = |i: usize, j: usize| match dir {
            Direction::U => i * nv + j,
            Direction::V => j * nv + i,
        };
        let mut points = Vec::with_capacity(along);
        let mut weights = Vec::with_capacity(along);
        for j in 0..along {
            let (mut a, mut w) = (Vector3::ZERO, 0.0);
            for (r, &n) in b.values(0).iter().enumerate() {
                let i = (b.span() - p + r) % across;
                let wi = self.weights[idx(i, j)];
                a += self.points[idx(i, j)] * (wi * n);
                w += wi * n;
            }
            points.push(Point3::ORIGIN + a / w);
            weights.push(w);
        }
        super::NurbsCurve::new(self.knots[1 - k].clone(), points, Some(weights))
    }

    /// The derivatives against the domain normalized to `[0, 1]²`, so
    /// vanishing is judged in metres whatever the knots' units.
    fn unit_eval(&self, u: f64, v: f64) -> SurfaceEval {
        let [[u0, u1], [v0, v1]] = self.domain();
        self.eval(u, v).scaled(u1 - u0, v1 - v0)
    }

    /// The unit normal, along `du × dv`. Where that vanishes (a pole: a
    /// collapsed row of control points) it is the limit normal: the first
    /// of `du × duv`, `duv × dv`, `duu × dv` and `du × dvv` that does not
    /// vanish, turned to agree with the normal a short step into the
    /// domain. `None` if every candidate vanishes.
    pub fn normal(&self, u: f64, v: f64) -> Option<UnitVector3> {
        let e = self.unit_eval(u, v);
        if let Some(n) = e.normal() {
            return Some(n);
        }
        let n = [
            e.du.cross(e.duv),
            e.duv.cross(e.dv),
            e.duu.cross(e.dv),
            e.du.cross(e.dvv),
        ]
        .into_iter()
        .find_map(Vector3::normalize)?;
        let [[u0, u1], [v0, v1]] = self.domain();
        let inward = |t: f64, a: f64, b: f64| {
            let step = (b - a) * 1e-6;
            if t < (a + b) / 2.0 {
                t + step
            } else {
                t - step
            }
        };
        let near = self
            .unit_eval(inward(u, u0, u1), inward(v, v0, v1))
            .normal();
        Some(match near {
            Some(m) if m.dot(n) < 0.0 => -n,
            _ => n,
        })
    }

    /// The principal curvatures against `du × dv`; `None` where that
    /// vanishes.
    pub fn principal_curvatures(&self, u: f64, v: f64) -> Option<PrincipalCurvatures> {
        let e = self.unit_eval(u, v);
        e.principal_curvatures(e.normal()?)
    }

    /// The control lines running along `dir`: for `U`, column `j` for each
    /// `j`; for `V`, row `i` for each `i`.
    fn lines(&self, dir: Direction) -> Vec<Vec<Hom<Vector3>>> {
        let [nu, nv] = self.counts();
        let at = |i: usize, j: usize| Hom {
            p: self.points[i * nv + j],
            w: self.weights[i * nv + j],
        };
        match dir {
            Direction::U => (0..nv)
                .map(|j| (0..nu).map(|i| at(i, j)).collect())
                .collect(),
            Direction::V => (0..nu)
                .map(|i| (0..nv).map(|j| at(i, j)).collect())
                .collect(),
        }
    }

    /// A surface from new lines along `dir` with clamped flat knots `flat`;
    /// the other direction keeps its knots.
    fn with_lines(&self, dir: Direction, flat: &[f64], lines: &[Vec<Hom<Vector3>>]) -> Self {
        let d = dir as usize;
        let mut knots = self.knots.clone();
        knots[d] = KnotVector::clamped_flat(self.knots[d].degree(), flat);
        let (outer, inner) = (lines.len(), lines[0].len());
        let mut hom = Vec::with_capacity(outer * inner);
        match dir {
            Direction::U => {
                for i in 0..inner {
                    hom.extend(lines.iter().map(|line| line[i]));
                }
            }
            Direction::V => hom.extend(lines.iter().flatten().copied()),
        }
        Self {
            knots,
            points: hom.iter().map(|h| h.p).collect(),
            weights: hom.iter().map(|h| h.w).collect(),
            patches: OnceLock::new(),
            prep: OnceLock::new(),
            spans: OnceLock::new(),
            id: next_id(),
        }
    }

    /// The same surface with clamped knots in both directions, over one
    /// period where it was periodic.
    pub fn to_clamped(&self) -> Self {
        self.clamped_along(Direction::U).clamped_along(Direction::V)
    }

    /// The same surface with clamped knots along `dir` only.
    pub(crate) fn clamped_along(&self, dir: Direction) -> Self {
        let knots = &self.knots[dir as usize];
        if !knots.is_periodic() {
            return self.clone();
        }
        let lines: Vec<_> = self.lines(dir).iter().map(|l| clamp(knots, l)).collect();
        let new: Vec<_> = lines.iter().map(|(_, h)| h.clone()).collect();
        self.with_lines(dir, &lines[0].0, &new)
    }

    /// Control point `(i, j)` with its weight.
    pub(crate) fn hom(&self, i: usize, j: usize) -> Hom<Vector3> {
        let k = i * self.counts()[1] + j;
        Hom {
            p: self.points[k],
            w: self.weights[k],
        }
    }

    /// The same surface with each of `knots` inserted once along `dir`,
    /// clamped in that direction. Fails like [`super::NurbsCurve::refine`].
    pub fn refine(&self, dir: Direction, knots: &[f64]) -> Result<Self, Error> {
        let kv = &self.knots[dir as usize];
        let lines = self
            .lines(dir)
            .iter()
            .map(|l| refine_flat(kv, l, knots))
            .collect::<Result<Vec<_>, _>>()?;
        let new: Vec<_> = lines.iter().map(|(_, h)| h.clone()).collect();
        Ok(self.with_lines(dir, &lines[0].0, &new))
    }

    /// The part over `range` along `dir`, clamped in that direction with
    /// the same parameters, as [`super::NurbsCurve::part`] takes a curve's:
    /// along a periodic direction the range is first moved by whole periods
    /// to start in the domain, and may run on past its end by at most one
    /// period. Fails like it.
    pub fn part(&self, dir: Direction, range: [f64; 2]) -> Result<Self, Error> {
        let kv = &self.knots[dir as usize];
        let parts = self
            .lines(dir)
            .into_iter()
            .map(|l| {
                Spline {
                    knots: kv.clone(),
                    points: l.iter().map(|h| h.p).collect(),
                    weights: l.iter().map(|h| h.w).collect(),
                }
                .part(range)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let flat = parts[0].knots.flat().to_vec();
        let lines: Vec<_> = parts.iter().map(Spline::hom).collect();
        Ok(self.with_lines(dir, &flat, &lines))
    }

    /// The surface cut along `dir` at `t` into two pieces, clamped in that
    /// direction. Fails like [`super::NurbsCurve::split`].
    pub fn split(&self, dir: Direction, t: f64) -> Result<(Self, Self), Error> {
        let kv = &self.knots[dir as usize];
        check_split(t, kv.domain())?;
        let halves: Vec<_> = self
            .lines(dir)
            .iter()
            .map(|l| {
                let (flat, hom) = clamp(kv, l);
                split_at(&flat, kv.degree(), &hom, t)
            })
            .collect();
        let half = |k: usize| {
            let lines: Vec<_> = halves.iter().map(|h| h[k].1.clone()).collect();
            self.with_lines(dir, &halves[0][k].0, &lines)
        };
        Ok((half(0), half(1)))
    }

    /// The same surface carried on past each clamped end of its domain
    /// along `dir` by `margins` (exactly its end pieces' polynomials,
    /// extrapolated; the same surface over its own domain). `None` for a
    /// periodic direction, or where an extrapolated weight isn't positive.
    pub(crate) fn extended(&self, dir: Direction, margins: [f64; 2]) -> Option<Self> {
        let kv = &self.knots[dir as usize];
        if kv.is_periodic() {
            return None;
        }
        let p = kv.degree();
        let lines = self
            .lines(dir)
            .iter()
            .map(|l| {
                let (flat, hom) = clamp(kv, l);
                extend_flat(&flat, p, &hom, margins)
            })
            .collect::<Option<Vec<_>>>()?;
        let new: Vec<_> = lines.iter().map(|(_, h)| h.clone()).collect();
        Some(self.with_lines(dir, &lines[0].0, &new))
    }

    /// The surface moved by a rigid transform; see
    /// [`super::NurbsCurve::transformed`].
    pub fn transformed(&self, r: &Rigid) -> Self {
        self.mapped(|p| r.apply_point(p))
    }

    /// The surface with every control point moved by `f`; see
    /// [`super::NurbsCurve::mapped`].
    pub(crate) fn mapped(&self, f: impl Fn(Point3) -> Point3) -> Self {
        Self {
            knots: self.knots.clone(),
            points: self
                .points
                .iter()
                .map(|&p| f(Point3::ORIGIN + p).to_vector())
                .collect(),
            weights: self.weights.clone(),
            patches: OnceLock::new(),
            prep: OnceLock::new(),
            spans: OnceLock::new(),
            id: next_id(),
        }
    }

    /// The nearest point of the surface to `p`: within
    /// [`crate::tol::LINEAR_RESOLUTION`] of the true global minimum. Of
    /// minima that close to each other the lowest `(u, v)` wins; periodic
    /// parameters are in `[start, start + period)`.
    ///
    /// A projection is a function of the surface and the point alone, so
    /// it is kept in a process-wide table by the surface's id and the
    /// point's bits ([`projected`]): healing projects the same edge
    /// samples onto a face several times (its gaps, its pcurve's gap and
    /// fit), half of the Voron Switchwire Stealthburner's 134,709 (#551).
    /// A kept projection is the one made, so the same bits.
    pub fn project(&self, p: Point3) -> Projection<(f64, f64), Point3> {
        projected(self.id, p, || {
            let feet = self.minima(p.to_vector(), true);
            let (param, v, distance) = nearest(&feet);
            Projection {
                param,
                point: Point3::ORIGIN + v,
                distance,
            }
        })
    }

    /// The distance from `p` to the surface: [`NurbsSurface::project`]'s.
    pub fn distance(&self, p: Point3) -> f64 {
        self.project(p).distance
    }

    /// Every local minimum of the distance from `p`, sorted by `(u, v)`:
    /// interior stationary points that are minima, and points of the
    /// clamped boundary where moving inward doesn't bring the surface
    /// closer. Where the distance is constant along a direction over a
    /// whole Bézier patch, one edge of the patch stands for it.
    pub fn local_minima(&self, p: Point3) -> Vec<Projection<(f64, f64), Point3>> {
        self.minima(p.to_vector(), false)
            .into_iter()
            .map(|(param, v, distance)| Projection {
                param,
                point: Point3::ORIGIN + v,
                distance,
            })
            .collect()
    }

    /// What every projection onto the surface reads, built once.
    pub(crate) fn prep(&self) -> &super::project_surface::Prep {
        self.prep
            .get_or_init(|| Box::new(super::project_surface::Prep::of(self)))
    }

    /// The patches' spans along `u` and along `v`, ascending: patch `(a,
    /// b)` is `patches()[a * spans[1].len() + b]`, over `spans[0][a]` and
    /// `spans[1][b]`. Built once.
    pub(crate) fn patch_spans(&self) -> &[Box<[[f64; 2]]>; 2] {
        self.spans.get_or_init(|| {
            let patches = self.patches();
            let first = patches[0].range[0];
            let across = patches.iter().take_while(|p| p.range[0] == first).count();
            let u = patches.iter().step_by(across).map(|p| p.range[0]).collect();
            let v = patches[..across].iter().map(|p| p.range[1]).collect();
            [u, v]
        })
    }

    /// The patches whose spans meet one of `cu` along `u` and one of `cv`
    /// along `v` (touching counts), in ascending order: every patch a box
    /// clipped to those ranges can reach, so a loop over the patches
    /// testing each against the box needn't visit the rest (on a spline of
    /// many spans, each test visited them all, #551).
    pub(crate) fn patches_meeting(&self, cu: &[[f64; 2]], cv: &[[f64; 2]]) -> Vec<usize> {
        // A range that isn't a number meets every patch, as `local`
        // finds it.
        if cu.iter().chain(cv).flatten().any(|x| x.is_nan()) {
            return (0..self.patches().len()).collect();
        }
        let [su, sv] = self.patch_spans();
        let near = |spans: &[[f64; 2]], ranges: &[[f64; 2]]| {
            let mut out: Vec<usize> = Vec::new();
            for &[a, b] in ranges {
                // Spans with `r1 >= a` and `r0 <= b`, as `local` takes them.
                let lo = spans.partition_point(|r| r[1] < a);
                let hi = spans.partition_point(|r| r[0] <= b);
                out.extend(lo..hi.max(lo));
            }
            out.sort_unstable();
            out.dedup();
            out
        };
        let (us, vs) = (near(su, cu), near(sv, cv));
        let across = sv.len();
        let mut out = Vec::with_capacity(us.len() * vs.len());
        for &a in &us {
            out.extend(vs.iter().map(|&b| a * across + b));
        }
        out
    }

    /// The one patch [`Self::patches_meeting`] gives, when it gives one
    /// and the ranges are one each way, without allocating; `None`
    /// otherwise (ask `patches_meeting`).
    pub(crate) fn patch_meeting(&self, cu: &[[f64; 2]], cv: &[[f64; 2]]) -> Option<usize> {
        let (&[[a0, b0]], &[[a1, b1]]) = (cu, cv) else {
            return None;
        };
        if [a0, b0, a1, b1].iter().any(|x| x.is_nan()) {
            return None;
        }
        let [su, sv] = self.patch_spans();
        let one = |spans: &[[f64; 2]], a: f64, b: f64| {
            let lo = spans.partition_point(|r| r[1] < a);
            let hi = spans.partition_point(|r| r[0] <= b);
            (hi == lo + 1).then_some(lo)
        };
        Some(one(su, a0, b0)? * sv.len() + one(sv, a1, b1)?)
    }

    /// The Bézier patches, row-major over the spans, built once.
    pub(crate) fn patches(&self) -> &[BezierPatch] {
        self.patches.get_or_init(|| {
            #[cfg(test)]
            PATCHES_CUT.with(|c| c.set(c.get() + 1));
            let hom: Vec<_> = self
                .points
                .iter()
                .zip(self.weights.iter())
                .map(|(&p, &w)| Hom { p, w })
                .collect();
            patches(&self.knots, self.counts(), &hom).into()
        })
    }

    /// A box holding the surface over its domain: the union of the
    /// control-hull boxes of its Bézier patches.
    pub fn bounds(&self) -> Box3 {
        let patches = self.patches();
        patches
            .iter()
            .map(BezierPatch::bounds)
            .fold(patches[0].bounds(), |a, b| a.union(&b))
    }
}

#[cfg(test)]
thread_local! {
    /// How many times a surface was cut into patches on this thread.
    pub(crate) static PATCHES_CUT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::NurbsError;
    use core::f64::consts::FRAC_1_SQRT_2;

    fn close(a: Vector3, b: Vector3, tol: f64) -> bool {
        (a - b).length() <= tol
    }

    fn line(n: usize) -> KnotVector {
        let mut mults = vec![1; n];
        mults[0] = 2;
        mults[n - 1] = 2;
        let knots: Vec<f64> = (0..n).map(|i| i as f64).collect();
        KnotVector::clamped(1, &knots, &mults).unwrap()
    }

    #[test]
    fn parts_of_periodic_surfaces_start_where_asked() {
        use crate::geom::{Frame, Surface, Torus};
        use core::f64::consts::TAU;
        let torus = Surface::Torus(Torus::new(Frame::WORLD, 3.0, 1.0).unwrap());
        let (n, _) = torus.to_nurbs(torus.domain()).unwrap();
        // A whole turn from 2 rad, and from -1 rad (moved into the domain).
        for (from, start) in [(2.0, 2.0), (-1.0, TAU - 1.0)] {
            let p = n.part(Direction::U, [from, from + TAU]).unwrap();
            assert!(!p.knots()[0].is_periodic());
            assert!(p.knots()[1].is_periodic());
            let [a, b] = p.domain()[0];
            assert!((a - start).abs() < 1e-14 && (b - start - TAU).abs() < 1e-13);
            for (u, v) in [(a, 0.3), (a + 1.0, 2.0), (b, 5.0)] {
                assert!(close(
                    p.point(u, v).to_vector(),
                    n.point(u, v).to_vector(),
                    1e-14
                ));
            }
        }
        // A clamped direction cut inside its domain.
        let q = n.part(Direction::U, [0.5, 1.5]).unwrap();
        let q = q.part(Direction::V, [1.0, 2.0]).unwrap();
        assert_eq!(q.domain(), [[0.5, 1.5], [1.0, 2.0]]);
        assert!(close(
            q.point(1.0, 1.5).to_vector(),
            n.point(1.0, 1.5).to_vector(),
            1e-14
        ));
        assert!(q.part(Direction::U, [0.0, 1.0]).is_err());
    }

    #[test]
    fn iso_curves_are_the_surfaces_parameter_lines() {
        use crate::geom::{Frame, Surface, Torus};
        let frame = Frame::new(
            Point3::new(1.0, -2.0, 0.5),
            Vector3::new(0.2, 0.3, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap();
        let torus = Surface::Torus(Torus::new(frame, 3.0, 1.0).unwrap());
        let (n, _) = torus.to_nurbs(torus.domain()).unwrap();
        for t in [0.0, 0.7, 2.0, 5.9, 7.1] {
            let u = n.iso(Direction::U, t).unwrap();
            let v = n.iso(Direction::V, t).unwrap();
            assert_eq!(u.period(), n.periods().1);
            for s in [0.0, 0.3, 1.9, 4.4] {
                assert!(close(
                    u.point(s).to_vector(),
                    n.point(t, s).to_vector(),
                    1e-14
                ));
                assert!(close(
                    v.point(s).to_vector(),
                    n.point(s, t).to_vector(),
                    1e-14
                ));
            }
        }
        // A clamped direction keeps its ends.
        let p = NurbsSurface::new(
            [line(3), line(2)],
            (0..6)
                .map(|i| Point3::new(i as f64, (i * i) as f64, 1.0))
                .collect(),
            Some(vec![1.0, 2.0, 1.0, 0.5, 1.0, 3.0]),
        )
        .unwrap();
        let c = p.iso(Direction::V, 0.25).unwrap();
        assert_eq!(c.domain(), [0.0, 2.0]);
        for s in [0.0, 0.6, 1.5, 2.0] {
            assert!(close(
                c.point(s).to_vector(),
                p.point(s, 0.25).to_vector(),
                1e-14
            ));
        }
    }

    #[test]
    fn a_bilinear_patch() {
        let p = [
            Vector3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(1.0, 0.0, 1.0),
            Vector3::new(1.0, 1.0, 0.0),
        ];
        let s = NurbsSurface::new(
            [line(2), line(2)],
            p.iter().map(|v| Point3::ORIGIN + *v).collect(),
            None,
        )
        .unwrap();
        assert_eq!(s.degrees(), [1, 1]);
        assert_eq!(s.counts(), [2, 2]);
        assert_eq!(s.domain(), [[0.0, 1.0], [0.0, 1.0]]);
        assert_eq!(s.periods(), (None, None));
        assert_eq!(s.control_point(1, 0), Point3::new(1.0, 0.0, 1.0));
        assert_eq!(s.control_points().count(), 4);
        assert_eq!(s.weights(), [1.0; 4]);
        let (u, v) = (0.25, 0.5);
        let expect = p[0] * ((1.0 - u) * (1.0 - v))
            + p[1] * ((1.0 - u) * v)
            + p[2] * (u * (1.0 - v))
            + p[3] * (u * v);
        let e = s.eval(u, v);
        assert!(close(e.point.to_vector(), expect, 1e-16));
        assert_eq!(e.point, s.point(u, v));
        let twist = p[0] - p[1] - p[2] + p[3];
        assert!(close(e.duv, twist, 1e-15));
        assert_eq!((e.duu, e.dvv), (Vector3::ZERO, Vector3::ZERO));
        assert!(close(
            e.du,
            (p[2] - p[0]) * (1.0 - v) + (p[3] - p[1]) * v,
            1e-15
        ));
    }

    /// A quarter of a cylinder of radius 2 and height 3 about z: an exact
    /// rational quadratic in u, linear in v.
    fn quarter_cylinder() -> NurbsSurface {
        let ku = KnotVector::clamped(2, &[0.0, 1.0], &[3, 3]).unwrap();
        let corner = [(2.0, 0.0), (2.0, 2.0), (0.0, 2.0)];
        let mut points = Vec::new();
        let mut weights = Vec::new();
        for (i, &(x, y)) in corner.iter().enumerate() {
            for z in [0.0, 3.0] {
                points.push(Point3::new(x, y, z));
                weights.push(if i == 1 { FRAC_1_SQRT_2 } else { 1.0 });
            }
        }
        NurbsSurface::new([ku, line(2)], points, Some(weights)).unwrap()
    }

    #[test]
    fn an_exact_quarter_cylinder() {
        let s = quarter_cylinder();
        for i in 0..=8 {
            for j in 0..=4 {
                let (u, v) = (f64::from(i) / 8.0, f64::from(j) / 4.0);
                let e = s.eval(u, v);
                let p = e.point;
                assert!((crate::math::hypot(p.x, p.y) - 2.0).abs() <= 1e-15);
                assert!((p.z - 3.0 * v).abs() <= 1e-15);
                // du is horizontal and tangent to the circle; dv is the axis.
                assert!(e.du.z.abs() <= 1e-15);
                assert!(e.du.dot(Vector3::new(p.x, p.y, 0.0)).abs() <= 1e-14);
                assert!(close(e.dv, Vector3::new(0.0, 0.0, 3.0), 1e-15));
            }
        }
    }

    /// `point` and `eval_first` are `eval`'s point and first derivatives
    /// bit for bit (#308): degrees 1 to 9, rational and not, periodic and
    /// clamped, at parameters across the domain and on knots.
    #[test]
    fn lower_orders_are_evals_bits() {
        let mut x: u64 = 0x308_e7a1;
        let mut unit = || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 11) as f64 / (1u64 << 53) as f64
        };
        for case in 0..40 {
            let knots: [KnotVector; 2] = core::array::from_fn(|_| {
                let p = 1 + (case % 9);
                let ks = [0.0, 0.4 + unit(), 1.7 + unit(), 3.0];
                KnotVector::clamped(p, &ks, &[p + 1, 1, p.min(2), p + 1]).unwrap()
            });
            let n = knots[0].control_count() * knots[1].control_count();
            let points = (0..n)
                .map(|_| Point3::new(unit() - 0.5, 2.0 * unit(), 1e-3 * unit()))
                .collect();
            let weights = (case % 2 == 0).then(|| (0..n).map(|_| 0.3 + 2.0 * unit()).collect());
            let s = NurbsSurface::new(knots, points, weights).unwrap();
            let [du, dv] = s.domain();
            let mut uvs: Vec<(f64, f64)> = (0..60)
                .map(|_| {
                    (
                        du[0] + (du[1] - du[0]) * unit(),
                        dv[0] + (dv[1] - dv[0]) * unit(),
                    )
                })
                .collect();
            uvs.extend([
                (du[0], dv[0]),
                (du[1], dv[1]),
                (s.knots[0].knots()[1], dv[0]),
            ]);
            let bits = |v: Vector3| [v.x.to_bits(), v.y.to_bits(), v.z.to_bits()];
            for (u, v) in uvs {
                let e = s.eval(u, v);
                let (p, su, sv) = s.eval_first(u, v);
                assert_eq!(
                    bits(p.to_vector()),
                    bits(e.point.to_vector()),
                    "{case} at ({u}, {v})"
                );
                assert_eq!(bits(su), bits(e.du), "{case} at ({u}, {v})");
                assert_eq!(bits(sv), bits(e.dv), "{case} at ({u}, {v})");
                assert_eq!(bits(s.point(u, v).to_vector()), bits(e.point.to_vector()));
            }
        }
    }

    #[test]
    fn rational_derivatives_match_finite_differences() {
        let ku = KnotVector::clamped(3, &[0.0, 0.5, 2.0], &[4, 1, 4]).unwrap();
        let kv = KnotVector::clamped(2, &[0.0, 1.0, 1.5, 3.0], &[3, 1, 2, 3]).unwrap();
        let (nu, nv) = (ku.control_count(), kv.control_count());
        let mut points = Vec::new();
        let mut weights = Vec::new();
        for i in 0..nu {
            for j in 0..nv {
                let (x, y) = (i as f64, j as f64);
                points.push(Point3::new(x, y, ((x * 1.7 + y * 0.9) % 2.0) - 1.0));
                weights.push(0.5 + ((i * 7 + j * 3) % 5) as f64 * 0.3);
            }
        }
        let s = NurbsSurface::new([ku, kv], points, Some(weights)).unwrap();
        let h = 1e-5;
        for (u, v) in [(0.1, 0.2), (0.6, 1.2), (1.9, 2.9), (1.0, 0.5)] {
            let e = s.eval(u, v);
            let p = |a: f64, b: f64| s.point(u + a, v + b);
            let m = p(0.0, 0.0);
            let tol1 = |d: Vector3| 1e-7 * d.length().max(1.0);
            let tol2 = |d: Vector3| 1e-3 * d.length().max(1.0);
            assert!(close(
                e.du,
                (p(h, 0.0) - p(-h, 0.0)) / (2.0 * h),
                tol1(e.du)
            ));
            assert!(close(
                e.dv,
                (p(0.0, h) - p(0.0, -h)) / (2.0 * h),
                tol1(e.dv)
            ));
            let second = |a: Point3, b: Point3| ((a - m) + (b - m)) / (h * h);
            assert!(close(e.duu, second(p(h, 0.0), p(-h, 0.0)), tol2(e.duu)));
            assert!(close(e.dvv, second(p(0.0, h), p(0.0, -h)), tol2(e.dvv)));
            let cross = ((p(h, h) - p(h, -h)) - (p(-h, h) - p(-h, -h))) / (4.0 * h * h);
            assert!(close(e.duv, cross, tol2(e.duv)), "({u}, {v})");
        }
    }

    #[test]
    fn periodic_in_u() {
        // A tube: a uniform periodic quadratic around a square, swept along z.
        let ku = KnotVector::periodic(2, &[0.0, 1.0, 2.0, 3.0, 4.0], &[1, 1, 1, 1, 1]).unwrap();
        let ring = [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)];
        let mut points = Vec::new();
        for &(x, y) in &ring {
            for z in [0.0, 2.0] {
                points.push(Point3::new(x, y, z));
            }
        }
        let s = NurbsSurface::new([ku, line(2)], points, None).unwrap();
        assert_eq!(s.periods(), (Some(4.0), None));
        for (u, v) in [(0.0, 0.0), (0.7, 0.3), (3.9, 1.0)] {
            let (a, b) = (s.eval(u, v), s.eval(u + 4.0, v));
            assert!(a.point.distance(b.point) <= 1e-15);
            assert!(close(a.du, b.du, 1e-14) && close(a.duu, b.duu, 1e-13));
        }
    }

    /// The triangle (1,0,0), (0,1,0), (0,0,1) as a bilinear patch whose
    /// `v = 1` row collapses to the last corner: a pole.
    fn pole() -> NurbsSurface {
        let points = vec![
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(0.0, 0.0, 1.0),
            Point3::new(0.0, 1.0, 0.0),
            Point3::new(0.0, 0.0, 1.0),
        ];
        NurbsSurface::new([line(2), line(2)], points, None).unwrap()
    }

    #[test]
    fn the_normal_at_a_pole_is_the_limit() {
        let s = pole();
        let n = 1.0 / 3.0f64.sqrt();
        let expect = Vector3::new(n, n, n);
        assert_eq!(s.eval(0.5, 1.0).normal(), None);
        for u in [0.0, 0.3, 1.0] {
            assert!(
                close(s.normal(u, 1.0).unwrap().get(), expect, 1e-15),
                "u={u}"
            );
            assert!(
                close(s.normal(u, 0.5).unwrap().get(), expect, 1e-15),
                "u={u}"
            );
        }
        assert_eq!(s.principal_curvatures(0.5, 1.0), None);
        let k = s.principal_curvatures(0.5, 0.5).unwrap();
        assert_eq!((k.k1, k.k2), (0.0, 0.0));
    }

    #[test]
    fn normals_do_not_depend_on_the_parameter_scale() {
        let k = KnotVector::clamped(1, &[0.0, 1e9], &[2, 2]).unwrap();
        let points = vec![
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(0.0, 1.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(1.0, 1.0, 0.0),
        ];
        let s = NurbsSurface::new([k.clone(), k], points, None).unwrap();
        assert_eq!(s.normal(5e8, 5e8), Some(crate::geom::UnitVector3::Z));
    }

    fn wavy() -> NurbsSurface {
        let ku = KnotVector::clamped(3, &[0.0, 0.5, 2.0], &[4, 1, 4]).unwrap();
        let kv = KnotVector::periodic(2, &[0.0, 1.0, 1.5, 3.0], &[1, 2, 1, 1]).unwrap();
        let (nu, nv) = (ku.control_count(), kv.control_count());
        let mut points = Vec::new();
        let mut weights = Vec::new();
        for i in 0..nu {
            for j in 0..nv {
                let (x, y) = (i as f64, j as f64);
                points.push(Point3::new(x, y, ((x * 1.7 + y * 0.9) % 2.0) - 1.0));
                weights.push(0.5 + ((i * 7 + j * 3) % 5) as f64 * 0.3);
            }
        }
        NurbsSurface::new([ku, kv], points, Some(weights)).unwrap()
    }

    /// The two surfaces agree on a 21 × 21 grid over `[u0, u1] × [v0, v1]`.
    fn same_shape(a: &NurbsSurface, b: &NurbsSurface, [[u0, u1], [v0, v1]]: [[f64; 2]; 2]) -> bool {
        (0..=20).all(|i| {
            (0..=20).all(|j| {
                let u = u0 + (u1 - u0) * f64::from(i) / 20.0;
                let v = v0 + (v1 - v0) * f64::from(j) / 20.0;
                a.point(u, v).distance(b.point(u, v)) <= 1e-14
            })
        })
    }

    #[test]
    fn clamping_keeps_the_shape() {
        let s = wavy();
        let c = s.to_clamped();
        assert_eq!(s.periods(), (None, Some(3.0)));
        assert_eq!(c.periods(), (None, None));
        assert_eq!(c.domain(), s.domain());
        assert!(same_shape(&s, &c, s.domain()));
    }

    #[test]
    fn refining_in_either_direction_keeps_the_shape() {
        let s = wavy();
        let u = s.refine(Direction::U, &[0.25, 1.0, 1.0]).unwrap();
        assert_eq!(u.knots()[0].knots(), [0.0, 0.25, 0.5, 1.0, 2.0]);
        assert_eq!(u.counts(), [s.counts()[0] + 3, s.counts()[1]]);
        assert_eq!(u.periods(), s.periods());
        assert!(same_shape(&s, &u, s.domain()));
        let v = s.refine(Direction::V, &[2.0]).unwrap();
        assert_eq!(v.periods(), (None, None));
        assert!(same_shape(&s, &v, s.domain()));
        assert_eq!(
            s.refine(Direction::V, &[3.0]),
            Err(Error::InvalidNurbs(NurbsError::KnotOrder))
        );
    }

    #[test]
    fn splitting_in_either_direction() {
        let s = wavy();
        let (a, b) = s.split(Direction::U, 0.7).unwrap();
        assert_eq!(a.domain(), [[0.0, 0.7], [0.0, 3.0]]);
        assert_eq!(b.domain(), [[0.7, 2.0], [0.0, 3.0]]);
        assert!(same_shape(&s, &a, a.domain()));
        assert!(same_shape(&s, &b, b.domain()));
        let (a, b) = s.split(Direction::V, 1.5).unwrap();
        assert!(same_shape(&s, &a, a.domain()));
        assert!(same_shape(&s, &b, b.domain()));
        assert_eq!(
            s.split(Direction::U, 2.0),
            Err(Error::InvalidNurbs(NurbsError::ShortDomain))
        );
    }

    #[test]
    fn rejections() {
        let p = |x: f64| Point3::new(x, 0.0, 0.0);
        let four = || vec![p(0.0), p(1.0), p(2.0), p(3.0)];
        let invalid = |e| Err(Error::InvalidNurbs(e));
        assert_eq!(
            NurbsSurface::new([line(2), line(2)], four()[..3].to_vec(), None),
            invalid(NurbsError::ControlCount)
        );
        assert_eq!(
            NurbsSurface::new([line(2), line(2)], four(), Some(vec![1.0, 1.0, -1.0, 1.0])),
            invalid(NurbsError::Weight)
        );
        let mut far = four();
        far[3] = p(-501.0);
        assert_eq!(
            NurbsSurface::new([line(2), line(2)], far, None),
            Err(Error::OutsideSizeBox)
        );
    }
}

/// A projection's key: the surface's id and the point's bits.
type Key = (u64, [u64; 3]);

type Projected = Projection<(f64, f64), Point3>;

/// Shards of the projections table, by a mix of the key.
const SHARDS: usize = 16;

/// The most projections a shard's young generation holds (about 80 bytes
/// each, so the table holds at most about 40 MiB).
const YOUNG: usize = 16_384;

/// A shard's projections in two generations, as the Taylor cells' table
/// keeps its cells: `young` takes what is made or found in `old`; when
/// `young` is full it becomes `old` and the old one goes. Which
/// projections are kept changes no result, only how often one is made.
#[derive(Default)]
struct Shard {
    young: HashMap<Key, Projected>,
    old: HashMap<Key, Projected>,
}

impl Shard {
    fn keep(&mut self, key: Key, value: Projected) {
        if self.young.len() >= YOUNG {
            self.old = core::mem::take(&mut self.young);
        }
        self.young.insert(key, value);
    }
}

static TABLE: LazyLock<[Mutex<Shard>; SHARDS]> =
    LazyLock::new(|| core::array::from_fn(|_| Mutex::new(Shard::default())));

/// Surface `id`'s projection of `p`, from the table, or made by `make` and
/// kept there.
fn projected(id: u64, p: Point3, make: impl FnOnce() -> Projected) -> Projected {
    let key = (id, [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]);
    let mix = (key.0 ^ key.1[0] ^ key.1[1].rotate_left(21) ^ key.1[2].rotate_left(42))
        .wrapping_mul(0x9e37_79b9_7f4a_7c15);
    let shard = &TABLE[(mix >> 60) as usize % SHARDS];
    {
        let mut s = shard.lock().expect("unpoisoned");
        if let Some(&x) = s.young.get(&key) {
            return x;
        }
        if let Some(x) = s.old.remove(&key) {
            s.keep(key, x);
            return x;
        }
    }
    let made = make();
    shard.lock().expect("unpoisoned").keep(key, made);
    made
}
