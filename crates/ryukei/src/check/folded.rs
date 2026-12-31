//! Folds an operation made: edges of its result that meet themselves
//! ([`super::meets_itself`]), but for those its input already had (#2498).
//!
//! An imported body may have an edge that runs back along itself for part
//! of a micrometre. That isn't the fault of an edit elsewhere on it, so
//! only a fold that is surely the edit's is one:
//!
//! - an edge on the same curve as one of the input's, moved at most, and
//!   over no more of it, has no fold that one hadn't;
//! - on another curve, an edge the input had without a fold has a new one;
//! - one that was folded, or has no namesake in the input while some edge
//!   there is folded, has a new one only if its longest is surely longer.
//!
//! Where that can't be told, and where an edge can't be settled, nothing
//! is said.

use super::{Unsettled, meets_itself};
use crate::geom::{Curve, Point3};
use crate::tol::LINEAR_RESOLUTION;
use crate::topo::{Body, Edge, EdgeId, EntityId};
use crate::work::Meter;

/// How an edge meets itself.
enum Fold {
    /// It doesn't.
    None,
    /// The curve's length from one of the places to the other, at its
    /// longest fold.
    Long(f64),
    Unsettled,
}

/// The first edge of `out` with a fold that `input` didn't have.
pub(crate) fn newly_folded(out: &Body, input: &Body, m: &Meter) -> Option<EdgeId> {
    let namesake = |x: &Edge| match input.by_name(x.name) {
        Some(EntityId::Edge(o)) => Some(o),
        _ => None,
    };
    let kept = |x: &Edge, o: EdgeId| {
        let o = &input.edges[o];
        o.interval[0] <= x.interval[0]
            && x.interval[1] <= o.interval[1]
            && congruent(&input.curves[o.curve], &out.curves[x.curve])
    };
    let edges: Vec<EdgeId> = out
        .edges()
        .filter(|&e| {
            let x = &out.edges[e];
            matches!(out.curves[x.curve], Curve::Nurbs(_))
                && !namesake(x).is_some_and(|o| kept(x, o))
        })
        .collect();
    let folded = m.par_map(&edges, |_, &e| (e, fold(out, &out.edges[e])));
    let mut were: Option<Vec<(EdgeId, Fold)>> = None;
    folded.into_iter().find_map(|(e, f)| {
        let Fold::Long(long) = f else { return None };
        let x = &out.edges[e];
        if input.edges().any(|o| kept(x, o)) {
            return None;
        }
        let were = were.get_or_insert_with(|| {
            let edges: Vec<EdgeId> = input.edges().collect();
            m.par_map(&edges, |_, &o| (o, fold(input, &input.edges[o])))
        });
        // Lengths are measured on samples, and only what is surely longer
        // counts.
        let slack = 10.0 * reach(x);
        let longer = |f: &Fold| match f {
            Fold::None => true,
            Fold::Long(was) => long > 1.25 * was + slack,
            Fold::Unsettled => false,
        };
        let new = match namesake(x) {
            Some(o) => were.iter().filter(|w| w.0 == o).all(|w| longer(&w.1)),
            None => were.iter().all(|w| longer(&w.1)),
        };
        new.then_some(e)
    })
}

fn reach(e: &Edge) -> f64 {
    e.tolerance.get().max(LINEAR_RESOLUTION)
}

/// The most folds of one edge measured, in order along it.
const FOLDS: usize = 16;

fn fold(body: &Body, e: &Edge) -> Fold {
    let c = &body.curves[e.curve];
    let reach = reach(e);
    let (mut from, mut closed) = (e.interval[0], e.start == e.end);
    let mut long: Option<f64> = None;
    // A longer one may lie further along.
    for _ in 0..FOLDS {
        match meets_itself(c, [from, e.interval[1]], closed, reach) {
            Ok(None) => break,
            Err(Unsettled) => return Fold::Unsettled,
            Ok(Some(at)) => {
                let at = whole(c, e.interval, at, reach);
                long = Some(long.unwrap_or(0.0).max(length(c, at)));
                (from, closed) = (at[1], false);
            }
        }
        if from >= e.interval[1] {
            break;
        }
    }
    long.map_or(Fold::None, Fold::Long)
}

/// The curve's length between two parameters.
fn length(c: &Curve, [a, b]: [f64; 2]) -> f64 {
    const N: u32 = 256;
    let at = |k: u32| c.point(a + (b - a) * f64::from(k) / f64::from(N));
    (0..N).map(|k| at(k).distance(at(k + 1))).sum()
}

