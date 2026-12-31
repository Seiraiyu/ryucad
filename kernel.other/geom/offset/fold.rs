//! An offset's folds (ryukei 31.D, #1720): the curves on its base where
//! one principal factor `1 − d κ` changes sign, so that the offset turns
//! over there and meets itself in a cuspidal edge.
//!
//! The fold is the zero set of `G = det M`, `M = √a I − d II'` (17.A's
//! certificate matrix, [`super::decide`]): by Sylvester's law of inertia
//! its sign is the product of the principal factors' signs. It is traced
//! in floating point from seeds (the cells [`super::Offset`]'s certificate
//! leaves unsettled at its depth), by a tangent predictor and a Newton
//! corrector, and fitted as a cubic Hermite pcurve. Nothing is decided
//! here: the fold's position is a place to split a face, and the ways on
//! either side of it are certified by [`super::Offset::part_new`], which
//! accepts an unsettled cell only where it meets a fold's tube
//! ([`near`]). The fold's exact position never reaches a result (the
//! global offset drops every piece beside it, and refuses where it
//! wouldn't).

use super::Cell;
use crate::Error;
use crate::geom::{KnotVector, NurbsCurve2, Point2, Surface, Vector2};
use crate::math;
use crate::work::Meter;

/// The most steps one fold may take, and the most every fold of one
/// offset may take together.
const MAX_STEPS: usize = 1 << 14;

/// The most halvings of a step before the trace gives up.
const MAX_HALVINGS: u32 = 30;

/// Newton's iterations onto `G = 0`.
const NEWTON: usize = 40;

/// The steps a fold is traced in, as shares of the domain's widths.
const STEP_SHARE: f64 = 1.0 / 128.0;

/// The most a tangent may turn in one step, in radians.
const MAX_TURN: f64 = 0.15;

/// A fold traced on the base: its pcurve (in the base's parameters, moved
/// by whole periods to follow itself), whether it closes, how far in
/// parameters the fit may lie from the traced points (each way), and the
/// steps it took.
#[derive(Clone, Debug)]
pub(crate) struct Fold {
    pub(crate) pcurve: NurbsCurve2,
    pub(crate) closed: bool,
    pub(crate) tube: [f64; 2],
    pub(crate) steps: usize,
}

impl Fold {
    /// The fold on a mirrored base whose parameters map by `flip`.
    pub(crate) fn flipped(&self, flip: crate::geom::ParamFlip) -> Option<Fold> {
        use crate::geom::ParamFlip;
        let (pcurve, tube) = match flip {
            ParamFlip::Kept => (self.pcurve.clone(), self.tube),
            ParamFlip::U(at) => (
                self.pcurve.mapped(|p| Point2::new(at - p.x, p.y)),
                self.tube,
            ),
            ParamFlip::V(at) => (
                self.pcurve.mapped(|p| Point2::new(p.x, at - p.y)),
                self.tube,
            ),
        };
        Some(Fold {
            pcurve,
            closed: self.closed,
            tube,
            steps: self.steps,
        })
    }
}

/// What the trace reads the base through.
struct Field<'a> {
    base: &'a Surface,
    distance: f64,
    domain: Cell,
    whole: Cell,
    periods: [Option<f64>; 2],
    /// Finite differences' steps.
    h: [f64; 2],
    /// Where set, the field is the least principal factor `1 − d κ` less
    /// this: its zero set runs beside the fold on its regular side
    /// ([`trace_beside`]).
    level: Option<f64>,
}

