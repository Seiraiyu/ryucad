//! The pole form (design 1448, plan 29.B): an offset over cells that
//! touch a collapsed row of its base, read through the divided surface.
//!
//! Where a boundary row `r = r₀` of the base collapses to a point `p₀`
//! (a NURBS sphere's or dome's pole, a revolution's profile ending on
//! its axis), `S − p₀ = t H` over the row's first span, `t = σ (r − r₀)`
//! with `σ = ±1` so that `t ≥ 0`, and `H` is smooth. For a NURBS, `H`'s
//! control points come from the span's Bernstein coefficients divided by
//! `t` ([`divided_line`]): exact up to the rounding of its control
//! points, as `Offset::local_box`'s moved surfaces are. Then `S_u = t
//! H_u` and `T = H_u` is the divided derivative: the offset's forms are
//! read from `(T, σ H + t H_v)` against `W' = T × (σ H + t H_v)`, whose
//! inertia is the factors' (see [`turn_over_pole`]).
//!
//! The row's control points are within `LINEAR_RESOLUTION` of `p₀`
//! ([`crate::mesh::uv::collapsed_rows`]' rule), and are taken as `p₀`.
//! A row is a smooth pole only where the ring of control points next to
//! it lies within `LINEAR_RESOLUTION` of one plane through `p₀`
//! ([`smooth`]): then `H`'s ring at the pole is planar, and `H_uu · W' /
//! t` is bounded (decided, question 2037). A cone's apex isn't smooth,
//! and gives no pole.

use super::{Cell, Over, Pass, Turn, decide, icross, idot};
use crate::geom::bound2::IVec3;
use crate::geom::jet::{self, JVec, Jet, Num};
use crate::geom::{
    Curve, Direction, Frame, KnotVector, NurbsCurve, NurbsSurface, Point3, Revolution, Surface,
    UnitVector3, Vector3,
};
use crate::interval::Interval;
use crate::tol::LINEAR_RESOLUTION;
use std::sync::Arc;

/// A smooth collapsed row of an offset's base and its divided surface.
#[derive(Clone, Debug)]
pub(crate) struct Pole {
    /// Whether the row runs along `v` and collapses in `u` (Task 3): then
    /// `H`'s parameters are `(v, u)`, the base's swapped.
    pub(crate) swap: bool,
    /// The row's parameter `r₀`.
    pub(crate) at: f64,
    /// `σ`: `t = σ (r − r₀)`, `+1` at the low end, `−1` at the high.
    pub(crate) sign: f64,
    /// The row's first span along `r`, `r₀` one of its ends.
    pub(crate) span: [f64; 2],
    /// The point the row collapses to.
    pub(crate) p0: Point3,
    /// `H = (S − p₀) / t` over the span, in its parameters `(s, r)`.
    pub(crate) h: Surface,
}

impl Pole {
    /// The base's direction `r` runs along.
    fn k(&self) -> usize {
        if self.swap { 0 } else { 1 }
    }

    /// A box of the base's parameters as `H`'s.
    pub(crate) fn local(&self, c: Cell) -> Cell {
        if self.swap { [c[1], c[0]] } else { c }
    }

    /// Whether a cell has an edge on the row.
    pub(crate) fn touches(&self, c: Cell) -> bool {
        let r = c[self.k()];
        r[0] == self.at || r[1] == self.at
    }

    /// Whether a cell lies within the row's first span.
    pub(crate) fn holds(&self, c: Cell) -> bool {
        let r = c[self.k()];
        r[0] >= self.span[0] && r[1] <= self.span[1]
    }

    /// Whether a point lies within the row's first span, or past the row
    /// (outside the base's domain, where a runaway trace may ask: the
    /// base reads it on the row, and so does [`Pole::clamped`]).
    pub(crate) fn holds_point(&self, u: f64, v: f64) -> bool {
        let r = [u, v][self.k()];
        self.sign * (r - self.at) <= self.span[1] - self.span[0]
    }

    /// A point [`Pole::holds_point`] holds, its row's parameter cut to the
    /// span.
    pub(crate) fn clamped(&self, u: f64, v: f64) -> (f64, f64) {
        let mut q = [u, v];
        let k = self.k();
        q[k] = q[k].clamp(self.span[0], self.span[1]);
        (q[0], q[1])
    }