/// The ends of the whole of a run back, two places of which are `at`: from
/// the first the curve is followed back for as long as what comes after
/// the second lies along it. A loop, which crosses itself at one place,
/// stays as it is.
fn whole(c: &Curve, range: [f64; 2], at: [f64; 2], reach: f64) -> [f64; 2] {
    let (Curve::Nurbs(n), [mut a, mut b]) = (c, at) else {
        return at;
    };
    // Steps grow until one goes too far, and then shrink.
    let speed = (length(c, at) / (b - a)).max(f64::MIN_POSITIVE);
    let least = reach / speed;
    let (mut step, mut grows) = (10.0 * least, true);
    while step >= least && a > range[0] {
        let to = (a - step).max(range[0]);
        let p = c.point(to);
        let along = n.part([b, range[1]]).ok().map(|n| n.project(p));
        match along {
            Some(x) if x.distance <= 3.0 * reach => {
                (a, b) = (to, x.param.max(b));
                if b >= range[1] {
                    break;
                }
                if grows {
                    step *= 2.0;
                }
            }
            _ => (step, grows) = (step / 2.0, false),
        }
    }
    [a, b]
}

/// Whether `b` is `a`, moved at most: the same knots and weights, and
/// control points as far from each other.
fn congruent(a: &Curve, b: &Curve) -> bool {
    if a == b {
        return true;
    }
    let (Curve::Nurbs(a), Curve::Nurbs(b)) = (a, b) else {
        return false;
    };
    if a.knots() != b.knots() || a.weights() != b.weights() {
        return false;
    }
    let (p, q): (Vec<Point3>, Vec<Point3>) =
        (a.control_points().collect(), b.control_points().collect());
    p.len() == q.len()
        && (0..p.len()).all(|i| {
            (0..i).all(|j| (p[i].distance(p[j]) - q[i].distance(q[j])).abs() <= LINEAR_RESOLUTION)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::euler::{set_curve, set_pcurve, set_point};
    use crate::geom::{Curve2, KnotVector, NurbsCurve, NurbsCurve2, Point2, Rigid, Vector3};
    use crate::name::{Name, OpKey};
    use crate::topo::Pcurve;
    use std::sync::Arc;

    /// A block, its first edge run back along itself by `back` halfway
    /// along, or a straight spline for none; and that edge.
    fn block(key: u128, back: f64) -> (Body, EdgeId) {
        let (mut b, _) =
            crate::primitive::block(OpKey(key), 0.03, 0.02, 0.01, &Rigid::IDENTITY).unwrap();
        let e = b.edges().next().unwrap();
        spline(&mut b, e, back);
        (b, e)
    }

    fn spline(b: &mut Body, e: EdgeId, back: f64) {
        let [p, q] = [b.edges[e].start, b.edges[e].end].map(|v| b.vertices[v].point);
        let long = p.distance(q);
        let at = |s: f64| p + (q - p) * (s / long);
        let h = long / 2.0;
        let pts = vec![
            p,
            at(0.4 * h),
            at(h),
            at(h + back),
            at(h - back),
            at(h + 2.0 * back),
            at(1.5 * h),
            q,
        ];
        let kv = KnotVector::clamped(2, &[0., 1., 2., 3., 4., 5., 6.], &[3, 1, 1, 1, 1, 1, 3]);
        let kv = kv.unwrap();
        let c = NurbsCurve::new(kv.clone(), pts.clone(), None).unwrap();
        let c = b.add_curve(Curve::Nurbs(Arc::new(c)));
        set_curve(b, e, c, [0.0, 6.0]).unwrap();
        for f in b.edge_fins(e).collect::<Vec<_>>() {
            let face = b.loops[b.fins[f].loop_].face;
            let on = |p: &Point3| b.surfaces[b.faces[face].surface].project(*p).param;
            let uv = pts.iter().map(|p| Point2::new(on(p).0, on(p).1)).collect();
            let c = NurbsCurve2::new(kv.clone(), uv, None).unwrap();
            let curve = b.add_curve2(Curve2::Nurbs2(Arc::new(c)));
            let map = [0.0, 1.0];
            set_pcurve(b, f, Some(Pcurve { curve, map })).unwrap();
        }
    }

    fn new(out: &Body, input: &Body) -> Option<EdgeId> {
        // unmetered: a test of a block
        newly_folded(out, input, &Meter::free())
    }

    #[test]
    fn a_fold_the_input_had_isnt_new() {
        for back in [3e-7, 1e-4] {
            let (b, e) = block(1, back);
            assert!(matches!(fold(&b, &b.edges[e]), Fold::Long(_)), "{back}");
            assert_eq!(new(&b, &b), None);
            // Moved, under other names.
            let (mut moved, _) = block(2, back);
            let by = Vector3::new(0.004, -0.003, 0.002);
            for v in moved.vertices().collect::<Vec<_>>() {
                let p = moved.vertices[v].point;
                set_point(&mut moved, v, p + by).unwrap();
            }
            spline(&mut moved, e, back);
            assert_eq!(new(&moved, &b), None);
            // On a curve that isn't the same, its fold no longer.
            let (other, _) = block(1, back * 0.9);
            assert_eq!(new(&other, &b), None);
        }
    }

    /// #2484's review: an edge that keeps its short fold and gains a long
    /// one after it.
    #[test]
    fn a_longer_fold_past_the_old_one_is_new() {
        // unmetered: a test of a block
        let m = Meter::free();
        let with = |second: f64| {
            let (mut b, e) = block(1, 0.0);
            let [p, q] = [b.edges[e].start, b.edges[e].end].map(|v| b.vertices[v].point);
            let at = |s: f64| p + (q - p) * s;
            let back = |s: f64, d: f64| [s, s + d, s - d, s];
            let s = [vec![0.0, 0.1], back(0.3, 2e-4).to_vec(), vec![0.5]];
            let s = s.concat().into_iter().chain(back(0.7, second));
            let pts: Vec<_> = s.chain([0.9, 1.0]).map(at).collect();
            let n = pts.len() - 2;
            let knots: Vec<f64> = (0..=n).map(|k| k as f64).collect();
            let mut mults = vec![1; n + 1];
            (mults[0], mults[n]) = (3, 3);
            let kv = KnotVector::clamped(2, &knots, &mults).unwrap();
            let c = NurbsCurve::new(kv, pts, None).unwrap();
            let c = b.add_curve(Curve::Nurbs(Arc::new(c)));
            set_curve(&mut b, e, c, [0.0, n as f64]).unwrap();
            (b, e)
        };
        let (old, e) = with(0.0);
        assert!(matches!(fold(&old, &old.edges[e]), Fold::Long(_)));
        assert_eq!(newly_folded(&with(2e-2).0, &old, &m), Some(e));
        assert_eq!(newly_folded(&old, &with(2e-2).0, &m), None);
    }

    #[test]
    fn a_fold_the_edit_made_or_lengthened_is() {
        let (clean, e) = block(1, 0.0);
        assert_eq!(new(&clean, &clean), None);
        let (folded, _) = block(1, 3e-7);
        assert_eq!(new(&folded, &clean), Some(e));
        let (longer, _) = block(1, 3e-6);
        assert_eq!(new(&longer, &folded), Some(e));
        // So under names the input doesn't have.
        let (named, _) = block(2, 3e-6);
        assert_eq!(new(&named, &clean), Some(e));
        assert_eq!(new(&named, &folded), Some(e));
        // Another edge's fold excuses no edge that had none.
        let (mut second, _) = block(1, 1e-4);
        let other = second.edges().nth(1).unwrap();
        let input = second.clone();
        spline(&mut second, other, 3e-7);
        assert_ne!(input.edges[other].name, Name::from_u128(0));
        assert_eq!(new(&second, &input), Some(other));
    }

    /// #2484's review: a run back is measured to its ends, far past where
    /// the search for one stops looking (49 um here), so one that grows is
    /// seen to.
    #[test]
    fn a_run_back_is_measured_whole() {
        // unmetered: a test of a block
        let m = Meter::free();
        // How far the edge falls behind the farthest it has been.
        let truth = |b: &Body, e: EdgeId| {
            let c = &b.curves[b.edges[e].curve];
            let (mut far, mut back) = (0.0f64, 0.0f64);
            for k in 0..=60_000 {
                let s = c.point(0.0).distance(c.point(f64::from(k) / 1e4));
                far = far.max(s);
                back = back.max(far - s);
            }
            back
        };
        for old in [1e-6, 2e-5, 3e-4] {
            let (input, e) = block(1, old);
            for times in [1.0, 2.0, 20.0] {
                let (out, _) = block(1, old * times);
                let Fold::Long(long) = fold(&out, &out.edges[e]) else {
                    panic!("{old} {times}: no fold");
                };
                let there_and_back = 2.0 * truth(&out, e);
                assert!(
                    (long - there_and_back).abs() <= 0.05 * there_and_back + 1e-7,
                    "{old} {times}: {long} of {there_and_back}"
                );
                let new = newly_folded(&out, &input, &m).is_some();
                assert_eq!(new, times > 1.0, "{old} {times}");
            }
        }
    }

    /// As the offsets and tweaks ask it, of a body sound but for its fold.
    #[test]
    fn a_result_with_a_new_fold_is_refused() {
        // unmetered: a test of a block
        let m = Meter::free();
        let judge = |out: &Body, input: &Body| crate::offset::build::judge(out, input, &m);
        let [clean, folded, longer] = [0.0, 1e-5, 1e-3].map(|back| block(1, back).0);
        for b in [&clean, &folded, &longer] {
            assert_eq!(crate::check::check(b), []);
            assert_eq!(judge(b, b), Ok(()));
        }
        assert_eq!(judge(&clean, &longer), Ok(()));
        for (out, input) in [(&folded, &clean), (&longer, &clean), (&longer, &folded)] {
            let e = judge(out, input).unwrap_err();
            let crossing = |e: &crate::Error| {
                matches!(
                    e,
                    crate::Error::InvalidOffset(crate::OffsetError::SelfIntersecting { .. })
                )
            };
            assert!(crossing(&e), "{e:?}");
        }
    }
}