impl Field<'_> {
    /// `(u, v)` moved by whole periods into the base's domain.
    fn wrapped(&self, p: Point2) -> [f64; 2] {
        let mut x = [p.x, p.y];
        for ((x, per), whole) in x.iter_mut().zip(self.periods).zip(self.whole) {
            if let Some(per) = per {
                *x = whole[0] + (*x - whole[0]).rem_euclid(per);
            }
        }
        x
    }

    /// `G` at a point, scaled by the size of `M`'s entries so that its
    /// magnitude doesn't depend on the base's speed; `None` without a
    /// normal there.
    fn g(&self, p: Point2) -> Option<f64> {
        let [u, v] = self.wrapped(p);
        let d = crate::geom::sheet::Sheet::of(self.base).jets3_at(u, v)?;
        let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let (su, sv) = (d[1], d[2]);
        let w = [
            su[1] * sv[2] - su[2] * sv[1],
            su[2] * sv[0] - su[0] * sv[2],
            su[0] * sv[1] - su[1] * sv[0],
        ];
        let a = dot(w, w);
        if !(a > 0.0 && a.is_finite()) {
            return None;
        }
        let root = math::sqrt(a);
        let (e, f, g) = (dot(su, su), dot(su, sv), dot(sv, sv));
        let (l, m, n) = (dot(d[3], w), dot(d[4], w), dot(d[5], w));
        let k = self.distance;
        let (m11, m12, m22) = (root * e - k * l, root * f - k * m, root * g - k * n);
        let scale = root * (e + g) + k.abs() * (l.abs() + 2.0 * m.abs() + n.abs());
        let det = m11 * m22 - m12 * m12;
        let out = det / (scale * scale);
        out.is_finite().then_some(out)
    }

    /// The least principal factor `1 − d κ` at a point, from the
    /// fundamental forms; `None` without a normal there.
    fn least_factor(&self, p: Point2) -> Option<f64> {
        let [u, v] = self.wrapped(p);
        let d = crate::geom::sheet::Sheet::of(self.base).jets3_at(u, v)?;
        let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let (su, sv) = (d[1], d[2]);
        let w = [
            su[1] * sv[2] - su[2] * sv[1],
            su[2] * sv[0] - su[0] * sv[2],
            su[0] * sv[1] - su[1] * sv[0],
        ];
        let a = dot(w, w);
        if !(a > 0.0 && a.is_finite()) {
            return None;
        }
        let root = math::sqrt(a);
        let (e, f, g) = (dot(su, su), dot(su, sv), dot(sv, sv));
        let (l, m, n) = (
            dot(d[3], w) / root,
            dot(d[4], w) / root,
            dot(d[5], w) / root,
        );
        let mean = (e * n - 2.0 * f * m + g * l) / (2.0 * a);
        let gauss = (l * n - m * m) / a;
        let disc = math::sqrt((mean * mean - gauss).max(0.0));
        let k = self.distance;
        let out = (1.0 - k * (mean + disc)).min(1.0 - k * (mean - disc));
        out.is_finite().then_some(out)
    }

    /// The field traced: `G`, or the least factor less the level.
    fn value(&self, p: Point2) -> Option<f64> {
        match self.level {
            None => self.g(p),
            Some(e) => Some(self.least_factor(p)? - e),
        }
    }

    /// The field and its gradient, by central differences.
    fn grad(&self, p: Point2) -> Option<(f64, Vector2)> {
        let g = self.value(p)?;
        let du = (self.value(Point2::new(p.x + self.h[0], p.y))?
            - self.value(Point2::new(p.x - self.h[0], p.y))?)
            / (2.0 * self.h[0]);
        let dv = (self.value(Point2::new(p.x, p.y + self.h[1]))?
            - self.value(Point2::new(p.x, p.y - self.h[1]))?)
            / (2.0 * self.h[1]);
        let d = Vector2::new(du, dv);
        (d.x.is_finite() && d.y.is_finite()).then_some((g, d))
    }

    /// Newton's method onto `G = 0` along `∇G`; `None` where it doesn't
    /// settle.
    fn newton(&self, mut q: Point2) -> Option<Point2> {
        let size = self.h[0].max(self.h[1]) * 1e-6;
        for _ in 0..NEWTON {
            let (g, d) = self.grad(q)?;
            let g2 = d.x * d.x + d.y * d.y;
            if !(g2 > 0.0 && g2.is_finite()) {
                return None;
            }
            let step = d * (-g / g2);
            q = q + step;
            if step.length() <= size {
                return Some(q);
            }
        }
        None
    }

    /// Newton's method onto `G = 0` along one parameter, the other held:
    /// a fold's end on the domain's side.
    fn newton_along(&self, mut q: Point2, k: usize) -> Option<Point2> {
        let size = self.h[k] * 1e-6;
        for _ in 0..NEWTON {
            let (g, d) = self.grad(q)?;
            let dk = if k == 0 { d.x } else { d.y };
            if !(dk != 0.0 && dk.is_finite()) {
                return None;
            }
            let step = -g / dk;
            if k == 0 {
                q.x += step;
            } else {
                q.y += step;
            }
            if step.abs() <= size {
                return Some(q);
            }
        }
        None
    }

    /// The unit tangent at `p`, square to `∇G` (scaled by the domain's
    /// widths, so a step is a share of each), the way of `along`.
    fn tangent(&self, p: Point2, along: Option<Vector2>) -> Option<Vector2> {
        let (_, d) = self.grad(p)?;
        let t = Vector2::new(-d.y, d.x);
        let len = t.length();
        if !(len > 0.0 && len.is_finite()) {
            return None;
        }
        let t = t / len;
        Some(match along {
            Some(a) if t.dot(a) < 0.0 => -t,
            _ => t,
        })
    }

    /// Whether `p` lies in the domain, in each direction that isn't a
    /// whole period.
    fn inside(&self, p: Point2) -> bool {
        let x = [p.x, p.y];
        (0..2).all(|k| self.free(k) || (self.domain[k][0] <= x[k] && x[k] <= self.domain[k][1]))
    }

    /// Whether direction `k` runs a whole period, so a trace may cross
    /// its ends.
    fn free(&self, k: usize) -> bool {
        self.periods[k].is_some_and(|p| self.domain[k][1] - self.domain[k][0] >= p)
    }

    /// Where the segment from `a` (inside) to `b` (outside) leaves the
    /// domain, moved onto `G = 0` along that side.
    fn exit(&self, a: Point2, b: Point2) -> Option<Point2> {
        let (x0, x1) = ([a.x, a.y], [b.x, b.y]);
        let mut best: Option<(f64, usize, f64)> = None;
        for k in 0..2 {
            if self.free(k) {
                continue;
            }
            for side in self.domain[k] {
                let span = x1[k] - x0[k];
                if span == 0.0 {
                    continue;
                }
                let t = (side - x0[k]) / span;
                if (0.0..=1.0).contains(&t) && best.is_none_or(|(s, _, _)| t < s) {
                    best = Some((t, k, side));
                }
            }
        }
        let (t, k, side) = best?;
        let mut q = a + (b - a) * t;
        if k == 0 {
            q.x = side;
        } else {
            q.y = side;
        }
        let q = self.newton_along(q, 1 - k)?;
        // Still on the side, between the domain's other ends.
        let o = 1 - k;
        let x = [q.x, q.y];
        (self.free(o) || (self.domain[o][0] <= x[o] && x[o] <= self.domain[o][1])).then_some(q)
    }
}

