//! Edges that meet themselves.
//!
//! An edge's curve may touch itself only where it closes. A spline that
//! doesn't is found on its Bézier pieces: control points that only move
//! forward along some direction make a stretch that can't meet itself (a
//! plane crosses a curve no more often than its control polygon, weights
//! being positive), and stretches whose control hulls are apart can't meet
//! each other, so both answers "it doesn't" are certified. What is left is
//! halved until it is smaller than the resolution. Two such bits near each
//! other, with the curve between them going well away and coming back, are
//! where it meets itself: a crossing, or a stretch run backwards.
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
/// said. `closed`: the ends of `range` are one point.
pub(crate) fn meets_itself(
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
                pts: p.pts.clone(),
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
            if away(&[[ta, tb]]) && (!closed || away(&[[range[0], ta], [tb, range[1]]])) {
                return Ok(Some([ta, tb]));
            }
            continue;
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
}
