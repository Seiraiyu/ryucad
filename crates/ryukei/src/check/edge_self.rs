//! Edges that meet themselves.
//!
//! An edge's curve may touch itself only where it closes. A spline that
//! doesn't is found on its Bézier pieces: control points that only move
//! forward along some direction make a stretch that can't meet itself (a
//! plane crosses a curve no more often than its control polygon, weights
//! being positive), and stretches whose control hulls are apart can't meet
//! each other, so both answers "it doesn't" are certified. So is a corner
//! two stretches share, however sharp, where a plane through it keeps one
//! on each side: they meet at the corner alone, though they may be within
//! the resolution of each other far along it. What is left is halved until
//! it is smaller than the resolution. Two such bits near each other, with
//! the curve between them going well away and coming back, are where it
//! meets itself: a crossing, or a stretch run backwards. The sides of a
//! cusp, which leave their corner tangent to each other, aren't
//! ([`Turn::look`]).
//!
//! A line, a circle or an ellipse never does: its interval is at most a
//! period.

use crate::geom::{BezierCurve, Box3, Curve, Vector3};

type Piece = BezierCurve<Vector3>;

/// How many times `reach` a curve must go away between two points for
/// them to be two places: nearer ones are one place, seen twice.
const AWAY: f64 = 10.0;

/// The most pairs of stretches one curve may cost.
const MAX_PAIRS: usize = 200_000;

/// A curve that spends [`MAX_PAIRS`] without an answer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Unsettled;

/// The parameters of two points of `curve` over `range` within about
/// `reach` of each other though the curve goes away between them; `None`
/// where there are none. `Err` past [`MAX_PAIRS`] pairs, where nothing is
/// said. `closed`: the ends of `range` are one point. Ends apart by more
/// than the resolution but within three of `reach`, as a tolerant edge's
/// between two vertices may be, are where it nearly closes: what is found
/// there is asked again of the curve taken as closed, which can only
/// clear it. Three, since two bits up to a `reach` long, a `reach` apart,
/// count as near each other.
pub(crate) fn meets_itself(
    curve: &Curve,
    range: [f64; 2],
    closed: bool,
    reach: f64,
) -> Result<Option<[f64; 2]>, Unsettled> {
    let found = search(curve, range, closed, reach);
    if closed || found == Ok(None) {
        return found;
    }
    let ends = curve.point(range[0]).distance(curve.point(range[1]));
    if crate::tol::LINEAR_RESOLUTION < ends && ends <= 3.0 * reach {
        search(curve, range, true, reach)
    } else {
        found
    }
}