/// One way of a trace from `start`: the points after it, and whether it
/// came back to `start` (closed) rather than leaving the domain.
fn march(
    f: &Field,
    start: Point2,
    way: Vector2,
    step0: f64,
    steps: &mut usize,
    m: &Meter,
) -> Result<(Vec<Point2>, bool), Error> {
    let mut out = Vec::new();
    let mut p = start;
    let mut t = f.tangent(p, Some(way)).ok_or(Error::Degenerate)?;
    let mut h = step0;
    loop {
        m.poll().map_err(|_| Error::Cancelled)?;
        *steps += 1;
        if *steps > MAX_STEPS {
            return Err(Error::Degenerate);
        }
        let mut halvings = 0;
        let (q, tq) = loop {
            let guess = p + t * h;
            let next = f
                .newton(guess)
                .and_then(|q| f.tangent(q, Some(t)).map(|tq| (q, tq)));
            match next {
                Some((q, tq))
                    if (q - guess).length() <= h / 2.0
                        && tq.dot(t) >= math::cos(MAX_TURN)
                        && (q - p).dot(t) > 0.0 =>
                {
                    break (q, tq);
                }
                // A step that left the domain ends the trace there.
                _ if !f.inside(guess) => break (guess, t),
                _ => {
                    halvings += 1;
                    if halvings > MAX_HALVINGS {
                        return Err(Error::Degenerate);
                    }
                    h /= 2.0;
                }
            }
        };
        if !f.inside(q) {
            let e = f.exit(p, q).ok_or(Error::Degenerate)?;
            if (e - p).length() > 0.0 {
                out.push(e);
            }
            return Ok((out, false));
        }
        // Back at the start: closed.
        if out.len() >= 3 && (q - start).length() <= h {
            return Ok((out, true));
        }
        out.push(q);
        p = q;
        t = tq;
        if halvings == 0 {
            h = (h * 1.5).min(step0);
        }
    }
}

