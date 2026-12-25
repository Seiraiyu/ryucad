//! Where image pieces meet (design 326, phase 3): every pair whose boxes
//! overlap is met by certified plane-curve crossings, and each piece is
//! cut at every crossing, touch and overlap end. A pair whose crossings
//! can't be certified is halved; what stays uncertain is cut at its ends
//! and flagged.

use super::{Image, ImageCurve, tangent};
use crate::geom::intersect2::{Meet2, view_crossings_in};
use crate::geom::{Box2, Box3, Point3};
use crate::intersect::broad::BoxTree;
use crate::tol::LINEAR_RESOLUTION;
use crate::work::Meter;

/// How many times a pair whose crossings can't be certified is halved
/// each way before its stretches are cut at their ends and flagged.
const MEET_DEPTH: u32 = 3;

/// Two image pieces whose images run together, each over a stretch of
/// its 3D curve's parameter (increasing).
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Overlap {
    pub(super) a: usize,
    pub(super) ra: [f64; 2],
    pub(super) b: usize,
    pub(super) rb: [f64; 2],
}

/// What meeting every pair found, by image piece.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Events {
    /// 3D parameters to cut at.
    pub(super) cuts: Vec<Vec<f64>>,
    /// 3D stretches where a crossing couldn't be certified.
    pub(super) unsure: Vec<Vec<[f64; 2]>>,
    pub(super) overlaps: Vec<Overlap>,
}

/// What one pair found.
#[derive(Default)]
struct Met {
    a: Vec<f64>,
    b: Vec<f64>,
    a_unsure: Vec<[f64; 2]>,
    b_unsure: Vec<[f64; 2]>,
    overlaps: Vec<([f64; 2], [f64; 2])>,
}

/// An image-plane box as a flat box, grown by `grow`, for the box tree.
pub(super) fn flat(b: Box2, grow: f64) -> Box3 {
    let (lo, hi) = (b.min(), b.max());
    Box3::new(
        Point3::new(lo.x - grow, lo.y - grow, 0.0),
        Point3::new(hi.x + grow, hi.y + grow, 0.0),
    )
}

/// The events of every image piece in `imgs` (each with its curve's
/// tolerance) against every other.
pub(super) fn events(imgs: &[(&ImageCurve, f64)], m: &Meter) -> Events {
    crate::timing::timed(crate::timing::Phase::Events, || events_in(imgs, m))
}

fn events_in(imgs: &[(&ImageCurve, f64)], m: &Meter) -> Events {
    let boxes: Vec<(Box3, usize)> = imgs
        .iter()
        .enumerate()
        .filter(|(_, (ic, _))| !matches!(ic.image, Image::Point(_)))
        .map(|(i, (ic, tol))| (flat(ic.bounds(), *tol), i))
        .collect();
    let pairs = BoxTree::new(boxes).self_pairs();
    let met = m.par_map(&pairs, |m, &(a, b)| {
        let tol = imgs[a].1.max(imgs[b].1).max(LINEAR_RESOLUTION);
        let mut out = Met::default();
        let (ia, ib) = (imgs[a].0, imgs[b].0);
        crate::timing::timed(crate::timing::Phase::Meet, || {
            meet(ia, ia.range, ib, ib.range, tol, 0, m, &mut out)
        });
        out
    });
    let n = imgs.len();
    let mut ev = Events {
        cuts: vec![Vec::new(); n],
        unsure: vec![Vec::new(); n],
        overlaps: Vec::new(),
    };
    for (&(a, b), mt) in pairs.iter().zip(met) {
        ev.cuts[a].extend(mt.a);
        ev.cuts[b].extend(mt.b);
        ev.unsure[a].extend(mt.a_unsure);
        ev.unsure[b].extend(mt.b_unsure);
        for (ra, rb) in mt.overlaps {
            ev.overlaps.push(Overlap { a, ra, b, rb });
        }
    }
    ev
}

fn sorted([a, b]: [f64; 2]) -> [f64; 2] {
    if a <= b { [a, b] } else { [b, a] }
}

fn halves([r0, r1]: [f64; 2]) -> [[f64; 2]; 2] {
    let mid = (r0 + r1) / 2.0;
    [[r0, mid], [mid, r1]]
}