/// [`meets_itself`], the curve closing only where `closed` says so.
fn search(
    curve: &Curve,
    range: [f64; 2],
    closed: bool,
    reach: f64,
) -> Result<Option<[f64; 2]>, Unsettled> {
    let Curve::Nurbs(n) = curve else {
        return Ok(None);
    };
    // A closed curve's interval may run past its domain, into the next
    // period.
    let shifts: &[f64] = if curve.period().is_some() {
        &[-1.0, 0.0, 1.0]
    } else {
        &[0.0]
    };
    let period = curve.period().unwrap_or(0.0);
    let pieces: Vec<Piece> = shifts
        .iter()
        .flat_map(|k| {
            n.pieces().iter().map(move |p| Piece {
                range: p.range.map(|t| t + k * period),
                pts: p.pts.to_vec(),
            })
        })
        .filter_map(|p| p.clipped(range))
        .filter(|p| p.range[1] > p.range[0])
        .collect();
    // The fewest stretches that only move forward, each found by adding
    // pieces while it still does; a piece that alone doesn't is halved.
    let mut runs: Vec<Vec<Piece>> = Vec::new();
    let mut todo: Vec<Piece> = pieces.into_iter().rev().collect();
    while let Some(p) = todo.pop() {
        if let Some(run) = runs.last_mut() {
            run.push(p);
            if forward(run) {
                continue;
            }
            let p = run.pop().expect("just pushed");
            todo.push(p);
        } else {
            todo.push(p);
        }
        let p = todo.pop().expect("just pushed");
        if size(&p) <= reach || forward(std::slice::from_ref(&p)) {
            runs.push(vec![p]);
        } else {
            let [a, b] = p.split(0.5);
            todo.push(b);
            todo.push(a);
        }
    }
    let bounds = |r: &[Piece]| r.iter().map(Piece::bounds).reduce(|a, b| a.union(&b));
    let boxes: Vec<_> = runs.iter().map(|r| bounds(r)).collect();
    let Some(pieces_box) = boxes.iter().flatten().copied().reduce(|a, b| a.union(&b)) else {
        return Ok(None);
    };
    let mut stack: Vec<(Vec<Piece>, Vec<Piece>)> = Vec::new();
    for i in (0..runs.len()).rev() {
        for j in (i + 1..runs.len()).rev() {
            if let (Some(a), Some(b)) = (&boxes[i], &boxes[j])
                && gap(a, b) <= reach
            {
                stack.push((runs[i].clone(), runs[j].clone()));
            }
        }
    }
    let ends = |r: &[Piece]| [r[0].range[0], r[r.len() - 1].range[1]];
    let turn = Turn::new(curve, range, &pieces_box, reach);
    // Tips looked at, by their outer ends: about a corner inside the
    // range, and about the one the curve closes at.
    let mut tips: Vec<[f64; 2]> = Vec::new();
    let mut closing_tips: Vec<[f64; 2]> = Vec::new();
    let mut pairs = 0;
    while let Some((a, b)) = stack.pop() {
        pairs += 1;
        if pairs > MAX_PAIRS {
            return Err(Unsettled);
        }
        let (Some(ba), Some(bb)) = (bounds(&a), bounds(&b)) else {
            continue;
        };
        if gap(&ba, &bb) > reach {
            continue;
        }
        let (ea, eb) = (ends(&a), ends(&b));
        let next = ea[1] == eb[0];
        let closing = closed && ea[0] == range[0] && eb[1] == range[1];
        if (next || closing) && parted(&a, &b, next, closing) {
            continue;
        }
        // Inside a cusp's tip already looked at.
        if tips.iter().any(|t| t[0] <= ea[0] && eb[1] <= t[1])
            || closing_tips.iter().any(|t| ea[1] <= t[0] && t[1] <= eb[0])
        {
            continue;
        }
        if next && a.len() + b.len() <= 8 {
            let both: Vec<Piece> = a.iter().chain(&b).cloned().collect();
            if forward(&both) {
                continue;
            }
        }
        let (sa, sb) = (ba.min().distance(ba.max()), bb.min().distance(bb.max()));
        if sa.max(sb) <= reach {
            let (ta, tb) = ((ea[0] + ea[1]) / 2.0, (eb[0] + eb[1]) / 2.0);
            let from = curve.point(ta);
            let away = |stretches: &[[f64; 2]]| {
                stretches.iter().any(|&[t0, t1]| {
                    (0..=32).any(|k| {
                        let t = t0 + (t1 - t0) * f64::from(k) / 32.0;
                        curve.point(t).distance(from) > AWAY * reach
                    })
                })
            };
            if !away(&[[ta, tb]]) || closed && !away(&[[range[0], ta], [tb, range[1]]]) {
                continue;
            }
            match turn.look(ta, tb, false) {
                Look::Tip(t) => {
                    tips.push(t);
                    continue;
                }
                Look::Spike(t) => return Ok(Some(t)),
                Look::Not => {}
            }
            if closed {
                match turn.look(ta, tb, true) {
                    Look::Tip(t) => {
                        closing_tips.push(t);
                        continue;
                    }
                    Look::Spike(t) => return Ok(Some(t)),
                    Look::Not => {}
                }
            }
            return Ok(Some([ta, tb]));
        }
        // The larger is halved: a run at its middle piece, a piece at its
        // middle.
        let halves = |r: &[Piece]| -> [Vec<Piece>; 2] {
            if r.len() > 1 {
                let (x, y) = r.split_at(r.len() / 2);
                [x.to_vec(), y.to_vec()]
            } else {
                r[0].split(0.5).map(|p| vec![p])
            }
        };
        if sa >= sb {
            let [x, y] = halves(&a);
            stack.push((x, b.clone()));
            stack.push((y, b));
        } else {
            let [x, y] = halves(&b);
            stack.push((a.clone(), y));
            stack.push((a, x));
        }
    }
    Ok(None)
}