/// The folds of `base` offset by `distance` over `domain`, traced from
/// the `seeds` (cells the certificate couldn't settle): every seed's cell
/// must meet a fold's tube, or the trace fails `Degenerate`.
pub(crate) fn trace(
    base: &Surface,
    distance: f64,
    domain: Cell,
    seeds: &[Cell],
    m: &Meter,
) -> Result<Vec<Fold>, Error> {
    traced(base, distance, domain, seeds, None, m)
}

/// The curves beside the folds on their regular side where the least
/// principal factor is `level`: where a face is split, so that the
/// regular part's offset stays clear of the cuspidal edge (whose surface
/// no intersection can certify), and the strip between goes with the
/// part past the fold, which is dropped. Traced from the folds' seeds.
pub(crate) fn trace_beside(
    base: &Surface,
    distance: f64,
    domain: Cell,
    seeds: &[Cell],
    level: f64,
    m: &Meter,
) -> Result<Vec<Fold>, Error> {
    traced(base, distance, domain, seeds, Some(level), m)
}

fn traced(
    base: &Surface,
    distance: f64,
    domain: Cell,
    seeds: &[Cell],
    level: Option<f64>,
    m: &Meter,
) -> Result<Vec<Fold>, Error> {
    let (pu, pv) = base.periods();
    let width = [domain[0][1] - domain[0][0], domain[1][1] - domain[1][0]];
    let f = Field {
        base,
        distance,
        domain,
        whole: base.domain(),
        periods: [pu, pv],
        h: [width[0] * 1e-7, width[1] * 1e-7],
        level,
    };
    let step0 = width[0].min(width[1]) * STEP_SHARE;
    let mut folds: Vec<Fold> = Vec::new();
    let mut steps = 0usize;
    // A seed is settled where it meets a fold's tube, or Newton from it
    // lands on one: the certificate leaves a band of cells unsettled
    // about a fold, some cells wide where its cells are small.
    let mut settled = vec![false; seeds.len()];
    for (i, seed) in seeds.iter().enumerate() {
        m.poll().map_err(|_| Error::Cancelled)?;
        if folds.iter().any(|g| near_one(g, *seed, &f.periods)) {
            settled[i] = true;
            continue;
        }
        let mid = Point2::new(
            (seed[0][0] + seed[0][1]) / 2.0,
            (seed[1][0] + seed[1][1]) / 2.0,
        );
        let Some(start) = f.newton(mid) else {
            continue;
        };
        // A level curve is found again from every seed of its fold.
        let at: Cell = [
            [
                start.x - (seed[0][1] - seed[0][0]),
                start.x + (seed[0][1] - seed[0][0]),
            ],
            [
                start.y - (seed[1][1] - seed[1][0]),
                start.y + (seed[1][1] - seed[1][0]),
            ],
        ];
        if folds.iter().any(|g| near_one(g, at, &f.periods)) {
            settled[i] = true;
            continue;
        }
        let t = f.tangent(start, None).ok_or(Error::Degenerate)?;
        let (ahead, closed) = march(&f, start, t, step0, &mut steps, m)?;
        let mut chain = Vec::new();
        if closed {
            chain.push(start);
            chain.extend(ahead);
            chain.push(start);
        } else {
            let (back, _) = march(&f, start, -t, step0, &mut steps, m)?;
            chain.extend(back.into_iter().rev());
            chain.push(start);
            chain.extend(ahead);
        }
        // A start on the domain's side is its own exit, a rounding apart.
        let tiny = step0 * 1e-9;
        chain.dedup_by(|b, a| (*b - *a).length() <= tiny);
        if chain.len() < 2 {
            return Err(Error::Degenerate);
        }
        // Each fold runs one way: by its first point's parameters, so a
        // trace from another seed gives the same curve.
        let first = chain[0];
        let last = chain[chain.len() - 1];
        if !closed && (last.x, last.y) < (first.x, first.y) {
            chain.reverse();
        }
        let pcurve = hermite(&f, &chain)?;
        let tube = tube(&f, &pcurve, &chain);
        folds.push(Fold {
            pcurve,
            closed,
            tube,
            steps,
        });
        settled[i] = true;
    }
    // Every seed must lie on a fold.
    if level.is_none()
        && !seeds
            .iter()
            .zip(&settled)
            .all(|(s, &k)| k || folds.iter().any(|g| near_one(g, *s, &f.periods)))
    {
        return Err(Error::Degenerate);
    }
    // In one order, whatever the seeds' order: by each fold's first
    // point.
    folds.sort_by(|a, b| {
        let (p, q) = (
            a.pcurve.point(a.pcurve.domain()[0]),
            b.pcurve.point(b.pcurve.domain()[0]),
        );
        p.x.total_cmp(&q.x).then(p.y.total_cmp(&q.y))
    });
    Ok(folds)
}