/// Meets `a` over its 3D stretch `ra` with `b` over `rb`.
#[allow(clippy::too_many_arguments)]
fn meet(
    a: &ImageCurve,
    ra: [f64; 2],
    b: &ImageCurve,
    rb: [f64; 2],
    tol: f64,
    depth: u32,
    m: &Meter,
    out: &mut Met,
) {
    // A pair of stretches met. Halted, `work::run` reports it.
    if m.charge(1).is_err() {
        return;
    }
    let (Image::Curve { curve: ca, map: ma }, Image::Curve { curve: cb, map: mb }) =
        (&a.image, &b.image)
    else {
        return;
    };
    let sub_a = ImageCurve {
        image: a.image.clone(),
        range: ra,
    };
    let sub_b = ImageCurve {
        image: b.image.clone(),
        range: rb,
    };
    let (sa, sb) = (ra.map(|t| ma.apply(t)), rb.map(|t| mb.apply(t)));
    // A tangent end decided once (ryukei 36.E, #2035), the rest met by
    // the subdivision; any of the rest uncertain, the pair as it always
    // was.
    let off = NO_TANGENT.with(|x| x.get());
    if let Some(c) = (!off).then(|| tangent::tangent_end((ca, sa), (cb, sb), tol, m)).flatten() {
        let mut met = Met::default();
        met.a.push(sub_a.param_of(c.ta));
        met.b.push(sub_b.param_of(c.tb));
        // The stretches of `r` outside `n`, increasing.
        let outside = |r: [f64; 2], n: [f64; 2]| {
            let [lo, hi] = sorted(r);
            [[lo, n[0]], [n[1], hi]]
                .into_iter()
                .filter(|s| s[0] < s[1])
                .collect::<Vec<_>>()
        };
        // `a` outside its neighbourhood against all of `b`, and `a`'s
        // neighbourhood against `b` outside its own.
        let rest: Vec<([f64; 2], [f64; 2])> = outside(sa, c.na)
            .into_iter()
            .map(|s| (s, sorted(sb)))
            .chain(outside(sb, c.nb).into_iter().map(|t| (c.na, t)))
            .collect();
        let mut whole = true;
        for (s, t) in rest {
            match view_crossings_in((ca, s), (cb, t), tol, m) {
                Some(found) => record(found, &sub_a, &sub_b, &mut met),
                None => {
                    whole = false;
                    break;
                }
            }
        }
        if whole {
            if std::env::var("PROBE_BOUND").is_ok() {
                bound_probe(a, ra, b, rb, tol, depth, &c, &sub_a, &sub_b);
            }
            out.a.extend(met.a);
            out.b.extend(met.b);
            out.overlaps.extend(met.overlaps);
            return;
        }
        if m.halted() {
            return;
        }
    }
    match view_crossings_in((ca, sa), (cb, sb), tol, m) {
        Some(found) => record(found, &sub_a, &sub_b, out),
        None if m.halted() => {}
        None if depth < MEET_DEPTH => {
            for ha in halves(ra) {
                for hb in halves(rb) {
                    meet(a, ha, b, hb, tol, depth + 1, m, out);
                }
            }
        }
        None => {
            out.a.extend(ra);
            out.b.extend(rb);
            out.a_unsure.push(ra);
            out.b_unsure.push(rb);
        }
    }
}

thread_local! {
    static NO_TANGENT: core::cell::Cell<bool> = const { core::cell::Cell::new(false) };
}