/// Whether a plane through a corner `a` and `b` share keeps them on either
/// side, one of them off it but at the corners they share: so they meet
/// nowhere else. `a`'s end is `b`'s start where they are `next` to each
/// other, and `a`'s start `b`'s end where they are `closing` the curve.
fn parted(a: &[Piece], b: &[Piece], next: bool, closing: bool) -> bool {
    let start = |r: &[Piece]| r[0].pts[0].p;
    let end = |r: &[Piece]| r[r.len() - 1].pts.last().expect("control points").p;
    let mut corners: Vec<[Vector3; 3]> = Vec::new();
    if next {
        corners.push([end(a), start(a), end(b)]);
    }
    if closing {
        corners.push([start(a), end(a), start(b)]);
    }
    let points = |r: &[Piece]| -> Vec<Vector3> {
        r.iter().flat_map(|p| p.pts.iter().map(|h| h.p)).collect()
    };
    let (pa, pb) = (points(a), points(b));
    corners.iter().any(|&[at, far_a, far_b]| {
        let (Some(da), Some(db)) = ((far_a - at).normalize(), (far_b - at).normalize()) else {
            return false;
        };
        let Some(n) = (da.get() - db.get()).normalize() else {
            return false;
        };
        let n = n.get();
        let shared = |p: Vector3| corners.iter().any(|c| c[0] == p);
        // On the side `way` of the plane, past rounding; or only not on
        // the other.
        let off = |ps: &[Vector3], way: f64, strictly: bool| {
            ps.iter().all(|&p| {
                let d = (p - at).dot(n) * way;
                let slack = 1e-14 * ((p - at).length() + at.length() * 1e-2);
                shared(p) || if strictly { d > slack } else { d >= 0.0 }
            })
        };
        off(&pa, 1.0, true) && off(&pb, -1.0, false) || off(&pa, 1.0, false) && off(&pb, -1.0, true)
    })
}

/// What two points near each other are the ends of.
enum Look {
    /// The tip of a cusp, whose outermost ends these are.
    Tip([f64; 2]),
    /// A spike: sides together for longer than two that only leave their
    /// corner tangent to each other, up to these ends at least.
    Spike([f64; 2]),
    /// Neither: the curve opens between them.
    Not,
}

/// The turns a curve makes over `range`.
struct Turn<'a> {
    curve: &'a Curve,
    range: [f64; 2],
    reach: f64,
    /// How long two sides leaving a corner tangent to each other stay
    /// within the reach: `sqrt(2 × size × reach)`, as faces do
    /// ([`super::check_intersections`]).
    long: f64,
}

impl<'a> Turn<'a> {
    fn new(curve: &'a Curve, range: [f64; 2], bounds: &Box3, reach: f64) -> Self {
        let size = bounds.min().distance(bounds.max());
        Self {
            curve,
            range,
            reach,
            long: crate::math::sqrt(2.0 * size * reach),
        }
    }

    /// What the curve does from `ta` to `tb`, or the other way round,
    /// through where it closes. Where it comes back beside the way it
    /// went, the two are moved out along it together, half as far again
    /// each time, for as long as it still does.
    fn look(&self, ta: f64, tb: f64, closing: bool) -> Look {
        let stretches = |ta: f64, tb: f64| -> Vec<[f64; 2]> {
            if closing {
                vec![[tb, self.range[1]], [self.range[0], ta]]
            } else {
                vec![[ta, tb]]
            }
        };
        let Some(mut whole) = self.folded(&stretches(ta, tb)) else {
            return Look::Not;
        };
        let (mut a, mut b) = (ta, tb);
        // Away from the turn: down from `a` and up from `b`, or for the
        // turn where it closes the other way.
        let out = if closing { 1.0 } else { -1.0 };
        loop {
            if whole > 2.0 * self.long {
                return Look::Spike([a, b]);
            }
            let step = (whole / 4.0).max(self.reach);
            let (Some(x), Some(y)) = (self.moved(a, out * step), self.moved(b, -out * step)) else {
                return Look::Tip([a, b]);
            };
            if x >= y {
                return Look::Tip([a, b]);
            }
            match self.folded(&stretches(x, y)) {
                Some(w) if w > whole => (a, b, whole) = (x, y, w),
                _ => return Look::Tip([a, b]),
            }
        }
    }