    /// `t` at the row's parameter `r` of a point `(u, v)`.
    pub(crate) fn t_at(&self, u: f64, v: f64) -> f64 {
        self.t_of([u, v][self.k()])
    }

    /// `t` at `r`, never below zero.
    pub(crate) fn t_of(&self, r: f64) -> f64 {
        (self.sign * (r - self.at)).max(0.0)
    }

    /// `t` over a cell.
    pub(crate) fn t_over(&self, c: Cell) -> Interval {
        let r = c[self.k()];
        let (a, b) = (self.t_of(r[0]), self.t_of(r[1]));
        Interval::new(a.min(b), a.max(b)).expect("ordered")
    }

    /// A distance along the base's natural normal as one along `W'`'s
    /// unit vector: swapping the parameters turns the normal over.
    pub(crate) fn along(&self, d: f64) -> f64 {
        if self.swap { -d } else { d }
    }

    /// The base's natural unit normal at `(u, v)` within the span: `W'`'s,
    /// turned over where the parameters are swapped. Defined on the row.
    pub(crate) fn normal(&self, u: f64, v: f64) -> Option<UnitVector3> {
        let (u, v) = self.clamped(u, v);
        let [s, r] = self.local([[u, u], [v, v]]).map(|x| x[0]);
        let e = self.h.eval(s, r);
        let t = self.t_at(u, v);
        let vv = e.point.to_vector() * self.sign + e.dv * t;
        let n = e.du.cross(vv).normalize()?;
        Some(if self.swap { -n } else { n })
    }

    /// Jets by `H`'s parameters as jets by the base's.
    pub(crate) fn back<T: Num>(&self, q: JVec<T>) -> JVec<T> {
        if !self.swap {
            return q;
        }
        q.map(|j| Jet {
            v: j.v,
            d: [j.d[1], j.d[0]],
            h: [j.h[2], j.h[1], j.h[0]],
        })
    }
}

/// The smooth poles of a base an offset stands on: a NURBS's collapsed
/// rows either way, a revolution's profile ends on its axis. Rows that
/// aren't smooth, or whose span can't be divided, give none, and their
/// cells refuse as they always did.
pub(crate) fn poles(base: &Surface) -> Vec<Pole> {
    let rows = crate::mesh::uv::collapsed_rows(base);
    let mut out = Vec::new();
    for (k, ends) in rows.iter().enumerate() {
        for (end, &collapsed) in ends.iter().enumerate() {
            if !collapsed {
                continue;
            }
            let p = match (base, k) {
                (Surface::Nurbs(n), 1) => divided_nurbs(n, end, false),
                (Surface::Revolution(r), 1) => divided_revolution(r, end),
                (Surface::Nurbs(n), _) => transposed(n).and_then(|t| divided_nurbs(&t, end, true)),
                _ => None,
            };
            out.extend(p);
        }
    }
    out
}

/// The control points of `H` along one line of a Bézier span of degree
/// `q` across the row, from the span's control points `pts` and weights
/// `w` along the line, the pole first (`end` 0) or last (`end` 1), the
/// span `h` long. With `c_j = w_j (P_j − p₀)` from the pole, `c_0 = 0`,
/// so `Σ c_j B_j^q / t = Σ q c_{j+1} / ((j + 1) h) B_j^{q−1}`
/// (`B_j^q / x = (q / j) B_{j−1}^{q−1}`), raised back to degree `q` so
/// that `H` keeps the span's weights and its denominator.
fn divided_line(pts: &[Point3], w: &[f64], p0: Point3, h: f64, end: usize) -> Vec<Point3> {
    let q = pts.len() - 1;
    let from = |k: usize| if end == 0 { k } else { q - k };
    let c: Vec<Vector3> = (0..=q).map(|k| (pts[from(k)] - p0) * w[from(k)]).collect();
    let g: Vec<Vector3> = (0..q)
        .map(|k| c[k + 1] * (q as f64 / ((k + 1) as f64 * h)))
        .collect();
    let e: Vec<Vector3> = (0..=q)
        .map(|k| {
            let a = k as f64 / q as f64;
            let lo = if k > 0 { g[k - 1] * a } else { Vector3::ZERO };
            let hi = if k < q {
                g[k] * (1.0 - a)
            } else {
                Vector3::ZERO
            };
            lo + hi
        })
        .collect();
    (0..=q)
        .map(|j| Point3::ORIGIN + e[from(j)] * (1.0 / w[j]))
        .collect()
}

