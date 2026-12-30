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
//!   there is folded, has a new one only if it is surely longer.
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
    /// The curve's length from one of the places to the other.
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
        // Where a fold is found is a matter of halving: its length may be
        // off by a factor.
        let slack = 10.0 * reach(x);
        let longer = |f: &Fold| match f {
            Fold::None => true,
            Fold::Long(was) => long > 2.0 * was + slack,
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

fn fold(body: &Body, e: &Edge) -> Fold {
    let c = &body.curves[e.curve];
    match meets_itself(c, e.interval, e.start == e.end, reach(e)) {
        Ok(None) => Fold::None,
        Err(Unsettled) => Fold::Unsettled,
        Ok(Some([a, b])) => {
            const N: u32 = 64;
            let at = |k: u32| c.point(a + (b - a) * f64::from(k) / f64::from(N));
            Fold::Long((0..N).map(|k| at(k).distance(at(k + 1))).sum())
        }
    }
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