/// A cubic Hermite spline through `pts` by chord length, each tangent
/// square to `∇G` the way of the chord there.
fn hermite(f: &Field, pts: &[Point2]) -> Result<NurbsCurve2, Error> {
    let n = pts.len();
    let mut s = vec![0.0];
    for w in pts.windows(2) {
        s.push(s[s.len() - 1] + (w[1] - w[0]).length());
    }
    let d: Vec<Vector2> = (0..n)
        .map(|i| {
            let chord = pts[(i + 1).min(n - 1)] - pts[i.saturating_sub(1)];
            let c = chord / chord.length();
            f.tangent(pts[i], Some(c)).unwrap_or(c)
        })
        .collect();
    let mut ctrl = vec![pts[0]];
    for i in 0..n - 1 {
        let h = s[i + 1] - s[i];
        ctrl.push(pts[i] + d[i] * (h / 3.0));
        ctrl.push(pts[i + 1] - d[i + 1] * (h / 3.0));
        ctrl.push(pts[i + 1]);
    }
    let mut mults = vec![3; n];
    mults[0] = 4;
    mults[n - 1] = 4;
    let kv = KnotVector::clamped(3, &s, &mults).map_err(|_| Error::Degenerate)?;
    NurbsCurve2::new(kv, ctrl, None).map_err(|_| Error::Degenerate)
}

/// How far, in each parameter, the fit may lie from the fold: twice the
/// furthest of its span's middles from where Newton's method puts them,
/// and at least the finite differences' step.
fn tube(f: &Field, pc: &NurbsCurve2, pts: &[Point2]) -> [f64; 2] {
    let k = pc.knots().knots();
    let mut out = [f.h[0] * 16.0, f.h[1] * 16.0];
    for w in k.windows(2) {
        for share in [0.25, 0.5, 0.75] {
            let q = pc.point(w[0] + (w[1] - w[0]) * share);
            let on = f.newton(q).unwrap_or(q);
            out[0] = out[0].max(2.0 * (on.x - q.x).abs());
            out[1] = out[1].max(2.0 * (on.y - q.y).abs());
        }
    }
    let _ = pts;
    out
}