    /// The parameter `by` along the curve from `t`, by its speed there and
    /// corrected twice by the length that gave; `None` past the range.
    fn moved(&self, t: f64, by: f64) -> Option<f64> {
        const N: u32 = 8;
        let speed = self.curve.eval(t).d1.length();
        if speed <= 0.0 {
            return None;
        }
        let mut dt = by / speed;
        for _ in 0..2 {
            let to = t + dt;
            if !(self.range[0]..=self.range[1]).contains(&to) {
                return None;
            }
            let pts = (0..=N).map(|k| self.curve.point(t + dt * f64::from(k) / f64::from(N)));
            let pts: Vec<_> = pts.collect();
            let long: f64 = pts.windows(2).map(|w| w[0].distance(w[1])).sum();
            if long <= 0.0 {
                return None;
            }
            dt *= by.abs() / long;
        }
        let to = t + dt;
        (self.range[0]..=self.range[1]).contains(&to).then_some(to)
    }

    /// The length of the `stretches`, run on from each other, where they
    /// come back beside the way they went, each point within three reaches
    /// of the one as far from the other end. A loop opens between its
    /// ends, and a stretch run backwards and then forward again goes apart
    /// both ways from where it passes itself.
    fn folded(&self, stretches: &[[f64; 2]]) -> Option<f64> {
        const N: u32 = 64;
        let pts: Vec<Vector3> = stretches
            .iter()
            .filter(|s| s[1] > s[0])
            .flat_map(|&[a, b]| {
                (0..=N).map(move |k| {
                    self.curve
                        .point(a + (b - a) * f64::from(k) / f64::from(N))
                        .to_vector()
                })
            })
            .collect();
        if pts.is_empty() {
            return None;
        }
        let mut along = vec![0.0];
        for w in pts.windows(2) {
            along.push(along[along.len() - 1] + (w[1] - w[0]).length());
        }
        let whole = along[along.len() - 1];
        let at = |s: f64| {
            let k = along.partition_point(|&x| x < s).clamp(1, pts.len() - 1);
            let h = along[k] - along[k - 1];
            let f = if h > 0.0 { (s - along[k - 1]) / h } else { 0.0 };
            pts[k - 1] + (pts[k] - pts[k - 1]) * f
        };
        pts.iter()
            .zip(&along)
            .all(|(&p, &s)| (at(whole - s) - p).length() <= 3.0 * self.reach)
            .then_some(whole)
    }
}

/// How far apart two boxes are.
fn gap(a: &Box3, b: &Box3) -> f64 {
    let d = |lo: f64, hi: f64| (lo - hi).max(0.0);
    let along = |a: [f64; 2], b: [f64; 2]| d(a[0], b[1]).max(d(b[0], a[1]));
    let (p, q, r, s) = (a.min(), a.max(), b.min(), b.max());
    Vector3::new(
        along([p.x, q.x], [r.x, s.x]),
        along([p.y, q.y], [r.y, s.y]),
        along([p.z, q.z], [r.z, s.z]),
    )
    .length()
}

/// The diagonal of a piece's control box.
fn size(p: &Piece) -> f64 {
    let b = p.bounds();
    b.min().distance(b.max())
}