/// Whether the ring next to a pole (its points less `p₀`) lies within
/// `LINEAR_RESOLUTION` of one plane through `p₀`, the plane's normal
/// Newell's: the smooth-pole rule.
fn smooth(ring: &[Vector3]) -> bool {
    let mut n = Vector3::ZERO;
    for i in 0..ring.len() {
        n += ring[i].cross(ring[(i + 1) % ring.len()]);
    }
    let Some(n) = n.normalize() else {
        return false;
    };
    ring.iter()
        .all(|r| r.dot(n.get()).abs() <= LINEAR_RESOLUTION)
}

/// The same surface with `u` and `v` swapped.
fn transposed(n: &NurbsSurface) -> Option<NurbsSurface> {
    let [nu, nv] = n.counts();
    let w = n.weights();
    let pts = (0..nv)
        .flat_map(|j| (0..nu).map(move |i| (i, j)))
        .map(|(i, j)| n.control_point(i, j))
        .collect();
    let ws = (0..nv)
        .flat_map(|j| (0..nu).map(move |i| w[i * nv + j]))
        .collect();
    NurbsSurface::new([n.knots()[1].clone(), n.knots()[0].clone()], pts, Some(ws)).ok()
}

/// `H` at a NURBS's collapsed `v` row at `end`, over the row's first span.
fn divided_nurbs(n: &NurbsSurface, end: usize, swap: bool) -> Option<Pole> {
    let ks = n.knots()[1].knots();
    let span = if end == 0 {
        [ks[0], ks[1]]
    } else {
        [ks[ks.len() - 2], ks[ks.len() - 1]]
    };
    let part = n.part(Direction::V, span).ok()?;
    let [nu, nv] = part.counts();
    let q = part.degrees()[1];
    if q == 0 || nv != q + 1 {
        return None;
    }
    let p0 = part.control_point(0, if end == 0 { 0 } else { q });
    let next = if end == 0 { 1 } else { q - 1 };
    let ring: Vec<Vector3> = (0..nu).map(|i| part.control_point(i, next) - p0).collect();
    if !smooth(&ring) {
        return None;
    }
    let w = part.weights();
    let mut pts = Vec::with_capacity(nu * nv);
    for i in 0..nu {
        let line: Vec<Point3> = (0..nv).map(|j| part.control_point(i, j)).collect();
        pts.extend(divided_line(
            &line,
            &w[i * nv..(i + 1) * nv],
            p0,
            span[1] - span[0],
            end,
        ));
    }
    let knots: [KnotVector; 2] = [part.knots()[0].clone(), part.knots()[1].clone()];
    let h = NurbsSurface::new(knots, pts, Some(w.to_vec())).ok()?;
    Some(Pole {
        swap,
        at: span[end],
        sign: if end == 0 { 1.0 } else { -1.0 },
        span,
        p0,
        h: Surface::Nurbs(Arc::new(h)),
    })
}