/// Whether `cell`, grown by its own size each way, meets one of the
/// folds' spans grown by its tube, moving by whole periods where the
/// base has them.
/// Whether a cell the certificate leaves unsettled lies in the band about
/// a fold where `G` is too small for its enclosures (the fold of a
/// surface whose curvature changes slowly across it, as an ellipsoid's
/// at its equator): Newton's method from the cell's middle lands on one
/// of `folds`. The fold's position is traced, not certified (plan 1669,
/// departure 1); this reads the same field.
pub(crate) fn settles(
    base: &Surface,
    distance: f64,
    domain: Cell,
    folds: &[Fold],
    cell: Cell,
) -> bool {
    let (pu, pv) = base.periods();
    let width = [domain[0][1] - domain[0][0], domain[1][1] - domain[1][0]];
    let f = Field {
        base,
        distance,
        domain,
        whole: base.domain(),
        periods: [pu, pv],
        h: [width[0] * 1e-7, width[1] * 1e-7],
        level: None,
    };
    let mid = Point2::new(
        (cell[0][0] + cell[0][1]) / 2.0,
        (cell[1][0] + cell[1][1]) / 2.0,
    );
    let Some(q) = f.newton(mid) else {
        return false;
    };
    let at: Cell = [
        [
            q.x - (cell[0][1] - cell[0][0]),
            q.x + (cell[0][1] - cell[0][0]),
        ],
        [
            q.y - (cell[1][1] - cell[1][0]),
            q.y + (cell[1][1] - cell[1][0]),
        ],
    ];
    near(folds, at, &f.periods)
}

pub(crate) fn near(folds: &[Fold], cell: Cell, periods: &[Option<f64>; 2]) -> bool {
    folds.iter().any(|g| near_one(g, cell, periods))
}