/// Scratch (36.E's length rule): main's meeting of this pair, without the
/// certificate, and each curve's distance from main's touch (or the far
/// end of main's unsure stretch about the point) to the shared point; a
/// curve main didn't cut near the point gives the band.
#[allow(clippy::too_many_arguments)]
fn bound_probe(
    a: &ImageCurve,
    ra: [f64; 2],
    b: &ImageCurve,
    rb: [f64; 2],
    tol: f64,
    depth: u32,
    c: &tangent::TangentEnd,
    sub_a: &ImageCurve,
    sub_b: &ImageCurve,
) {
    NO_TANGENT.with(|x| x.set(true));
    let mut old = Met::default();
    // unmetered: a probe
    meet(a, ra, b, rb, tol, depth, &Meter::free(), &mut old);
    NO_TANGENT.with(|x| x.set(false));
    let q = c.at;
    let side = |img: &ImageCurve, cuts: &[f64], unsure: &[[f64; 2]], at: f64, n: [f64; 2]| -> (f64, &'static str) {
        let d = |t: f64| (img.point(t).to_vector() - q).length();
        let [n0, n1] = sorted(n.map(|s| img.param_of(s)));
        for r in unsure {
            if r[0] - 1e-12 <= at && at <= r[1] + 1e-12 {
                return (d(r[0]).max(d(r[1])), "unsure");
            }
        }
        let near = cuts
            .iter()
            .filter(|&&t| n0 <= t && t <= n1)
            .map(|&t| d(t))
            .fold(f64::INFINITY, f64::min);
        if near.is_finite() {
            (near, "touch")
        } else {
            (c.band, "band")
        }
    };
    let (da, ka) = side(sub_a, &old.a, &old.a_unsure, sub_a.param_of(c.ta), c.na);
    let (db, kb) = side(sub_b, &old.b, &old.b_unsure, sub_b.param_of(c.tb), c.nb);
    eprintln!("BOUND {da:.6e} {ka} {db:.6e} {kb} band {:.3e}", c.band);
}