/// `H` at a revolution's pole at `end` of its NURBS profile: the profile's
/// first span divided as [`divided_line`] divides a line, turned about
/// the same axis through the origin. `S − p₀ = R(u) (c(v) − p₀)` for
/// `p₀` on the axis, so `H = R(u) ((c(v) − p₀) / t)`. Smooth where the
/// profile leaves the axis square to it: its next control point within
/// `LINEAR_RESOLUTION` of the plane through `p₀` across the axis.
fn divided_revolution(rev: &Revolution, end: usize) -> Option<Pole> {
    let Curve::Nurbs(c) = rev.curve() else {
        return None;
    };
    let ks = c.knots().knots();
    let span = if end == 0 {
        [ks[0], ks[1]]
    } else {
        [ks[ks.len() - 2], ks[ks.len() - 1]]
    };
    let part = c.part(span).ok()?;
    let q = part.degree();
    let pts: Vec<Point3> = part.control_points().collect();
    if q == 0 || pts.len() != q + 1 {
        return None;
    }
    let f = rev.frame();
    let z = f.z().get();
    let tip = pts[if end == 0 { 0 } else { q }];
    let p0 = f.origin() + z * (tip - f.origin()).dot(z);
    let next = pts[if end == 0 { 1 } else { q - 1 }];
    if (next - p0).dot(z).abs() > LINEAR_RESOLUTION {
        return None;
    }
    let line = divided_line(&pts, part.weights(), p0, span[1] - span[0], end);
    let curve = NurbsCurve::new(part.knots().clone(), line, Some(part.weights().to_vec())).ok()?;
    let frame = Frame::new(Point3::ORIGIN, z, f.x().get()).ok()?;
    let h = Revolution::new(frame, Curve::Nurbs(Arc::new(curve))).ok()?;
    Some(Pole {
        swap: false,
        at: span[end],
        sign: if end == 0 { 1.0 } else { -1.0 },
        span,
        p0,
        h: Surface::Revolution(Arc::new(h)),
    })
}

fn det(a: IVec3, b: IVec3, c: IVec3) -> Interval {
    idot(a, icross(b, c))
}

fn scale3(k: Interval, v: IVec3) -> IVec3 {
    [k * v[0], k * v[1], k * v[2]]
}

fn add3(a: IVec3, b: IVec3) -> IVec3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

/// How the offset lies over a cell touching the pole, from `H`'s
/// derivative enclosures over the cell (by `(s, r)`), `t`'s, `σ` and the
/// distance along `W'` ([`Pole::along`]).
///
/// With `D = diag(t, 1)`, `I = D I' D` for `I'` the first form of `(T,
/// V)`, `T = H_s`, `V = S_r = σ H + t H_r`; `|W| = t |W'|`; and the
/// second form against `W` is `t D II° D`, `II°` against `W'` with `m° =
/// H_sr · W'`, `n° = S_rr · W'` (`S_rr = 2 σ H_r + t H_rr`) and `L° = H_ss
/// · W' / t`. So `M = t D (√a' I' − d II°) D`: the same inertia for `t >
/// 0`, read by [`decide`] (whose expanded product holds for any forms,
/// `a' = det I'` by Lagrange's identity). `H_ss · W' = σ φ + t det(H_ss,
/// H_s, H_r)` with `φ = det(H_ss, H_s, H)`, and `φ = 0` on the row at a
/// smooth pole, so `σ φ / t = φ_r` at a point between, by the mean value
/// theorem: `L° = det(H_ssr, H_s, H) + det(H_ss, H_sr, H) + 2 det(H_ss,
/// H_s, H_r)`, enclosed over the cell.
pub(crate) fn turn_over_pole(
    h: &[IVec3; 10],
    t: Interval,
    sign: f64,
    distance: f64,
    pass: Pass,
) -> Over {
    let s = Interval::point(sign);
    let two = Interval::point(2.0);
    let [hh, hu, hv, huu, huv, hvv, _, huuv, _, _] = *h;
    let vv = add3(scale3(s, hh), scale3(t, hv));
    let w = icross(hu, vv);
    let a = idot(w, w);
    if a.lo() <= 0.0 {
        return Over::Unsure;
    }
    let Some(root) = a.sqrt() else {
        return Over::Unsure;
    };
    let (e, f, g) = (idot(hu, hu), idot(hu, vv), idot(vv, vv));
    let l = det(huuv, hu, hh) + det(huu, huv, hh) + two * det(huu, hu, hv);
    let m = idot(huv, w);
    let n = idot(add3(scale3(two * s, hv), scale3(t, hvv)), w);
    decide(a, root, e, f, g, l, m, n, distance, pass)
}