/// Whether consecutive pieces' control points only move forward along the
/// direction from their first to their last.
fn forward(run: &[Piece]) -> bool {
    let first = run[0].pts[0].p;
    let last = run[run.len() - 1].pts.last().expect("control points").p;
    let Some(along) = (last - first).normalize() else {
        return false;
    };
    let along = along.get();
    run.iter().all(|p| {
        p.pts.iter().all(|h| h.w > 0.0)
            && p.pts
                .windows(2)
                .all(|w| (w[1].p - w[0].p).dot(along) >= 0.0)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::{KnotVector, NurbsCurve, Point3};
    use crate::tol::LINEAR_RESOLUTION as RES;
    use std::sync::Arc;

    /// A curve of `degree` with single inner knots through `pts`' polygon.
    fn curve(degree: usize, pts: &[[f64; 3]]) -> (Curve, [f64; 2]) {
        let spans = pts.len() - degree;
        let knots: Vec<f64> = (0..=spans).map(|k| k as f64).collect();
        let mut mults = vec![1; knots.len()];
        mults[0] = degree + 1;
        mults[spans] = degree + 1;
        let kv = KnotVector::clamped(degree, &knots, &mults).unwrap();
        let pts = pts.iter().map(|p| Point3::new(p[0], p[1], p[2])).collect();
        let n = NurbsCurve::new(kv, pts, None).unwrap();
        (Curve::Nurbs(Arc::new(n)), [0.0, spans as f64])
    }

    #[test]
    fn a_curve_that_crosses_itself_is_found() {
        // A loop: at every size down to a micrometre.
        for size in [1.0, 1e-3, 2e-6] {
            let pts = [[0., 0., 0.], [3., 2., 0.], [-2., 2., 0.], [1., 0., 0.]];
            let (c, r) = curve(3, &pts.map(|p: [f64; 3]| p.map(|x| x * size)));
            let [a, b] = meets_itself(&c, r, false, RES).unwrap().expect("a loop");
            let d = c.point(a).distance(c.point(b));
            assert!(d <= 3.0 * RES, "{size}: {d}");
        }
        // Lifted a tenth of a millimetre apart, it passes itself by.
        let (c, r) = curve(
            3,
            &[[0., 0., 0.], [3., 2., 0.], [-2., 2., 1e-3], [1., 0., 1e-3]],
        );
        assert_eq!(meets_itself(&c, r, false, RES), Ok(None));
    }

    #[test]
    fn a_stretch_run_backwards_is_found() {
        // Forward, back by a micrometre, and on.
        let at = |x: f64| [x, 0.0, 0.0];
        let pts = [0.0, 0.01, 0.010_001, 0.01, 0.02].map(at);
        let (c, r) = curve(1, &pts);
        assert!(meets_itself(&c, r, false, RES).unwrap().is_some());
        // A pause isn't one.
        let (c, r) = curve(1, &[0.0, 0.01, 0.01, 0.02].map(at));
        assert_eq!(meets_itself(&c, r, false, RES), Ok(None));
    }

    #[test]
    fn a_curve_that_only_closes_isnt() {
        let ring = |n: usize, r: f64| -> Vec<[f64; 3]> {
            (0..=n)
                .map(|k| {
                    let (s, c) = crate::math::sin_cos(std::f64::consts::TAU * k as f64 / n as f64);
                    [r * c, r * s, 0.0]
                })
                .collect()
        };
        for (n, r) in [(4, 1.0), (7, 0.02), (400, 100.0)] {
            let mut pts = ring(n, r);
            let first = pts[0];
            *pts.last_mut().unwrap() = first;
            for degree in [1, 2, 3] {
                let (c, range) = curve(degree, &pts);
                assert_eq!(meets_itself(&c, range, true, RES), Ok(None), "{n} {degree}");
                // Ends that meet on an edge that isn't closed do count.
                assert!(meets_itself(&c, range, false, RES).unwrap().is_some());
            }
        }
        // A corner of thirty degrees, and a helix of close turns.
        let (c, r) = curve(1, &[[0., 0., 0.], [1., 0., 0.], [0., 0.5, 0.]]);
        assert_eq!(meets_itself(&c, r, false, RES), Ok(None));
        let coil: Vec<[f64; 3]> = (0..=240)
            .map(|k| {
                let (s, c) = crate::math::sin_cos(std::f64::consts::TAU * f64::from(k) / 24.0);
                [0.01 * c, 0.01 * s, 1e-5 * f64::from(k) / 24.0]
            })
            .collect();
        let (c, r) = curve(3, &coil);
        assert_eq!(meets_itself(&c, r, false, RES), Ok(None));
    }

    /// A closed curve of `sides` from a corner of `angle` at the origin
    /// round and back, `size` long: straight sides, or with `cusp` sides
    /// that leave the corner tangent to each other.
    fn section(angle: f64, size: f64, cusp: bool) -> Vec<[f64; 3]> {
        let h = |x: f64| {
            if cusp { angle * x * x } else { angle * x / 2.0 }
        };
        let side = [0.0, 0.05, 0.2, 0.5, 0.8];
        let up = side.map(|x| [x * size, h(x) * size, 0.0]);
        let down = side.map(|x| [x * size, -h(x) * size, 0.0]);
        let nose = [[1.05 * size, 0.0, 0.0]];
        up.into_iter()
            .chain(nose)
            .chain(down.into_iter().rev())
            .collect()
    }

    /// Near a sharp corner a curve's two sides are within the resolution
    /// of each other for far more than it; they only meet at the corner.
    #[test]
    fn a_sharp_corner_isnt() {
        for size in [1e-2, 1.0] {
            for angle in [0.3, 0.05, 1e-2, 2e-3] {
                for cusp in [false, true] {
                    for degree in [2, 3] {
                        let pts = section(angle, size, cusp);
                        let (c, r) = curve(degree, &pts);
                        let what = format!("{size} {angle} {cusp} {degree}");
                        assert_eq!(meets_itself(&c, r, true, RES), Ok(None), "closes: {what}");
                    }
                    // The corner in the middle: a polyline of the same.
                    let mut pts = section(angle, size, cusp);
                    pts.pop();
                    pts.rotate_left(5);
                    let (c, r) = curve(1, &pts);
                    let what = format!("{size} {angle} {cusp}");
                    assert_eq!(meets_itself(&c, r, false, RES), Ok(None), "within: {what}");
                }
            }
        }
    }

    /// Sides that cross beside the corner they leave, or a spike that runs
    /// back along itself, do meet.
    #[test]
    fn sides_that_cross_beside_a_corner_are_found() {
        for size in [1e-2, 1.0] {
            // Up side starts below the down side and crosses it.
            let pts = [
                [0.0, 0.0, 0.0],
                [0.1, -0.02, 0.0],
                [0.5, 0.1, 0.0],
                [1.0, 0.0, 0.0],
                [0.5, -0.1, 0.0],
                [0.1, 0.02, 0.0],
                [0.0, 0.0, 0.0],
            ]
            .map(|p: [f64; 3]| p.map(|x| x * size));
            let (c, r) = curve(1, &pts);
            assert!(meets_itself(&c, r, true, RES).unwrap().is_some());
            let spike = [[0., 0., 0.], [1., 0., 0.], [0.5, 0., 0.], [0.5, 1., 0.]]
                .map(|p: [f64; 3]| p.map(|x| x * size));
            let (c, r) = curve(1, &spike);
            assert!(meets_itself(&c, r, false, RES).unwrap().is_some());
        }
    }

    /// #2484's review: a wing's section, a periodic cubic that closes at
    /// its trailing edge, and the same started at its nose, so the corner
    /// is in the middle; at the resolution and at the tolerance a file may
    /// leave an edge.
    #[test]
    fn a_wing_sections_trailing_edge_isnt() {
        for te in [1.0f64, 3.0, 5.5, 12.0] {
            for chord in [0.01, 0.05, 1.0] {
                for reach in [RES, 1e-6, 1e-4] {
                    let t = 0.3 * crate::math::tan(te.to_radians() / 2.0);
                    let half = [[1.0, 0.0], [0.7, t], [0.35, 0.09], [0.0, 0.07], [0.0, 0.0]];
                    let up = half.map(|[x, y]| [x * chord, y * chord, 0.0]);
                    let down = half.map(|[x, y]| [x * chord, -y * chord, 0.0]);
                    let ring: Vec<_> = up
                        .into_iter()
                        .chain(down.into_iter().rev().skip(1))
                        .collect();
                    // Through the corner: down the lower side, out the upper.
                    let through: Vec<_> = down
                        .into_iter()
                        .rev()
                        .chain(up.into_iter().skip(1))
                        .collect();
                    for (pts, closed) in [(ring, true), (through.clone(), true), (through, false)] {
                        let corner = !closed || pts[0][0] == 0.0;
                        let (c, r) = if corner {
                            cornered(&pts)
                        } else {
                            curve(3, &pts)
                        };
                        if !closed {
                            // Open: without the end that meets the start.
                            let r = [r[0], r[1] - 0.25];
                            assert_eq!(meets_itself(&c, r, false, reach), Ok(None));
                            continue;
                        }
                        let got = meets_itself(&c, r, true, reach);
                        assert_eq!(got, Ok(None), "{te} {chord} {reach} {corner}");
                    }
                }
            }
        }
    }

    /// #2484's review, two bodies of Voron's V0.2R1: an open edge whose
    /// ends, two vertices, are 1.39 um apart on a tolerance of 1.69. That
    /// is where it nearly closes, whatever the angle it does so at; so are
    /// ends a little farther apart (#2498), where bits of the two sides
    /// still count as near. The section is turned off the axes, so that the
    /// bits' boxes reach across the gap. Ends at one place on an edge that
    /// isn't closed still count.
    #[test]
    fn ends_near_the_tolerance_arent() {
        let reach = 1.69e-6;
        for (size, times) in [0.005, 1.0]
            .into_iter()
            .flat_map(|s| [0.82, 1.01, 1.3, 1.6, 2.0, 2.5, 3.0].map(|t| (s, t)))
        {
            let gap = times * reach;
            for angle in [2e-3, 0.05, 0.3, 1.5] {
                for cusp in [false, true] {
                    for degree in [2, 3] {
                        for turned in [false, true] {
                            let mut pts = section(angle, size, cusp);
                            let half = pts.len() / 2;
                            for (k, p) in pts.iter_mut().enumerate() {
                                p[1] += if k < half { gap / 2.0 } else { -gap / 2.0 };
                                if turned {
                                    let [x, y, _] = *p;
                                    *p = [0.8 * x - 0.6 * y, 0.6 * x + 0.8 * y, 0.0];
                                }
                            }
                            let (c, r) = curve(degree, &pts);
                            let what = format!("{size} {times} {angle} {cusp} {degree} {turned}");
                            assert_eq!(meets_itself(&c, r, false, reach), Ok(None), "{what}");
                        }
                    }
                }
            }
            // A figure of eight that crosses itself on the way there does.
            let pts = [
                [0., 0.],
                [1., -1.],
                [2., 0.],
                [3., 1.],
                [4., 0.],
                [3., -1.],
                [2., 0.],
                [1., 1.],
                [0., 0.],
            ];
            let mut pts = pts.map(|p: [f64; 2]| [p[0] * size, p[1] * size, 0.0]);
            pts[0][1] += gap;
            let (c, r) = curve(3, &pts);
            assert!(meets_itself(&c, r, false, reach).unwrap().is_some());
        }
    }

    /// A cubic of nine points with a corner at the middle one.
    fn cornered(pts: &[[f64; 3]]) -> (Curve, [f64; 2]) {
        let kv = KnotVector::clamped(3, &[0.0, 1.0, 2.0, 3.0, 4.0], &[4, 1, 3, 1, 4]).unwrap();
        let pts = pts.iter().map(|p| Point3::new(p[0], p[1], p[2])).collect();
        let n = NurbsCurve::new(kv, pts, None).unwrap();
        (Curve::Nurbs(Arc::new(n)), [0.0, 4.0])
    }
}
