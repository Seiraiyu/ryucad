//! Certified derivative bounds for NURBS over a parameter range.
//!
//! Each Bézier piece the range overlaps is cut down to the overlap by de
//! Casteljau subdivision in homogeneous coordinates, all in interval
//! arithmetic. The derivatives of the homogeneous numerator `A = Σ B w P`
//! and denominator `W = Σ B w` are polynomials whose ranges lie within
//! the hulls of their difference nets; the quotient rule, again in
//! intervals, bounds the rational derivatives. The control points are
//! moved so the hull's centre is the origin first, which keeps the
//! quotient's intervals tight. Every operation rounds outward, so the
//! bounds hold for the true values.

use super::bezier::{BezierPatch, Pieces};
use super::{NurbsCurve, NurbsSurface};
use crate::geom::bound2::{CurveBound, SurfaceBound};
use crate::geom::{Rigid, Vector3};
use crate::interval::Interval;

mod taylor;

type Iv = Interval;

/// A homogeneous control point `(w x, w y, w z, w)`.
type H = [Iv; 4];

/// An interval vector.
type V3 = [Iv; 3];

fn pt(x: f64) -> Iv {
    Iv::point(x)
}

fn add3(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub3(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn scale3(a: V3, s: Iv) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}

fn cross3(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// Divides by a positive interval; unbounded if it may hold zero.
fn div3(a: V3, w: Iv) -> V3 {
    let whole = Iv::new(f64::NEG_INFINITY, f64::INFINITY).expect("ordered");
    a.map(|x| x.checked_div(w).unwrap_or(whole))
}

/// The greatest magnitude of an interval.
fn mag(x: Iv) -> f64 {
    x.lo().abs().max(x.hi().abs())
}

/// The least magnitude of an interval: 0 when it holds zero.
fn mig(x: Iv) -> f64 {
    if x.lo() > 0.0 {
        x.lo()
    } else if x.hi() < 0.0 {
        -x.hi()
    } else {
        0.0
    }
}

/// An upper bound on the length of every vector in the box.
fn norm_hi(a: V3) -> f64 {
    let s = a
        .iter()
        .fold(pt(0.0), |acc, &x| acc + pt(mag(x)) * pt(mag(x)));
    s.sqrt().map_or(f64::INFINITY, Iv::hi)
}

/// A lower bound on the length of every vector in the box.
fn norm_lo(a: V3) -> f64 {
    let s = a
        .iter()
        .fold(pt(0.0), |acc, &x| acc + pt(mig(x)) * pt(mig(x)));
    s.sqrt().map_or(0.0, Iv::lo)
}

/// The interval hull of two intervals.
fn hull(a: Iv, b: Iv) -> Iv {
    Iv::new(a.lo().min(b.lo()), a.hi().max(b.hi())).expect("ordered")
}

/// The componentwise hull of a list of homogeneous points.
fn hull4(pts: impl IntoIterator<Item = H>) -> H {
    pts.into_iter()
        .reduce(|a, b| core::array::from_fn(|k| hull(a[k], b[k])))
        .expect("non-empty")
}

fn lerp4(a: H, b: H, s: Iv) -> H {
    core::array::from_fn(|k| a[k] + (b[k] - a[k]) * s)
}

/// The control points of the part `[s0, s1]` of a Bézier curve over
/// `[0, 1]`, by de Casteljau subdivision.
fn sub_curve(pts: &[H], s0: f64, s1: f64) -> Vec<H> {
    let mut out = pts.to_vec();
    sub_curve_in(&mut out, s0, s1);
    out
}

/// [`sub_curve`] in place: `pts` becomes the part's control points, by
/// the same arithmetic in the same order, so the same bits.
fn sub_curve_in(pts: &mut [H], s0: f64, s1: f64) {
    // The part after s0.
    if s0 > 0.0 {
        right_in(pts, pt(s0));
    }
    if s1 < 1.0 {
        // s1 in the right part's own parameter.
        let s = (pt(s1) - pt(s0))
            .checked_div(pt(1.0) - pt(s0))
            .expect("s0 < 1");
        left_in(pts, s);
    }
}

/// De Casteljau at `s`, keeping the right part in place. Level `l` of the
/// triangle overwrites `pts[i]` with `P(i, l)` for `i < n - l`, so
/// `pts[n - 1 - l]` is final once level `l` is done: the right part.
fn right_in(pts: &mut [H], s: Iv) {
    let n = pts.len();
    for level in 1..n {
        for i in 0..n - level {
            pts[i] = lerp4(pts[i], pts[i + 1], s);
        }
    }
}

/// De Casteljau at `s`, keeping the left part in place. The triangle is
/// stored shifted by its level: level `l` writes `P(i - l, l)` to `pts[i]`
/// for `i >= l`, from the same two neighbours as [`right_in`] reads, so
/// `pts[l]`, `P(0, l)`, is final once level `l` is done: the left part.
fn left_in(pts: &mut [H], s: Iv) {
    let n = pts.len();
    for level in 1..n {
        for i in (level..n).rev() {
            pts[i] = lerp4(pts[i - 1], pts[i], s);
        }
    }
}

/// De Casteljau at `s`: the left and right control points.
#[cfg(test)]
fn split(pts: &[H], s: Iv) -> (Vec<H>, Vec<H>) {
    let n = pts.len();
    let mut work = pts.to_vec();
    let mut left = Vec::with_capacity(n);
    let mut right = vec![work[n - 1]; n];
    left.push(work[0]);
    right[n - 1] = work[n - 1];
    for level in 1..n {
        for i in 0..n - level {
            work[i] = lerp4(work[i], work[i + 1], s);
        }
        left.push(work[0]);
        right[n - 1 - level] = work[n - 1 - level];
    }
    (left, right)
}

fn hom(p: Vector3, w: f64) -> H {
    [pt(w) * pt(p.x), pt(w) * pt(p.y), pt(w) * pt(p.z), pt(w)]
}

/// The parts of `[t0, t1]` inside a spline's domain, unwrapped into it
/// when periodic.
fn clip(domain: [f64; 2], period: Option<f64>, range: [f64; 2]) -> Vec<[f64; 2]> {
    let (ranges, n) = clip_in(domain, period, range);
    ranges[..n].to_vec()
}

/// [`clip`]'s ranges in place: the first `n` of the array.
fn clip_in(domain: [f64; 2], period: Option<f64>, [t0, t1]: [f64; 2]) -> ([[f64; 2]; 2], usize) {
    let [d0, d1] = domain;
    match period {
        Some(p) if t1 - t0 < p => {
            let a = d0 + (t0 - d0).rem_euclid(p);
            let b = a + (t1 - t0);
            if b <= d1 {
                ([[a, b], [0.0; 2]], 1)
            } else {
                ([[a, d1], [d0, (b - p).min(d1)]], 2)
            }
        }
        Some(_) => ([domain, [0.0; 2]], 1),
        None => ([[t0.max(d0), t1.min(d1).max(t0.max(d0))], [0.0; 2]], 1),
    }
}

/// The local parameters `[s0, s1]` of `[a, b]` within a piece's range,
/// widened by an ulp each way to cover their rounding, or `None` when they
/// don't overlap.
fn local([r0, r1]: [f64; 2], [a, b]: [f64; 2]) -> Option<[f64; 2]> {
    if b < r0 || a > r1 {
        return None;
    }
    let s0 = ((a.max(r0) - r0) / (r1 - r0)).next_down().max(0.0);
    let s1 = ((b.min(r1) - r0) / (r1 - r0)).next_up().min(1.0);
    Some([s0, s1])
}

/// The net `c (x[i + 1] - x[i])`: a Bézier curve's derivative, with `c`
/// its degree over its parameter length.
fn diffs(x: &[H], c: Iv) -> Vec<H> {
    x.windows(2)
        .map(|w| core::array::from_fn(|k| (w[1][k] - w[0][k]) * c))
        .collect()
}

/// The hull of a net, or zero for an empty one (the derivative of a
/// constant).
fn hull_or_zero(x: &[H]) -> H {
    if x.is_empty() {
        [pt(0.0); 4]
    } else {
        hull4(x.iter().copied())
    }
}

/// The hull of the part `[s0, s1]` of a curve net.
fn part_hull(x: &[H], [s0, s1]: [f64; 2]) -> H {
    if x.is_empty() {
        return [pt(0.0); 4];
    }
    hull4(sub_curve(x, s0, s1))
}

/// The spatial and weight parts of a homogeneous interval point.
fn parts(h: H) -> (V3, Iv) {
    ([h[0], h[1], h[2]], h[3])
}

/// Moves homogeneous points so that `c` becomes the origin: `w x - w c`.
fn centred(pts: &[H], c: Vector3) -> Vec<H> {
    let c = [pt(c.x), pt(c.y), pt(c.z)];
    pts.iter()
        .map(|h| {
            [
                h[0] - h[3] * c[0],
                h[1] - h[3] * c[1],
                h[2] - h[3] * c[2],
                h[3],
            ]
        })
        .collect()
}

/// The centre of the box of the points' Euclidean midpoints.
fn centre(pts: &[H]) -> Vector3 {
    let mid = |h: &H, k: usize| 0.5 * (h[k].lo() + h[k].hi()) / (0.5 * (h[3].lo() + h[3].hi()));
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for h in pts {
        for k in 0..3 {
            lo[k] = lo[k].min(mid(h, k));
            hi[k] = hi[k].max(mid(h, k));
        }
    }
    Vector3::new(
        0.5 * (lo[0] + hi[0]),
        0.5 * (lo[1] + hi[1]),
        0.5 * (lo[2] + hi[2]),
    )
}

/// The box of the Euclidean control points: with positive weights the
/// piece lies in their convex hull.
fn point_hull(pts: &[H]) -> V3 {
    let e = hull4(pts.iter().map(|h| {
        let (a, w) = parts(*h);
        let p = div3(a, w);
        [p[0], p[1], p[2], w]
    }));
    [e[0], e[1], e[2]]
}

/// Bounds on one Bézier curve piece over `[s0, s1]`, its control points
/// already in homogeneous intervals.
///
/// The derivative nets are taken over the whole piece and only then cut
/// down to `[s0, s1]`: cutting first and differencing after would divide
/// the rounding of the cut by the part's length, which can be tiny.
fn curve_piece(pts: &[H], range: [f64; 2], s: [f64; 2]) -> CurveBound {
    let sub = sub_curve(pts, s[0], s[1]);
    let at = centre(&sub);
    let whole = centred(pts, at);
    let n = (pts.len() - 1) as f64;
    let Some(inv) = pt(1.0).checked_div(pt(range[1]) - pt(range[0])) else {
        return CurveBound {
            d2: f64::INFINITY,
            turn: f64::INFINITY,
        };
    };
    let net1 = diffs(&whole, pt(n) * inv);
    let net2 = diffs(&net1, pt(n - 1.0) * inv);
    let c = point_hull(&centred(&sub, at));
    let (a1, w1) = parts(part_hull(&net1, s));
    let (a2, w2) = parts(part_hull(&net2, s));
    let (_, w) = parts(hull4(sub.iter().copied()));
    // C' = (A' - W' C) / W;  C'' = (A'' - 2 W' C' - W'' C) / W.
    let d1 = div3(sub3(a1, scale3(c, w1)), w);
    let d2 = div3(sub3(sub3(a2, scale3(d1, pt(2.0) * w1)), scale3(c, w2)), w);
    let d2_hi = norm_hi(d2);
    let speed = norm_lo(d1);
    let turn = if speed > 0.0 {
        (pt(norm_hi(d1)) * pt(d2_hi))
            .checked_div(pt(speed) * pt(speed))
            .map_or(f64::INFINITY, Iv::hi)
    } else {
        f64::INFINITY
    };
    CurveBound { d2: d2_hi, turn }
}

/// Enclosures of one Bézier piece's point and first three derivatives
/// over `[s0, s1]`, as [`curve_piece`] bounds the first two: the nets of
/// the whole piece, centred on the part, then cut down, and the quotient
/// rule `C''' = (A''' - 3 W' C'' - 3 W'' C' - W''' C) / W`.
fn jet_piece(pts: &[H], range: [f64; 2], s: [f64; 2]) -> [V3; 4] {
    let [c, d1, d2, d3, _] = jet4_piece(pts, range, s);
    [c, d1, d2, d3]
}

/// An enclosure of one Bézier piece over part of its range.
type PieceBox<const N: usize> = fn(&[H], [f64; 2], [f64; 2]) -> [V3; N];

/// [`jet_piece`]'s point and first two derivatives alone, by the same
/// arithmetic, so the same bits: an extrusion's or revolution's
/// second-order enclosure reads no more, and the mesher asks for one per
/// triangle it tests (mass's fine mesh of a revolved spline spent most of
/// its time cutting the third and fourth derivative nets, #307, #308).
fn jet2_piece(pts: &[H], range: [f64; 2], s: [f64; 2]) -> [V3; 3] {
    let sub = sub_curve(pts, s[0], s[1]);
    let at = centre(&sub);
    let whole = centred(pts, at);
    let n = (pts.len() - 1) as f64;
    let Some(inv) = pt(1.0).checked_div(pt(range[1]) - pt(range[0])) else {
        let all = Iv::new(f64::NEG_INFINITY, f64::INFINITY).expect("ordered");
        return [[all; 3]; 3];
    };
    let net1 = diffs(&whole, pt(n) * inv);
    let net2 = diffs(&net1, pt(n - 1.0) * inv);
    let c = point_hull(&centred(&sub, at));
    let (a1, w1) = parts(part_hull(&net1, s));
    let (a2, w2) = parts(part_hull(&net2, s));
    let (_, w) = parts(hull4(sub.iter().copied()));
    let d1 = div3(sub3(a1, scale3(c, w1)), w);
    let d2 = div3(sub3(sub3(a2, scale3(d1, pt(2.0) * w1)), scale3(c, w2)), w);
    let at = [pt(at.x), pt(at.y), pt(at.z)];
    [add3(c, at), d1, d2]
}

/// [`jet_piece`] and the fourth derivative, `C'''' = (A'''' - 4 W'
/// C''' - 6 W'' C'' - 4 W''' C' - W'''' C) / W`.
fn jet4_piece(pts: &[H], range: [f64; 2], s: [f64; 2]) -> [V3; 5] {
    let sub = sub_curve(pts, s[0], s[1]);
    let at = centre(&sub);
    let whole = centred(pts, at);
    let n = (pts.len() - 1) as f64;
    let Some(inv) = pt(1.0).checked_div(pt(range[1]) - pt(range[0])) else {
        let all = Iv::new(f64::NEG_INFINITY, f64::INFINITY).expect("ordered");
        return [[all; 3]; 5];
    };
    let net1 = diffs(&whole, pt(n) * inv);
    let net2 = diffs(&net1, pt(n - 1.0) * inv);
    let net3 = diffs(&net2, pt(n - 2.0) * inv);
    let net4 = diffs(&net3, pt(n - 3.0) * inv);
    let c = point_hull(&centred(&sub, at));
    let (a1, w1) = parts(part_hull(&net1, s));
    let (a2, w2) = parts(part_hull(&net2, s));
    let (a3, w3) = parts(part_hull(&net3, s));
    let (a4, w4) = parts(part_hull(&net4, s));
    let (_, w) = parts(hull4(sub.iter().copied()));
    let d1 = div3(sub3(a1, scale3(c, w1)), w);
    let d2 = div3(sub3(sub3(a2, scale3(d1, pt(2.0) * w1)), scale3(c, w2)), w);
    let d3 = div3(
        sub3(
            sub3(sub3(a3, scale3(d2, pt(3.0) * w1)), scale3(d1, pt(3.0) * w2)),
            scale3(c, w3),
        ),
        w,
    );
    let d4 = div3(
        sub3(
            sub3(
                sub3(sub3(a4, scale3(d3, pt(4.0) * w1)), scale3(d2, pt(6.0) * w2)),
                scale3(d1, pt(4.0) * w3),
            ),
            scale3(c, w4),
        ),
        w,
    );
    let at = [pt(at.x), pt(at.y), pt(at.z)];
    [add3(c, at), d1, d2, d3, d4]
}

/// The componentwise hull of two interval vectors.
fn hull3(a: V3, b: V3) -> V3 {
    core::array::from_fn(|k| hull(a[k], b[k]))
}

impl NurbsCurve {
    /// Enclosures of the point and its first three derivatives at every
    /// parameter of `range`, clipped to the domain (a periodic range
    /// wraps): the hull of [`jet_piece`] over the pieces it overlaps.
    pub(crate) fn jet_box(&self, range: [f64; 2]) -> [V3; 4] {
        self.pieces_box(range, jet_piece).unwrap_or_else(|| {
            let [d0, d1] = self.domain();
            let t = range[0].clamp(d0, d1);
            self.jet_box([t, t])
        })
    }

    /// [`NurbsCurve::jet_box`]'s point and first two derivatives, the same
    /// bits, without the third (see [`jet2_piece`]).
    pub(crate) fn jet2_box(&self, range: [f64; 2]) -> [V3; 3] {
        self.pieces_box(range, jet2_piece).unwrap_or_else(|| {
            let [d0, d1] = self.domain();
            let t = range[0].clamp(d0, d1);
            self.jet2_box([t, t])
        })
    }

    /// The hull of `piece` over the pieces `range` reaches, if any.
    fn pieces_box<const N: usize>(
        &self,
        range: [f64; 2],
        piece_box: PieceBox<N>,
    ) -> Option<[V3; N]> {
        let mut out: Option<[V3; N]> = None;
        // The pieces the range reaches only: a spline of hundreds of spans
        // copied every one's points for each enclosure the mesher asked of
        // an extrusion or revolution of it (#307, #308).
        let ranges = clip(self.domain(), self.period(), range);
        for piece in self.pieces().iter() {
            let mut pts: Option<Vec<H>> = None;
            for &r in &ranges {
                if let Some(s) = local(piece.range, r) {
                    let pts = pts
                        .get_or_insert_with(|| piece.pts.iter().map(|h| hom(h.p, h.w)).collect());
                    let j = piece_box(pts, piece.range, s);
                    out = Some(match out {
                        None => j,
                        Some(o) => core::array::from_fn(|k| hull3(o[k], j[k])),
                    });
                }
            }
        }
        out
    }
}

impl NurbsCurve {
    /// [`NurbsCurve::jet_box`] and the fourth derivative's enclosure.
    pub(crate) fn jet4_box(&self, range: [f64; 2]) -> [V3; 5] {
        let mut out: Option<[V3; 5]> = None;
        // The pieces the range reaches only: a spline of hundreds of spans
        // copied every one's points for each enclosure the mesher asked of
        // an extrusion or revolution of it (#307, #308).
        let ranges = clip(self.domain(), self.period(), range);
        for piece in self.pieces().iter() {
            let mut pts: Option<Vec<H>> = None;
            for &r in &ranges {
                if let Some(s) = local(piece.range, r) {
                    let pts = pts
                        .get_or_insert_with(|| piece.pts.iter().map(|h| hom(h.p, h.w)).collect());
                    let j = jet4_piece(pts, piece.range, s);
                    out = Some(match out {
                        None => j,
                        Some(o) => core::array::from_fn(|k| hull3(o[k], j[k])),
                    });
                }
            }
        }
        out.unwrap_or_else(|| {
            let [d0, d1] = self.domain();
            let t = range[0].clamp(d0, d1);
            self.jet4_box([t, t])
        })
    }
}

fn worse(a: CurveBound, b: CurveBound) -> CurveBound {
    CurveBound {
        d2: a.d2.max(b.d2),
        turn: a.turn.max(b.turn),
    }
}

fn curve_bound(pieces: &Pieces<Vector3>, ranges: &[[f64; 2]]) -> CurveBound {
    let mut out = CurveBound { d2: 0.0, turn: 0.0 };
    for piece in pieces.iter() {
        let mut pts: Option<Vec<H>> = None;
        for &r in ranges {
            if let Some(s) = local(piece.range, r) {
                let pts =
                    pts.get_or_insert_with(|| piece.pts.iter().map(|h| hom(h.p, h.w)).collect());
                out = worse(out, curve_piece(pts, piece.range, s));
            }
        }
    }
    out
}

impl NurbsCurve {
    /// Bounds on the derivatives over the part of `range` inside the
    /// domain (a periodic range wraps).
    pub fn derivative_bound(&self, range: [f64; 2]) -> CurveBound {
        curve_bound(self.pieces(), &clip(self.domain(), self.period(), range))
    }
}

/// A row-major net of `rows × cols` points.
struct Net {
    pts: Vec<H>,
    rows: usize,
    cols: usize,
}

impl Net {
    fn at(&self, i: usize, j: usize) -> H {
        self.pts[i * self.cols + j]
    }

    /// The derivative net along the rows (`u`), times `c`.
    fn diff_u(&self, c: Iv) -> Self {
        let rows = self.rows.saturating_sub(1);
        let pts = (0..rows)
            .flat_map(|i| {
                (0..self.cols).map(move |j| {
                    let (a, b) = (self.at(i + 1, j), self.at(i, j));
                    core::array::from_fn(|k| (a[k] - b[k]) * c)
                })
            })
            .collect();
        Self {
            pts,
            rows,
            cols: self.cols,
        }
    }

    /// The derivative net along the columns (`v`), times `c`.
    fn diff_v(&self, c: Iv) -> Self {
        let cols = self.cols.saturating_sub(1);
        let pts = (0..self.rows)
            .flat_map(|i| {
                (0..cols).map(move |j| {
                    let (a, b) = (self.at(i, j + 1), self.at(i, j));
                    core::array::from_fn(|k| (a[k] - b[k]) * c)
                })
            })
            .collect();
        Self {
            pts,
            rows: self.rows,
            cols,
        }
    }

    /// The net of the part `[s, t]` of the patch: each column cut to `s`,
    /// then each row to `t`, in place.
    fn part(&self, s: [f64; 2], t: [f64; 2]) -> Self {
        let mut pts = self.pts.clone();
        if !pts.is_empty() {
            let (rows, cols) = (self.rows, self.cols);
            let mut line = [[pt(0.0); 4]; super::MAX_DEGREE + 1];
            for j in 0..cols {
                for i in 0..rows {
                    line[i] = pts[i * cols + j];
                }
                sub_curve_in(&mut line[..rows], s[0], s[1]);
                for i in 0..rows {
                    pts[i * cols + j] = line[i];
                }
            }
            for row in pts.chunks_exact_mut(cols) {
                sub_curve_in(row, t[0], t[1]);
            }
        }
        Self {
            pts,
            rows: self.rows,
            cols: self.cols,
        }
    }
}

/// The patches bounded on this thread, and a flag to set at one of them:
/// how a test counts what is still bounded after a cancel (#2673).
#[cfg(test)]
pub(crate) mod watch {
    use std::cell::{Cell, RefCell};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    thread_local! {
        static COUNT: Cell<usize> = const { Cell::new(0) };
        static CANCEL: RefCell<Option<(usize, Arc<AtomicBool>)>> = const { RefCell::new(None) };
    }

    pub(super) fn bounded() {
        let n = COUNT.get() + 1;
        COUNT.set(n);
        CANCEL.with_borrow(|c| {
            if let Some((at, flag)) = c
                && *at == n
            {
                flag.store(true, Ordering::Relaxed);
            }
        });
    }

    /// The patches `f` bounds on this thread, `flag` set as the `at`th is.
    pub(crate) fn count(at: usize, flag: &Arc<AtomicBool>, f: impl FnOnce()) -> usize {
        COUNT.set(0);
        CANCEL.set(Some((at, flag.clone())));
        f();
        CANCEL.set(None);
        COUNT.get()
    }
}

/// Enclosures of one Bézier patch's point and its first and second
/// derivatives over a local box `[s, t]`: `[S, Su, Sv, Suu, Suv, Svv]`,
/// the point relative to the returned centre. As for curves, the
/// derivative nets are taken over the whole patch before the cut. `None`
/// where the patch's parameter ranges can't be inverted.
fn patch_jets(patch: &BezierPatch, s: [f64; 2], t: [f64; 2]) -> Option<(Vector3, [V3; 6])> {
    #[cfg(test)]
    watch::bounded();
    let [p, q] = patch.degrees;
    let net = Net {
        pts: patch.pts.iter().map(|h| hom(h.p, h.w)).collect(),
        rows: p + 1,
        cols: q + 1,
    };
    let sub = net.part(s, t);
    let at = centre(&sub.pts);
    let whole = Net {
        pts: centred(&net.pts, at),
        rows: net.rows,
        cols: net.cols,
    };
    let [ru, rv] = patch.range;
    let iu = pt(1.0).checked_div(pt(ru[1]) - pt(ru[0]))?;
    let iv = pt(1.0).checked_div(pt(rv[1]) - pt(rv[0]))?;
    let (fp, fq) = (p as f64, q as f64);
    let nu = whole.diff_u(pt(fp) * iu);
    let nv = whole.diff_v(pt(fq) * iv);
    let nuu = nu.diff_u(pt(fp - 1.0) * iu);
    let nvv = nv.diff_v(pt(fq - 1.0) * iv);
    let nuv = nu.diff_v(pt(fq) * iv);
    let hull = |n: &Net| parts(hull_or_zero(&n.part(s, t).pts));
    let c = point_hull(&centred(&sub.pts, at));
    let (_, w) = parts(hull4(sub.pts.iter().copied()));
    let ((au, wu), (av, wv)) = (hull(&nu), hull(&nv));
    let ((auu, wuu), (auv, wuv), (avv, wvv)) = (hull(&nuu), hull(&nuv), hull(&nvv));
    // The quotient rule, as for curves, with the mixed term
    // Suv = (Auv - Wu Sv - Wv Su - Wuv S) / W.
    let su = div3(sub3(au, scale3(c, wu)), w);
    let sv = div3(sub3(av, scale3(c, wv)), w);
    let suu = div3(sub3(sub3(auu, scale3(su, pt(2.0) * wu)), scale3(c, wuu)), w);
    let svv = div3(sub3(sub3(avv, scale3(sv, pt(2.0) * wv)), scale3(c, wvv)), w);
    let suv = div3(
        sub3(
            sub3(sub3(auv, scale3(sv, wu)), scale3(su, wv)),
            scale3(c, wuv),
        ),
        w,
    );
    Some((at, [c, su, sv, suu, suv, svv]))
}

/// Enclosures of one Bézier patch's point and its derivatives up to third
/// order over a local box `[s, t]`, by [`super::third::ORDERS`], as
/// [`patch_jets`] gives the first six: derivative nets over the whole
/// patch, cut down, then the quotient rule. `None` where the patch's
/// parameter ranges can't be inverted.
fn patch_jet3(patch: &BezierPatch, s: [f64; 2], t: [f64; 2]) -> Option<[V3; 10]> {
    let [p, q] = patch.degrees;
    let net = Net {
        pts: patch.pts.iter().map(|h| hom(h.p, h.w)).collect(),
        rows: p + 1,
        cols: q + 1,
    };
    let sub = net.part(s, t);
    let at = centre(&sub.pts);
    let whole = Net {
        pts: centred(&net.pts, at),
        rows: net.rows,
        cols: net.cols,
    };
    let [ru, rv] = patch.range;
    let iu = pt(1.0).checked_div(pt(ru[1]) - pt(ru[0]))?;
    let iv = pt(1.0).checked_div(pt(rv[1]) - pt(rv[0]))?;
    let mut a = [[pt(0.0); 3]; 10];
    let mut w = [pt(0.0); 10];
    for (k, &(i, j)) in super::third::ORDERS.iter().enumerate() {
        if k == 0 {
            continue;
        }
        let mut n = Net {
            pts: whole.pts.clone(),
            rows: whole.rows,
            cols: whole.cols,
        };
        for _ in 0..i {
            let c = pt(n.rows.saturating_sub(1) as f64) * iu;
            n = n.diff_u(c);
        }
        for _ in 0..j {
            let c = pt(n.cols.saturating_sub(1) as f64) * iv;
            n = n.diff_v(c);
        }
        let (ak, wk) = parts(hull_or_zero(&n.part(s, t).pts));
        a[k] = ak;
        w[k] = wk;
    }
    a[0] = point_hull(&centred(&sub.pts, at));
    w[0] = parts(hull4(sub.pts.iter().copied())).1;
    // The point itself is already the hull of the part's Euclidean points,
    // so the quotient rule starts from it.
    let mut out = super::third::quotient_from(a, w, |x, y, c| scale3(x, y * pt(c)), div3, sub3);
    out[0] = add3(out[0], [pt(at.x), pt(at.y), pt(at.z)]);
    Some(out)
}

/// Bounds on one Bézier patch over a local box `[s, t]`, and on its
/// first derivatives' lengths `|S_u|` and `|S_v|`.
fn patch_piece(patch: &BezierPatch, s: [f64; 2], t: [f64; 2]) -> (SurfaceBound, [f64; 2]) {
    let Some((_, [_, su, sv, suu, suv, svv])) = patch_jets(patch, s, t) else {
        return (
            SurfaceBound {
                duu: f64::INFINITY,
                duv: f64::INFINITY,
                dvv: f64::INFINITY,
                turn_u: f64::INFINITY,
                turn_v: f64::INFINITY,
            },
            [f64::INFINITY; 2],
        );
    };
    // The unit normal n = N / |N| turns at most |N_u| / |N| along u, with
    // N_u = Suu × Sv + Su × Suv (and likewise along v).
    let n_min = norm_lo(cross3(su, sv));
    let turn = |d: V3| {
        if n_min > 0.0 {
            pt(norm_hi(d))
                .checked_div(pt(n_min))
                .map_or(f64::INFINITY, Iv::hi)
        } else {
            f64::INFINITY
        }
    };
    (
        SurfaceBound {
            duu: norm_hi(suu),
            duv: norm_hi(suv),
            dvv: norm_hi(svv),
            turn_u: turn(add3(cross3(suu, sv), cross3(su, suv))),
            turn_v: turn(add3(cross3(suv, sv), cross3(su, svv))),
        },
        [norm_hi(su), norm_hi(sv)],
    )
}

impl NurbsSurface {
    /// Bounds on the derivatives over the part of the box inside the
    /// domain (periodic directions wrap).
    pub fn derivative_bound(&self, range: [[f64; 2]; 2]) -> SurfaceBound {
        self.derivative_bounds(range).0
    }

    /// Bounds on the first derivatives' lengths, `|S_u|` and `|S_v|`,
    /// over the part of the box inside the domain.
    pub fn first_bound(&self, range: [[f64; 2]; 2]) -> [f64; 2] {
        self.derivative_bounds(range).1
    }

    /// What [`Self::derivative_bounds`] over the box costs, in work units
    /// (design 1170, plan 25.D's honest charges): each Bézier piece the
    /// box meets, at the sheet cost of a patch of these degrees,
    /// `(p + 1)(q + 1) / 2 + 1` (plan 15.C's `Sheet::cost`). Census XV
    /// found these bounds at 119 µs a unit when charged one a span
    /// (linkrods #11's working sheets).
    pub(crate) fn derivative_bounds_cost(&self, [ru, rv]: [[f64; 2]; 2]) -> u64 {
        let (pu, pv) = self.periods();
        let [du, dv] = self.domain();
        let (cu, cv) = (clip(du, pu, ru), clip(dv, pv, rv));
        let [p, q] = self.degrees().map(|d| d as u64);
        let pieces = self.patches_meeting(&cu, &cv).len() as u64;
        pieces * ((p + 1) * (q + 1) / 2 + 1)
    }

    /// [`Self::derivative_bound`] and [`Self::first_bound`] at once.
    pub fn derivative_bounds(&self, range: [[f64; 2]; 2]) -> (SurfaceBound, [f64; 2]) {
        self.derivative_bounds_until(range, || false)
            .expect("never stopped")
    }

    /// [`Self::derivative_bounds`], unless `stop` says so before one of
    /// the patches the box meets: a wide box may meet thousands.
    pub(crate) fn derivative_bounds_until(
        &self,
        [ru, rv]: [[f64; 2]; 2],
        stop: impl Fn() -> bool,
    ) -> Option<(SurfaceBound, [f64; 2])> {
        let (pu, pv) = self.periods();
        let [du, dv] = self.domain();
        let (cu, cv) = (clip(du, pu, ru), clip(dv, pv, rv));
        let mut out = SurfaceBound {
            duu: 0.0,
            duv: 0.0,
            dvv: 0.0,
            turn_u: 0.0,
            turn_v: 0.0,
        };
        let mut first = [0.0f64; 2];
        let patches = self.patches();
        for patch in self
            .patches_meeting(&cu, &cv)
            .into_iter()
            .map(|k| &patches[k])
        {
            for &a in &cu {
                let Some(s) = local(patch.range[0], a) else {
                    continue;
                };
                for &b in &cv {
                    let Some(t) = local(patch.range[1], b) else {
                        continue;
                    };
                    if stop() {
                        return None;
                    }
                    let (x, d) = patch_piece(patch, s, t);
                    first = [first[0].max(d[0]), first[1].max(d[1])];
                    out = SurfaceBound {
                        duu: out.duu.max(x.duu),
                        duv: out.duv.max(x.duv),
                        dvv: out.dvv.max(x.dvv),
                        turn_u: out.turn_u.max(x.turn_u),
                        turn_v: out.turn_v.max(x.turn_v),
                    };
                }
            }
        }
        Some((out, first))
    }

    /// Enclosures of the point and its first and second derivatives at
    /// every parameter of the box, `[S, Su, Sv, Suu, Suv, Svv]`, clipped
    /// to the domain (periodic directions wrap): the hull of each Bézier
    /// patch's enclosures over the part of the box it holds. Unbounded
    /// where a patch's ranges can't be inverted.
    pub(crate) fn jet_box(&self, range: [[f64; 2]; 2]) -> [V3; 6] {
        self.jet_box_until(range, || false).expect("never stopped")
    }

    /// [`Self::jet_box`], unless `stop` says so before one of the patches
    /// the box meets.
    pub(crate) fn jet_box_until(
        &self,
        [ru, rv]: [[f64; 2]; 2],
        stop: impl Fn() -> bool,
    ) -> Option<[V3; 6]> {
        let (pu, pv) = self.periods();
        let [du, dv] = self.domain();
        let (cu, cv) = (clip(du, pu, ru), clip(dv, pv, rv));
        let all = Iv::new(f64::NEG_INFINITY, f64::INFINITY).expect("ordered");
        let mut out: Option<[V3; 6]> = None;
        let patches = self.patches();
        for patch in self
            .patches_meeting(&cu, &cv)
            .into_iter()
            .map(|k| &patches[k])
        {
            for &a in &cu {
                let Some(s) = local(patch.range[0], a) else {
                    continue;
                };
                for &b in &cv {
                    let Some(t) = local(patch.range[1], b) else {
                        continue;
                    };
                    if stop() {
                        return None;
                    }
                    let j = match patch_jets(patch, s, t) {
                        Some((at, mut j)) => {
                            j[0] = add3(j[0], [pt(at.x), pt(at.y), pt(at.z)]);
                            j
                        }
                        None => [[all; 3]; 6],
                    };
                    out = Some(match out {
                        None => j,
                        Some(o) => core::array::from_fn(|k| hull3(o[k], j[k])),
                    });
                }
            }
        }
        Some(out.unwrap_or_else(|| {
            let u = ru[0].clamp(du[0], du[1]);
            let v = rv[0].clamp(dv[0], dv[1]);
            self.jet_box([[u, u], [v, v]])
        }))
    }
}

impl NurbsSurface {
    /// [`Self::jet_box`] for the mesher's per-triangle bounds: each patch's
    /// part of a box small against the patch is enclosed from the cell
    /// holding it by a point value and a mean-value remainder
    /// ([`taylor`]), a larger one by the cut. Certified as `jet_box` is,
    /// but not the same bits.
    #[cfg(test)]
    pub(crate) fn jet_box_small(&self, range: [[f64; 2]; 2]) -> [V3; 6] {
        self.jet_box_small_with(range, true)
    }

    /// [`Self::jet_box_small`]'s derivatives, the point's enclosure
    /// (`[0]`) perhaps entire: the mesher's bounds read only derivatives,
    /// and a polynomial patch's don't need its point (#308). The
    /// derivatives have `jet_box_small`'s bits.
    pub(crate) fn derivative_box_small(&self, range: [[f64; 2]; 2]) -> [V3; 6] {
        self.jet_box_small_with(range, false)
    }

    fn jet_box_small_with(&self, [ru, rv]: [[f64; 2]; 2], point: bool) -> [V3; 6] {
        let (pu, pv) = self.periods();
        let [du, dv] = self.domain();
        let ((cu, nu), (cv, nv)) = (clip_in(du, pu, ru), clip_in(dv, pv, rv));
        let (cu, cv) = (&cu[..nu], &cv[..nv]);
        let all = Iv::new(f64::NEG_INFINITY, f64::INFINITY).expect("ordered");
        let mut out: Option<[V3; 6]> = None;
        let patches = self.patches();
        let mut visit = |index: usize| {
            let patch = &patches[index];
            for &a in cu {
                let Some(s) = local(patch.range[0], a) else {
                    continue;
                };
                for &b in cv {
                    let Some(t) = local(patch.range[1], b) else {
                        continue;
                    };
                    let j = match taylor::jets(self.id(), index, patch, s, t, point)
                        .or_else(|| patch_jets(patch, s, t))
                    {
                        Some((at, mut j)) => {
                            j[0] = add3(j[0], [pt(at.x), pt(at.y), pt(at.z)]);
                            j
                        }
                        None => [[all; 3]; 6],
                    };
                    out = Some(match out {
                        None => j,
                        Some(o) => core::array::from_fn(|k| hull3(o[k], j[k])),
                    });
                }
            }
        };
        // A box in one patch, the mesher's usual case, finds it without
        // the lists `patches_meeting` allocates (five a box tested, #308):
        // the same patch, so the same bits.
        match self.patch_meeting(cu, cv) {
            Some(index) => visit(index),
            None => self.patches_meeting(cu, cv).into_iter().for_each(visit),
        }
        out.unwrap_or_else(|| {
            let u = ru[0].clamp(du[0], du[1]);
            let v = rv[0].clamp(dv[0], dv[1]);
            self.jet_box_small_with([[u, u], [v, v]], point)
        })
    }
}

impl NurbsSurface {
    /// Enclosures of the point and its derivatives up to third order at
    /// every parameter of the box, by [`super::third::ORDERS`], clipped to
    /// the domain (periodic directions wrap): the hull of each Bézier
    /// patch's enclosures over the part of the box it holds. Unbounded
    /// where a patch's ranges can't be inverted.
    pub(crate) fn jet3_box(&self, cell: [[f64; 2]; 2]) -> [V3; 10] {
        self.jet3_box_of(cell, None)
    }

    /// [`Self::jet3_box`] of the surface moved by `r`: only the patches
    /// the box reaches are moved, not the whole net, which then had to be
    /// cut into patches again for every box (#1980: an offset of a spline
    /// of 3,225 spans took a minute to certify, nearly all of it there).
    /// Certified as the moved surface's own box is, but not its bits: a
    /// patch's points are moved after the cut, not before it.
    pub(crate) fn jet3_box_moved(&self, cell: [[f64; 2]; 2], r: &Rigid) -> [V3; 10] {
        self.jet3_box_of(cell, Some(r))
    }

    fn jet3_box_of(&self, [ru, rv]: [[f64; 2]; 2], r: Option<&Rigid>) -> [V3; 10] {
        let (pu, pv) = self.periods();
        let [du, dv] = self.domain();
        let (cu, cv) = (clip(du, pu, ru), clip(dv, pv, rv));
        let all = Iv::new(f64::NEG_INFINITY, f64::INFINITY).expect("ordered");
        let mut out: Option<[V3; 10]> = None;
        let patches = self.patches();
        for patch in self
            .patches_meeting(&cu, &cv)
            .into_iter()
            .map(|k| patches[k].placed(r))
        {
            for &a in &cu {
                let Some(s) = local(patch.range[0], a) else {
                    continue;
                };
                for &b in &cv {
                    let Some(t) = local(patch.range[1], b) else {
                        continue;
                    };
                    let j = patch_jet3(&patch, s, t).unwrap_or([[all; 3]; 10]);
                    out = Some(match out {
                        None => j,
                        Some(o) => core::array::from_fn(|k| hull3(o[k], j[k])),
                    });
                }
            }
        }
        out.unwrap_or_else(|| {
            let u = ru[0].clamp(du[0], du[1]);
            let v = rv[0].clamp(dv[0], dv[1]);
            self.jet3_box_of([[u, u], [v, v]], r)
        })
    }
}

impl NurbsSurface {
    /// [`Self::jet3_box`] for boxes small against the patches (the fit's
    /// spans, #254): each patch's part of a box inside one of its Taylor
    /// cells is enclosed from that cell ([`taylor::jets3`]), any other by
    /// the cut. Certified as `jet3_box` is, but not the same bits.
    pub(crate) fn jet3_box_small(&self, [ru, rv]: [[f64; 2]; 2]) -> [V3; 10] {
        let (pu, pv) = self.periods();
        let [du, dv] = self.domain();
        let (cu, cv) = (clip(du, pu, ru), clip(dv, pv, rv));
        let all = Iv::new(f64::NEG_INFINITY, f64::INFINITY).expect("ordered");
        let mut out: Option<[V3; 10]> = None;
        let patches = self.patches();
        for index in self.patches_meeting(&cu, &cv) {
            let patch = &patches[index];
            for &a in &cu {
                let Some(s) = local(patch.range[0], a) else {
                    continue;
                };
                for &b in &cv {
                    let Some(t) = local(patch.range[1], b) else {
                        continue;
                    };
                    let j = match taylor::jets3(self.id(), index, patch, s, t) {
                        Some((at, mut j)) => {
                            j[0] = add3(j[0], [pt(at.x), pt(at.y), pt(at.z)]);
                            j
                        }
                        None => patch_jet3(patch, s, t).unwrap_or([[all; 3]; 10]),
                    };
                    out = Some(match out {
                        None => j,
                        Some(o) => core::array::from_fn(|k| hull3(o[k], j[k])),
                    });
                }
            }
        }
        out.unwrap_or_else(|| {
            let u = ru[0].clamp(du[0], du[1]);
            let v = rv[0].clamp(dv[0], dv[1]);
            self.jet3_box_small([[u, u], [v, v]])
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Plan 25.D: a bound's cost is its pieces at the sheet cost of their
    /// degrees: one piece for a box inside a span, every piece for the
    /// whole domain.
    #[test]
    fn a_bounds_cost_counts_its_pieces() {
        use crate::geom::{Frame, Surface, Torus};
        let t = Surface::Torus(Torus::new(Frame::WORLD, 2.0, 0.5).unwrap());
        let tau = core::f64::consts::TAU;
        let (n, _) = t.to_nurbs([[0.0, tau], [0.0, tau]]).unwrap();
        let [p, q] = n.degrees().map(|d| d as u64);
        let each = (p + 1) * (q + 1) / 2 + 1;
        assert_eq!(n.derivative_bounds_cost([[0.1, 0.2], [0.1, 0.2]]), each);
        let all = n.patches().len() as u64;
        assert!(all > 1);
        assert_eq!(
            n.derivative_bounds_cost([[0.0, tau], [0.0, tau]]),
            all * each
        );
    }

    /// `jet3_box_small` meets `jet3_box` on every box and holds `jet3` at
    /// boxes' middles, on a torus's exact rational form, boxes from a
    /// point to a tenth of the domain (#254).
    #[test]
    fn small_third_order_boxes_hold_and_meet_the_cut() {
        use crate::geom::{Frame, Surface, Torus};
        let t = Surface::Torus(Torus::new(Frame::WORLD, 2.0, 0.5).unwrap());
        let tau = core::f64::consts::TAU;
        let (n, _) = t.to_nurbs([[0.0, tau], [0.0, tau]]).unwrap();
        let mut s = 0x1234_5678_9abc_def1u64;
        let mut next = || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            (s >> 11) as f64 / (1u64 << 53) as f64
        };
        for _ in 0..400 {
            let w = [0.0, 1e-7, 1e-3, 0.05, 0.6][(next() * 5.0) as usize % 5];
            let (u0, v0) = (next() * (tau - w), next() * (tau - w));
            let b = [[u0, u0 + w], [v0, v0 + w]];
            let (small, cut) = (n.jet3_box_small(b), n.jet3_box(b));
            let mid = n.jet3(u0 + w / 2.0, v0 + w / 2.0);
            for k in 0..10 {
                for c in 0..3 {
                    let (x, y) = (small[k][c], cut[k][c]);
                    assert!(x.lo() <= y.hi() && y.lo() <= x.hi(), "{k}[{c}] {b:?}");
                    let m = [mid[k].x, mid[k].y, mid[k].z][c];
                    let slack = 1e-9 * (1.0 + m.abs());
                    assert!(
                        x.lo() - slack <= m && m <= x.hi() + slack,
                        "{k}[{c}] {m} {x:?}"
                    );
                }
            }
        }
    }

    /// #551: the patches a box's clipped ranges reach are found by their
    /// spans, exactly those a scan of every patch with `local` reaches,
    /// on a surface periodic one way and clamped the other, boxes wrapping
    /// the period, touching knots, inside one span and past the domain.
    #[test]
    fn the_patches_a_box_meets_are_those_a_scan_finds() {
        let ku = crate::geom::KnotVector::periodic(
            3,
            &[0.0, 1.0, 2.5, 3.0, 4.0, 6.0],
            &[1, 1, 2, 1, 1, 1],
        )
        .unwrap();
        let kv = crate::geom::KnotVector::clamped(2, &[0.0, 1.0, 1.5, 3.0, 4.0], &[3, 1, 2, 1, 3])
            .unwrap();
        let (nu, nv) = (ku.control_count(), kv.control_count());
        let pts = (0..nu * nv)
            .map(|k| {
                let (i, j) = ((k / nv) as f64, (k % nv) as f64);
                crate::geom::Point3::new(i, j, ((i * 7.0 + j * 3.0) % 5.0) * 0.1)
            })
            .collect();
        let s = NurbsSurface::new([ku, kv], pts, None).unwrap();
        let (pu, pv) = s.periods();
        let [du, dv] = s.domain();
        let ends = [
            -1.0, 0.0, 0.3, 1.0, 1.5, 2.5, 2.7, 3.0, 4.0, 5.9, 6.0, 7.5, 13.0,
        ];
        for &u0 in &ends {
            for &u1 in &ends {
                for &v0 in &ends {
                    for &v1 in &ends {
                        if u1 < u0 || v1 < v0 {
                            continue;
                        }
                        let (cu, cv) = (clip(du, pu, [u0, u1]), clip(dv, pv, [v0, v1]));
                        let scan: Vec<usize> = s
                            .patches()
                            .iter()
                            .enumerate()
                            .filter(|(_, p)| {
                                cu.iter().any(|&a| local(p.range[0], a).is_some())
                                    && cv.iter().any(|&b| local(p.range[1], b).is_some())
                            })
                            .map(|(k, _)| k)
                            .collect();
                        let found: Vec<usize> = s
                            .patches_meeting(&cu, &cv)
                            .into_iter()
                            .filter(|&k| {
                                let p = &s.patches()[k];
                                cu.iter().any(|&a| local(p.range[0], a).is_some())
                                    && cv.iter().any(|&b| local(p.range[1], b).is_some())
                            })
                            .collect();
                        assert_eq!(found, scan, "u {u0}..{u1}, v {v0}..{v1}");
                        // Nothing found that no scan would reach.
                        assert_eq!(s.patches_meeting(&cu, &cv).len(), found.len());
                    }
                }
            }
        }
    }

    #[test]
    fn first_bounds_hold() {
        // A torus's exact rational form: |S_u| and |S_v| at a grid of
        // points of each box stay within the box's bound.
        use crate::geom::{Frame, Surface, Torus};
        let torus = Surface::Torus(Torus::new(Frame::WORLD, 2.0, 0.5).unwrap());
        let tau = core::f64::consts::TAU;
        let (n, _) = torus.to_nurbs([[0.0, tau], [0.0, tau]]).unwrap();
        for i in 0..8 {
            for j in 0..8 {
                let (u0, v0) = (tau * f64::from(i) / 8.0, tau * f64::from(j) / 8.0);
                let b = [[u0, u0 + 0.3], [v0, v0 + 0.5]];
                let [bu, bv] = n.first_bound(b);
                for a in 0..=4 {
                    for c in 0..=4 {
                        let (u, v) = (u0 + 0.3 * f64::from(a) / 4.0, v0 + 0.5 * f64::from(c) / 4.0);
                        let e = n.eval(u, v);
                        assert!(e.du.length() <= bu && e.dv.length() <= bv, "{u} {v}");
                    }
                }
                assert!(bu.is_finite() && bv.is_finite());
            }
        }
    }

    /// The second-order enclosure is the same bits as the third-order
    /// one's first three (#308): extrusions and revolutions read it.
    #[test]
    fn second_order_enclosures_keep_the_bits() {
        use crate::geom::{Circle, Frame};
        // A rational circle (periodic, wraps) and a clamped cubic.
        let (circle, _) = Circle::new(Frame::WORLD, 1.5).unwrap().to_nurbs().unwrap();
        let k = crate::geom::KnotVector::clamped(3, &[0.0, 0.3, 0.7, 1.0], &[4, 1, 1, 4]).unwrap();
        let pts = (0..6)
            .map(|i| {
                let x = f64::from(i);
                crate::geom::Point3::new(x, crate::math::sin(x * 1.3), 0.2 * x * x)
            })
            .collect();
        let cubic =
            crate::geom::NurbsCurve::new(k, pts, Some(vec![1.0, 1.4, 0.8, 1.0, 1.2, 1.0])).unwrap();
        for c in [&circle, &cubic] {
            let [d0, d1] = c.domain();
            for i in 0..24 {
                let a = d0 + (d1 - d0) * f64::from(i) / 24.0;
                for w in [0.0, 1e-6, 0.01, 0.3, 2.0] {
                    let three = c.jet_box([a, a + w]);
                    let two = c.jet2_box([a, a + w]);
                    for k in 0..3 {
                        for j in 0..3 {
                            assert_eq!(
                                [two[k][j].lo().to_bits(), two[k][j].hi().to_bits()],
                                [three[k][j].lo().to_bits(), three[k][j].hi().to_bits()],
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn clipping_ranges() {
        assert_eq!(clip([0.0, 4.0], None, [1.0, 2.0]), [[1.0, 2.0]]);
        assert_eq!(clip([0.0, 4.0], None, [-1.0, 5.0]), [[0.0, 4.0]]);
        assert_eq!(clip([0.0, 4.0], Some(4.0), [5.0, 6.0]), [[1.0, 2.0]]);
        assert_eq!(
            clip([0.0, 4.0], Some(4.0), [3.0, 5.0]),
            [[3.0, 4.0], [0.0, 1.0]]
        );
        assert_eq!(clip([0.0, 4.0], Some(4.0), [-1.0, 9.0]), [[0.0, 4.0]]);
    }

    #[test]
    fn local_parameters_cover_the_range() {
        assert_eq!(local([1.0, 3.0], [4.0, 5.0]), None);
        let [s0, s1] = local([1.0, 3.0], [1.5, 2.0]).unwrap();
        assert!((0.249_999..=0.25).contains(&s0) && (0.5..0.500_001).contains(&s1));
        assert_eq!(local([1.0, 3.0], [0.0, 9.0]), Some([0.0, 1.0]));
    }

    /// The subdivision by two full splits, as it was before it worked in
    /// place: the reference for its bits.
    fn sub_curve_by_splits(pts: &[H], s0: f64, s1: f64) -> Vec<H> {
        let mut right = pts.to_vec();
        if s0 > 0.0 {
            right = split(&right, pt(s0)).1;
        }
        if s1 < 1.0 {
            let s = (pt(s1) - pt(s0))
                .checked_div(pt(1.0) - pt(s0))
                .expect("s0 < 1");
            right = split(&right, s).0;
        }
        right
    }

    #[test]
    fn subdivision_in_place_keeps_the_bits() {
        let mut g = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = || {
            g ^= g << 13;
            g ^= g >> 7;
            g ^= g << 17;
            (g >> 11) as f64 / (1u64 << 53) as f64
        };
        for n in 1..=8 {
            let pts: Vec<H> = (0..n)
                .map(|_| hom(Vector3::new(next(), next(), next()), 0.5 + next()))
                .collect();
            for (s0, s1) in [(0.0, 1.0), (0.0, 0.3), (0.6, 1.0), (0.25, 0.75), (0.1, 0.1)] {
                let a = sub_curve(&pts, s0, s1);
                let b = sub_curve_by_splits(&pts, s0, s1);
                let bits = |v: &[H]| -> Vec<u64> {
                    v.iter()
                        .flatten()
                        .flat_map(|x| [x.lo().to_bits(), x.hi().to_bits()])
                        .collect()
                };
                assert_eq!(bits(&a), bits(&b), "{n} points, [{s0}, {s1}]");
            }
        }
    }

    #[test]
    fn subdivision_keeps_the_curve() {
        // The quadratic (t, t², 0) with unit weights.
        let pts = [
            hom(Vector3::new(0.0, 0.0, 0.0), 1.0),
            hom(Vector3::new(0.5, 0.0, 0.0), 1.0),
            hom(Vector3::new(1.0, 1.0, 0.0), 1.0),
        ];
        let sub = sub_curve(&pts, 0.25, 0.75);
        // Its ends are the curve at 0.25 and 0.75.
        assert!(sub[0][0].contains(0.25) && sub[0][1].contains(0.0625));
        assert!(sub[2][0].contains(0.75) && sub[2][1].contains(0.5625));
    }
}