/// The offset's point as jets by `H`'s parameters `(s, r)`, from `H`'s
/// derivatives up to third order there and `t`: `O = p₀ + t H + d W' /
/// |W'|`, `d` along `W'` ([`Pole::along`]). Defined on the row itself.
/// [`Pole::back`] gives it by the base's parameters. `None` where `W'`
/// may vanish.
pub(crate) fn pole_jets<T: Num>(
    h: [[T; 3]; 10],
    t: T,
    pole: &Pole,
    distance: f64,
) -> Option<JVec<T>> {
    let tj = Jet {
        v: t,
        d: [T::of(0.0), T::of(pole.sign)],
        h: [T::of(0.0); 3],
    };
    let hj: JVec<T> = core::array::from_fn(|k| Jet {
        v: h[0][k],
        d: [h[1][k], h[2][k]],
        h: [h[3][k], h[4][k], h[5][k]],
    });
    let hu: JVec<T> = core::array::from_fn(|k| Jet {
        v: h[1][k],
        d: [h[3][k], h[4][k]],
        h: [h[6][k], h[7][k], h[8][k]],
    });
    let hv: JVec<T> = core::array::from_fn(|k| Jet {
        v: h[2][k],
        d: [h[4][k], h[5][k]],
        h: [h[7][k], h[8][k], h[9][k]],
    });
    let vv = jet::add(hj.map(|j| j.scale(pole.sign)), jet::times(hv, tj));
    let n = jet::unit(jet::cross(hu, vv))?;
    let p0 = [pole.p0.x, pole.p0.y, pole.p0.z];
    let base: JVec<T> = core::array::from_fn(|k| Jet::constant(T::of(p0[k])));
    let s = jet::add(base, jet::times(hj, tj));
    Some(jet::add(s, n.map(|j| j.scale(distance))))
}

/// A vector's jet over a box from the base's enclosures: its value
/// `b[i]` and its derivatives `b[du]`, `b[dv]` (the Hessian unused).
fn vec_jet(b: &[IVec3; 10], i: usize, du: usize, dv: usize) -> JVec<Interval> {
    let z = Interval::point(0.0);
    core::array::from_fn(|k| Jet {
        v: b[i][k],
        d: [b[du][k], b[dv][k]],
        h: [z; 3],
    })
}

/// `M`'s entries, `√a E − d L'`, `√a F − d M'`, `√a G − d N'`, as jets
/// whose gradients the centred form reads.
#[allow(clippy::too_many_arguments)]
fn m_jets(
    su: JVec<Interval>,
    sv: JVec<Interval>,
    suu: JVec<Interval>,
    suv: JVec<Interval>,
    svv: JVec<Interval>,
    l_over_t: Option<Jet<Interval>>,
    w: JVec<Interval>,
    distance: f64,
) -> Option<[Jet<Interval>; 3]> {
    let a = jet::dot(w, w);
    let root = a.sqrt()?;
    let (e, f, g) = (jet::dot(su, su), jet::dot(su, sv), jet::dot(sv, sv));
    let l = l_over_t.unwrap_or_else(|| jet::dot(suu, w));
    let (m, n) = (jet::dot(suv, w), jet::dot(svv, w));
    Some([
        root * e - l.scale(distance),
        root * f - m.scale(distance),
        root * g - n.scale(distance),
    ])
}

/// `M`'s entries over a cell by the centred form: at the middle `c`
/// plus the gradient over the cell times `cell − c`.
fn centred_entries(
    at: [Jet<Interval>; 3],
    over: [Jet<Interval>; 3],
    cell: Cell,
    mid: [f64; 2],
) -> [Interval; 3] {
    let reach = [
        Interval::new(cell[0][0] - mid[0], cell[0][1] - mid[0]).expect("ordered"),
        Interval::new(cell[1][0] - mid[1], cell[1][1] - mid[1]).expect("ordered"),
    ];
    core::array::from_fn(|k| at[k].v + over[k].d[0] * reach[0] + over[k].d[1] * reach[1])
}