/// What the subdivision found on a pair of stretches, as cuts and
/// overlaps in their 3D parameters.
fn record(found: Vec<Meet2>, sub_a: &ImageCurve, sub_b: &ImageCurve, out: &mut Met) {
    for meeting in found {
        match meeting {
            Meet2::Point { ta, tb, .. } => {
                out.a.push(sub_a.param_of(ta));
                out.b.push(sub_b.param_of(tb));
            }
            Meet2::Overlap { ta, tb } => {
                let (pa, pb) = (
                    sorted(ta.map(|s| sub_a.param_of(s))),
                    sorted(tb.map(|s| sub_b.param_of(s))),
                );
                out.a.extend(pa);
                out.b.extend(pb);
                out.overlaps.push((pa, pb));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::{Circle, Curve, Frame, Line, Point3, Vector3};
    use crate::project::{View, project_curve};
    use core::f64::consts::TAU;

    fn front() -> View {
        View::new(Vector3::new(0.0, -1.0, 0.0), Vector3::new(0.0, 0.0, 1.0)).unwrap()
    }

    #[test]
    fn two_crossing_segments_cut_each_other_once() {
        let a = Curve::Line(
            Line::new(Point3::new(0.0, 0.0, 0.5), Vector3::new(1.0, 0.0, 0.0)).unwrap(),
        );
        let b = Curve::Line(
            Line::new(Point3::new(0.5, 0.3, 0.0), Vector3::new(0.0, 0.0, 1.0)).unwrap(),
        );
        let ia = project_curve(&a, [0.0, 1.0], &front()).unwrap().remove(0);
        let ib = project_curve(&b, [0.0, 1.0], &front()).unwrap().remove(0);
        // unmetered: a unit test
        let ev = events(&[(&ia, 1e-8), (&ib, 1e-8)], &Meter::free());
        for cuts in &ev.cuts {
            assert_eq!(cuts.len(), 1, "{ev:?}");
            assert!((cuts[0] - 0.5).abs() < 1e-12);
        }
        assert!(ev.overlaps.is_empty());
    }

    /// A unit circle about `(0, 1)` over `range` as an image, its 3D
    /// parameter its own, and `y = k x² / 4` over `x ∈ [0, 1]` from the
    /// origin, tangent to the circle there (ryukei 36.E's fixtures).
    fn rim_and_end(range: [f64; 2], k: f64) -> (ImageCurve, ImageCurve) {
        use crate::geom::{Circle2, Curve2, Frame2, KnotVector, NurbsCurve2, Point2, Vector2};
        use crate::project::ImageMap;
        let f = Frame2::new(Point2::new(0.0, 1.0), Vector2::new(1.0, 0.0), true).unwrap();
        let circle = Curve2::Circle2(Circle2::new(f, 1.0).unwrap());
        let kv = KnotVector::clamped(2, &[0.0, 1.0], &[3, 3]).unwrap();
        let pts = [(0.0, 0.0), (0.5, 0.0), (1.0, k / 4.0)]
            .map(|(x, y)| Point2::new(x, y))
            .to_vec();
        let par = Curve2::Nurbs2(std::sync::Arc::new(
            NurbsCurve2::new(kv, pts, None).unwrap(),
        ));
        let image = |curve: Curve2, range: [f64; 2]| ImageCurve {
            image: Image::Curve {
                curve,
                map: ImageMap::Affine([0.0, 1.0]),
            },
            range,
        };
        (image(circle, range), image(par, [0.0, 1.0]))
    }

    /// ryukei 36.E (#2035): a silhouette's image ending tangent on its
    /// rim's is one touch, decided once: the rim cut at the shared point,
    /// nothing unsure, no pair halved (a halving charges a unit a pair).
    #[test]
    fn a_silhouette_ending_tangent_on_its_rim_is_met_at_once() {
        use core::f64::consts::FRAC_PI_2;
        let (rim, end) = rim_and_end([-FRAC_PI_2 - 0.5, -FRAC_PI_2 + 0.5], 1.0);
        let work = crate::work::Work::unlimited();
        let m = Meter::new(&work);
        let ev = events(&[(&rim, 1e-8), (&end, 1e-8)], &m);
        assert!(ev.unsure.iter().all(Vec::is_empty), "{ev:?}");
        assert!(ev.overlaps.is_empty(), "{ev:?}");
        assert_eq!(ev.cuts[0].len(), 1, "{ev:?}");
        // At the shared point itself, not a cluster's middle (main's touch
        // was 1.2e-8 off it).
        assert!((ev.cuts[0][0] + FRAC_PI_2).abs() < 1e-12, "{ev:?}");
        assert_eq!(ev.cuts[1], vec![0.0], "{ev:?}");
        assert!(work.spent() < 32, "{}", work.spent());
    }

    /// A tangent end and a crossing beyond its neighbourhood: both found,
    /// the crossing where the curves cross, `(√3/2, 3/2)`.
    #[test]
    fn a_tangent_end_and_a_crossing_beyond_it_are_both_found() {
        use core::f64::consts::{FRAC_PI_2, FRAC_PI_6};
        let (rim, end) = rim_and_end([-FRAC_PI_2 - 0.5, FRAC_PI_6 + 0.5], 8.0);
        let work = crate::work::Work::unlimited();
        let m = Meter::new(&work);
        let ev = events(&[(&rim, 1e-8), (&end, 1e-8)], &m);
        assert!(ev.unsure.iter().all(Vec::is_empty), "{ev:?}");
        let mut a = ev.cuts[0].clone();
        a.sort_by(f64::total_cmp);
        let mut b = ev.cuts[1].clone();
        b.sort_by(f64::total_cmp);
        assert_eq!(a.len(), 2, "{ev:?}");
        assert!(
            (a[0] + FRAC_PI_2).abs() < 1e-12 && (a[1] - FRAC_PI_6).abs() < 1e-9,
            "{a:?}"
        );
        let x = 3f64.sqrt() / 2.0;
        assert_eq!(b.len(), 2, "{ev:?}");
        assert!(b[0] == 0.0 && (b[1] - x).abs() < 1e-9, "{b:?}");
        assert!(work.spent() < 32, "{}", work.spent());
    }

    #[test]
    fn an_edge_on_circles_halves_lie_on_each_other() {
        let f = Frame::new(
            Point3::ORIGIN,
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(0.6, 0.8, 0.0),
        )
        .unwrap();
        let c = Curve::Circle(Circle::new(f, 0.5).unwrap());
        let pieces = project_curve(&c, [0.0, TAU], &front()).unwrap();
        assert_eq!(pieces.len(), 3);
        let imgs: Vec<(&ImageCurve, f64)> = pieces.iter().map(|p| (p, 1e-8)).collect();
        // unmetered: a unit test
        let ev = events(&imgs, &Meter::free());
        let mut pairs: Vec<(usize, usize)> = ev.overlaps.iter().map(|o| (o.a, o.b)).collect();
        pairs.sort();
        pairs.dedup();
        assert_eq!(pairs, vec![(0, 1), (1, 2)]);
        assert!(ev.unsure.iter().all(Vec::is_empty));
    }
}