fn near_one(g: &Fold, cell: Cell, periods: &[Option<f64>; 2]) -> bool {
    let grown: Cell = core::array::from_fn(|k| {
        let w = cell[k][1] - cell[k][0];
        [cell[k][0] - w - g.tube[k], cell[k][1] + w + g.tube[k]]
    });
    let k = g.pcurve.knots().knots();
    let shifts = |k: usize| -> Vec<f64> {
        match periods[k] {
            Some(p) => vec![-p, 0.0, p],
            None => vec![0.0],
        }
    };
    k.windows(2).any(|w| {
        let b = g.pcurve.clipped_bounds([w[0], w[1]]);
        shifts(0).iter().any(|&su| {
            shifts(1).iter().any(|&sv| {
                b.min().x + su <= grown[0][1]
                    && grown[0][0] <= b.max().x + su
                    && b.min().y + sv <= grown[1][1]
                    && grown[1][0] <= b.max().y + sv
            })
        })
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::geom::offset::Watch;
    use crate::geom::offset::{Offset, Pass, Want};
    use crate::geom::{Curve, Ellipse, Extrusion, Frame, NurbsSurface, Point3, Sphere, Vector3};
    use core::f64::consts::{PI, TAU};
    use std::sync::Arc;

    /// The extruded ellipse `a = 1`, `b = 0.6` along `z`, its natural
    /// normal outward.
    pub(crate) fn elliptic_tube() -> Surface {
        let e = Ellipse::new(Frame::WORLD, 1.0, 0.6).unwrap();
        let x = Extrusion::new(Curve::Ellipse(e), Vector3::new(0.0, 0.0, 1.0)).unwrap();
        Surface::Extrusion(Arc::new(x))
    }

    /// A NURBS sphere scaled to the semi-axes `(0.8, 1, 0.6)`: its poles
    /// on `z`, its long axis on `y`, away from its seam.
    pub(crate) fn ellipsoid() -> Surface {
        let s = Surface::Sphere(Sphere::new(Frame::WORLD, 1.0).unwrap());
        let (n, _) = s.to_nurbs([[0.0, TAU], [-PI / 2.0, PI / 2.0]]).unwrap();
        let pts = n
            .control_points()
            .map(|p| Point3::new(0.8 * p.x, p.y, 0.6 * p.z))
            .collect();
        let n = NurbsSurface::new(n.knots().clone(), pts, Some(n.weights().to_vec())).unwrap();
        Surface::Nurbs(Arc::new(n))
    }

    /// The folds of `base` offset by `d` over `domain`, as
    /// [`Offset::part_new`] traces them.
    pub(crate) fn folds_of(base: &Surface, d: f64, domain: Cell) -> Result<Vec<Fold>, Error> {
        let s = Offset::prepared(base.clone(), d, domain)?;
        let survey = s
            .certify(Want::Survey, Pass::Centred, None, Watch::of_a_test())
            .map_err(|_| Error::Degenerate)?;
        trace(
            &s.base,
            s.distance,
            s.domain,
            &survey.unsettled,
            &Meter::free(), // unmetered: a unit test
        )
    }

    fn field(base: &Surface, d: f64, domain: Cell) -> Field<'_> {
        let (pu, pv) = base.periods();
        Field {
            base,
            distance: d,
            domain,
            whole: base.domain(),
            periods: [pu, pv],
            h: [1e-7, 1e-7],
            level: None,
        }
    }

    #[test]
    fn an_elliptic_tube_folds_on_four_lines() {
        let (a, b, d) = (1.0f64, 0.6f64, -0.45f64);
        let tube = elliptic_tube();
        let folds = folds_of(&tube, d, [[0.0, TAU], [0.0, 1.0]]).unwrap();
        assert_eq!(folds.len(), 4, "{folds:#?}");
        // Where the ellipse's radius of curvature is `|d|`.
        let s2 = (math::pow(a * b * d.abs(), 2.0 / 3.0) - b * b) / (a * a - b * b);
        let t0 = math::asin(math::sqrt(s2));
        let mut want = [t0, PI - t0, PI + t0, TAU - t0];
        want.sort_by(f64::total_cmp);
        for (g, w) in folds.iter().zip(want) {
            assert!(!g.closed);
            let [t0, t1] = g.pcurve.domain();
            let (p, q) = (g.pcurve.point(t0), g.pcurve.point(t1));
            assert!(
                p.y.abs() < 1e-12 && (q.y - 1.0).abs() < 1e-12,
                "{p:?} {q:?}"
            );
            for k in 0..=16 {
                let x = g.pcurve.point(t0 + (t1 - t0) * k as f64 / 16.0).x;
                assert!((x - w).abs() < 1e-9, "{x} {w}");
            }
        }
    }

    #[test]
    fn a_spline_ellipsoid_folds_in_two_loops() {
        let e = ellipsoid();
        let domain = e.domain();
        // Past `c²/b = 0.36` at the long axis's tips, short of `c²/a =
        // 0.45` at the other's.
        let folds = folds_of(&e, -0.4, domain).unwrap();
        assert_eq!(folds.len(), 2, "{folds:#?}");
        let f = field(&e, -0.4, domain);
        for g in &folds {
            assert!(g.closed);
            let [t0, t1] = g.pcurve.domain();
            for k in 0..64 {
                let p = g.pcurve.point(t0 + (t1 - t0) * k as f64 / 64.0);
                let on = f.g(p).unwrap();
                assert!(on.abs() < 1e-7, "{on} at {p:?}");
            }
        }
    }

    #[test]
    fn a_regular_offset_has_no_fold() {
        let e = ellipsoid();
        assert!(Offset::inverted_new(e.clone(), -0.3, e.domain()).is_ok());
        let s = Offset::prepared(e.clone(), -0.3, e.domain()).unwrap();
        let survey = s
            .certify(Want::Survey, Pass::Centred, None, Watch::of_a_test())
            .unwrap();
        assert!(survey.unsettled.is_empty() && !survey.mixed);
        let m = Meter::free(); // unmetered: a unit test
        assert!(trace(&e, -0.3, e.domain(), &[], &m).unwrap().is_empty());
    }
}