/// The way `M`'s entries give, regular included: `det M < 0` turned;
/// `det M > 0` with `M₁₁ < 0` inverted, `> 0` regular; each beyond the
/// margins [`decide`] uses.
fn m_way([m11, m12, m22]: [Interval; 3]) -> Over {
    let size = |x: Interval| x.lo().abs().max(x.hi().abs());
    let det = m11 * m22 - m12 * m12;
    let det_margin = 1e-9 * (size(m11) * size(m22) + size(m12) * size(m12));
    let m11_margin = 1e-9 * size(m11);
    if det.hi() < -det_margin {
        Over::Is(Turn::Turned)
    } else if det.lo() > det_margin && m11.hi() < -m11_margin {
        Over::Is(Turn::Inverted)
    } else if det.lo() > det_margin && m11.lo() > m11_margin {
        Over::Is(Turn::Regular)
    } else {
        Over::Unsure
    }
}

/// The centred form (design 1448) from the base's enclosures over a cell
/// and its derivatives at the cell's middle.
///
/// The middle's derivatives `at` are f64 (`Sheet::jets3_at`), taken as
/// point intervals, so `M`'s middle value isn't an enclosure of the
/// evaluation's rounding there. That rounding is relative, about `1e-15`
/// of the derivatives, and the tolerance rule covering it is [`m_way`]'s
/// margins (`1e-9` relative), ample at the factors the second pass reaches
/// (`≥ 0.05`). The same holds for [`centred_pole`] (review of #1739).
pub(crate) fn centred(
    boxed: &[IVec3; 10],
    at: &[[f64; 3]; 10],
    cell: Cell,
    mid: [f64; 2],
    distance: f64,
) -> Over {
    let point: [IVec3; 10] = at.map(|v| v.map(Interval::point));
    let forms = |b: &[IVec3; 10]| {
        let (su, sv) = (vec_jet(b, 1, 3, 4), vec_jet(b, 2, 4, 5));
        let w = jet::cross(su, sv);
        m_jets(
            su,
            sv,
            vec_jet(b, 3, 6, 7),
            vec_jet(b, 4, 7, 8),
            vec_jet(b, 5, 8, 9),
            None,
            w,
            distance,
        )
    };
    match (forms(&point), forms(boxed)) {
        (Some(c), Some(g)) => m_way(centred_entries(c, g, cell, mid)),
        _ => Over::Unsure,
    }
}

/// The centred form in the pole's terms on a cell of the pole's span
/// clear of the row (`t > 0` over it): `L° = H_ss · W' / t` divided
/// outright, so that `M°`'s gradients need only `H`'s third derivatives
/// (the pole form's mean value would need its fourth).
#[allow(clippy::too_many_arguments)]
pub(crate) fn centred_pole(
    boxed: &[IVec3; 10],
    at: &[[f64; 3]; 10],
    cell: Cell,
    mid: [f64; 2],
    t_mid: f64,
    t: Interval,
    sign: f64,
    distance: f64,
) -> Over {
    let z = Interval::point(0.0);
    let forms = |b: &[IVec3; 10], t: Interval| {
        let h = vec_jet(b, 0, 1, 2);
        let hu = vec_jet(b, 1, 3, 4);
        let hv = vec_jet(b, 2, 4, 5);
        let tj = Jet {
            v: t,
            d: [z, Interval::point(sign)],
            h: [z; 3],
        };
        let vv = jet::add(h.map(|j| j.scale(sign)), jet::times(hv, tj));
        let w = jet::cross(hu, vv);
        let huu = vec_jet(b, 3, 6, 7);
        let l = jet::dot(huu, w) * tj.recip()?;
        let svv = jet::add(
            hv.map(|j| j.scale(2.0 * sign)),
            jet::times(vec_jet(b, 5, 8, 9), tj),
        );
        m_jets(hu, vv, huu, vec_jet(b, 4, 7, 8), svv, Some(l), w, distance)
    };
    let point: [IVec3; 10] = at.map(|v| v.map(Interval::point));
    match (forms(&point, Interval::point(t_mid)), forms(boxed, t)) {
        (Some(c), Some(g)) => m_way(centred_entries(c, g, cell, mid)),
        _ => Over::Unsure,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::geom::Sphere;
    use crate::geom::sheet::Sheet;

    pub(crate) fn tilted() -> Frame {
        Frame::new(
            Point3::new(0.3, -0.2, 0.5),
            Vector3::new(1.0, 0.4, 0.2),
            Vector3::new(0.0, 1.0, 0.0),
        )
        .unwrap()
    }

    /// A NURBS sphere of radius 1 on `frame`: poles at both ends of `v`.
    pub(crate) fn nurbs_sphere(frame: Frame) -> Surface {
        let s = Surface::Sphere(Sphere::new(frame, 1.0).unwrap());
        let (n, _) = s.to_nurbs([[0.0; 2]; 2]).unwrap();
        Surface::Nurbs(Arc::new(n))
    }

    /// `H` is `(S − p₀) / t` over the first span, and `T = H_s` is the
    /// divided derivative `S_u / t` (design 1448: against finite
    /// differences), at both poles of a sphere in two frames.
    #[test]
    fn a_spheres_divided_surfaces() {
        for f in [Frame::WORLD, tilted()] {
            let n = nurbs_sphere(f);
            let ps = poles(&n);
            assert_eq!(ps.len(), 2);
            for p in &ps {
                assert!(!p.swap);
                for (u, frac) in [(0.3, 0.5), (2.0, 0.1), (4.0, 0.9), (5.9, 1e-4)] {
                    let v = p.span[0] + frac * (p.span[1] - p.span[0]);
                    let t = p.t_of(v);
                    let want = (n.point(u, v) - p.p0) * (1.0 / t);
                    assert!(
                        (p.h.point(u, v).to_vector() - want).length() < 1e-9,
                        "{u} {v}"
                    );
                    let e = n.eval(u, v);
                    let tw = e.du * (1.0 / t);
                    assert!((p.h.eval(u, v).du - tw).length() < 1e-6, "{u} {v}");
                }
                // At the pole `T` is the limit of `S_u / t`: by
                // differences at shrinking `t`, converging.
                let at = |t: f64| {
                    let v = p.at + p.sign * t;
                    let k = 1e-7;
                    (n.point(1.0 + k, v) - n.point(1.0 - k, v)) * (1.0 / (2.0 * k * t))
                };
                let t0 = p.h.eval(1.0, p.at).du;
                assert!((at(1e-3) - t0).length() < 1e-2, "{:?} {t0:?}", at(1e-3));
                assert!((at(1e-4) - t0).length() < 2e-3);
                assert!((p.p0 - n.point(1.0, p.at)).length() < 1e-12);
            }
        }
    }

    /// A cone ruled from its apex to a circle: its apex collapses too,
    /// but the ring next to it isn't planar through the apex, so no `H`.
    pub(crate) fn nurbs_cone() -> Surface {
        use crate::geom::Circle;
        let rim = Frame::new(
            Point3::new(0.0, 0.0, 1.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap();
        let (c, _) = Circle::new(rim, 0.5).unwrap().to_nurbs().unwrap();
        let apex = Point3::new(0.0, 0.0, 0.0);
        let mut pts = Vec::new();
        let mut w = Vec::new();
        for (p, &wi) in c.control_points().zip(c.weights()) {
            pts.extend([apex, p]);
            w.extend([wi, wi]);
        }
        let kv = KnotVector::clamped(1, &[0.0, 1.0], &[2, 2]).unwrap();
        Surface::Nurbs(Arc::new(
            NurbsSurface::new([c.knots().clone(), kv], pts, Some(w)).unwrap(),
        ))
    }

    #[test]
    fn a_cones_apex_is_no_smooth_pole() {
        let n = nurbs_cone();
        assert_eq!(
            crate::mesh::uv::collapsed_rows(&n),
            [[false; 2], [true, false]]
        );
        assert!(poles(&n).is_empty());
    }

    /// A sphere with its parameters swapped collapses along `u`: its poles
    /// are the same points, `H` the same surface with `(s, r)` swapped.
    #[test]
    fn a_swapped_spheres_poles() {
        let Surface::Nurbs(n) = nurbs_sphere(tilted()) else {
            unreachable!()
        };
        let t = Surface::Nurbs(Arc::new(transposed(&n).unwrap()));
        let ps = poles(&t);
        assert_eq!(ps.len(), 2);
        for p in &ps {
            assert!(p.swap);
            let (u, v) = (p.span[0] + 0.3 * (p.span[1] - p.span[0]), 2.0);
            let want = (t.point(u, v) - p.p0) * (1.0 / p.t_at(u, v));
            let [s, r] = [v, u];
            assert!((p.h.point(s, r).to_vector() - want).length() < 1e-9);
        }
    }

    /// A revolution of a NURBS quarter circle from the axis (+z) to the
    /// equator (+x): a dome as a swept surface, one pole at the profile's
    /// start. `H` is the revolution of the divided profile.
    #[test]
    fn a_revolutions_pole() {
        let r = 0.8;
        let knots = KnotVector::clamped(2, &[0.0, 1.0], &[3, 3]).unwrap();
        let pts = vec![
            Point3::new(0.0, 0.0, r),
            Point3::new(r, 0.0, r),
            Point3::new(r, 0.0, 0.0),
        ];
        let w = vec![1.0, core::f64::consts::FRAC_1_SQRT_2, 1.0];
        let quarter = NurbsCurve::new(knots, pts, Some(w)).unwrap();
        let rev = Revolution::new(Frame::WORLD, Curve::Nurbs(Arc::new(quarter))).unwrap();
        assert_eq!(rev.poles(), [true, false]);
        let s = Surface::Revolution(Arc::new(rev));
        let ps = poles(&s);
        assert_eq!(ps.len(), 1);
        let p = &ps[0];
        assert!((p.p0 - Point3::new(0.0, 0.0, r)).length() < 1e-12);
        for (u, frac) in [(0.4, 0.5), (3.0, 0.01), (5.0, 1e-5)] {
            let v = p.span[0] + frac * (p.span[1] - p.span[0]);
            let want = (s.point(u, v) - p.p0) * (1.0 / p.t_at(u, v));
            assert!(
                (p.h.point(u, v).to_vector() - want).length() < 1e-9,
                "{u} {v}"
            );
        }
    }

    /// The pole form reads cells on a sphere's pole: regular short of the
    /// centre, inverted past it, on small cells (`H` in world axes).
    #[test]
    fn the_pole_form_reads_a_spheres_pole() {
        let n = nurbs_sphere(Frame::WORLD);
        let p = &poles(&n)[0];
        let tiny = [[0.3, 0.30001], [p.at, p.at + p.sign * 1e-5]];
        let tiny = [
            tiny[0],
            [tiny[1][0].min(tiny[1][1]), tiny[1][0].max(tiny[1][1])],
        ];
        let h = Sheet::of(&p.h).jet3_box(p.local(tiny)).unwrap();
        let t = p.t_over(tiny);
        for (d, way) in [
            (0.1, Turn::Regular),
            (-0.4, Turn::Regular),
            (-0.9, Turn::Regular),
            (-2.0, Turn::Inverted),
        ] {
            assert_eq!(
                turn_over_pole(&h, t, p.sign, p.along(d), Pass::Plain),
                Over::Is(way),
                "{d}"
            );
        }
        // Over the whole span at once it can't tell.
        let whole = [[0.0, 1.5], p.span];
        let h = Sheet::of(&p.h).jet3_box(whole).unwrap();
        assert_eq!(
            turn_over_pole(&h, p.t_over(whole), p.sign, 0.1, Pass::Plain),
            Over::Unsure
        );
    }

    /// The offset's point by the pole form is `S + d N` (the sphere's own
    /// offset), on the pole itself too, where `offset_jets` has no normal.
    #[test]
    fn pole_jets_give_the_offset_at_the_pole() {
        for f in [Frame::WORLD, tilted()] {
            let n = nurbs_sphere(f);
            for p in poles(&n) {
                for (u, r) in [(0.7, p.at), (2.0, p.at + p.sign * 0.2)] {
                    let [s, rr] = [u, r];
                    let h = Sheet::of(&p.h).jets3_at(s, rr).unwrap();
                    let q = p.back(pole_jets(h, p.t_of(rr), &p, p.along(0.25)).unwrap());
                    let got = Point3::new(q[0].v, q[1].v, q[2].v);
                    // The sphere's natural normal is outward.
                    let c = f.origin();
                    let want = c + (n.point(u, r) - c) * 1.25;
                    assert!((got - want).length() < 1e-12, "{u} {r}: {got:?} {want:?}");
                }
            }
        }
    }
}
