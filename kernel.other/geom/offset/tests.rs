use super::*;
use crate::geom::sheet::Sheet;
use crate::geom::{
    Circle, Curve, Cylinder, Extrusion, Frame, KnotVector, NurbsCurve, NurbsSurface, Point3,
    Revolution, Sphere,
};
use crate::math;
use core::f64::consts::{PI, TAU};
use std::sync::Arc;

/// A rational bicubic patch of two by three spans, gently waved.
pub(crate) fn wavy() -> Surface {
    let ku = KnotVector::clamped(3, &[0.0, 0.4, 1.0], &[4, 1, 4]).unwrap();
    let kv = KnotVector::clamped(3, &[0.0, 0.3, 0.7, 1.0], &[4, 1, 1, 4]).unwrap();
    let mut pts = Vec::new();
    let mut w = Vec::new();
    for i in 0..5 {
        for j in 0..6 {
            let (x, y) = (i as f64 * 0.5, j as f64 * 0.4);
            pts.push(Point3::new(
                x,
                y,
                0.3 * math::sin(x * 1.3) * math::cos(y + 0.2),
            ));
            w.push(1.0 + 0.3 * ((i + 2 * j) % 3) as f64);
        }
    }
    Surface::Nurbs(Arc::new(NurbsSurface::new([ku, kv], pts, Some(w)).unwrap()))
}

/// A spline wall of `spans` spans along `u`, waved, and a metre high.
fn long_wall(spans: usize) -> NurbsSurface {
    let mut breaks: Vec<f64> = (0..=spans).map(|i| i as f64 / spans as f64).collect();
    breaks[spans] = 1.0;
    let mut mults = vec![1; spans + 1];
    (mults[0], mults[spans]) = (4, 4);
    let ku = KnotVector::clamped(3, &breaks, &mults).unwrap();
    let kv = KnotVector::clamped(1, &[0.0, 1.0], &[2, 2]).unwrap();
    let mut pts = Vec::new();
    for i in 0..spans + 3 {
        let x = 10.0 * i as f64 / (spans + 2) as f64;
        for z in [0.0, 1.0] {
            pts.push(Point3::new(x, 0.3 * math::sin(x) + 0.05 * z, z));
        }
    }
    NurbsSurface::new([ku, kv], pts, None).unwrap()
}

/// #1980, ryukei 38.E: an offset reads its cells from the base's own
/// patches. It moved the whole base into each cell's frame, so a spline
/// of thousands of spans was cut into patches again for every cell, in
/// the plain pass and in the centred one.
#[test]
fn a_cell_cuts_only_its_patches() {
    use crate::geom::nurbs::PATCHES_CUT;
    let cuts = || PATCHES_CUT.with(|c| c.get());
    let wall = Surface::Nurbs(Arc::new(long_wall(3000)));
    let before = cuts();
    let o = Offset::new(wall, 0.2, [[0.4, 0.402], [0.0, 1.0]]).unwrap();
    for i in 0..8 {
        let u = 0.4 + 0.00025 * f64::from(i);
        let cell = [[u, u + 0.0002], [0.0, 0.5]];
        assert!(o.local_box(cell).is_some());
        assert!(o.centred(cell).is_some());
    }
    assert_eq!(cuts() - before, 1);
}

/// The moved boxes and points that offsets read cell by cell are the
/// moved base's: over seeded cells and poses of a rational patch and a
/// long wall, each box holds the moved surface's points and derivatives,
/// and meets the box of the surface moved whole.
#[test]
fn moved_patches_are_the_moved_surfaces() {
    let Surface::Nurbs(waved) = wavy() else {
        panic!("a spline");
    };
    let mut rng = ryukei_testkit::Lcg::new(0x38e2);
    for (n, widest) in [(&*waved, 0.4), (&long_wall(40), 0.06)] {
        for _ in 0..60 {
            let mut dir = || {
                Vector3::new(
                    rng.next_f64(-1.0, 1.0),
                    rng.next_f64(-1.0, 1.0),
                    rng.next_f64(-1.0, 1.0),
                )
            };
            let (at, z, x) = (dir() * 3.0, dir(), dir());
            let Ok(f) = Frame::new(Point3::ORIGIN + at, z, x) else {
                continue;
            };
            let r = Rigid::from_frame(&f).inverse();
            let moved = n.transformed(&r);
            let cell: Cell = core::array::from_fn(|_| {
                let lo = rng.next_f64(0.0, 1.0 - widest);
                [lo, lo + rng.next_f64(0.0, widest)]
            });
            let (got, whole) = (n.jet3_box_moved(cell, &r), moved.jet3_box(cell));
            for (a, b) in got.iter().flatten().zip(whole.iter().flatten()) {
                assert!(a.lo() <= b.hi() && b.lo() <= a.hi(), "{a:?} {b:?}");
            }
            for (u, v) in grid(cell) {
                let (want, here) = (moved.jet3(u, v), n.jet3_moved(u, v, &r));
                for k in 0..10 {
                    let slack = 1e-9 * (1.0 + want[k].length());
                    assert!((here[k] - want[k]).length() <= slack, "{k} at {u}, {v}");
                    for (x, iv) in want[k].to_array().into_iter().zip(got[k]) {
                        assert!(
                            iv.lo() - slack <= x && x <= iv.hi() + slack,
                            "{k} at {u}, {v}: {x} not in {iv:?}"
                        );
                    }
                }
            }
        }
    }
}

/// The offset of an extruded spline of eight spans, over `[0, 1]²`.
pub(crate) fn long_wall_offset() -> Surface {
    let breaks: Vec<f64> = (0..=8).map(|i| f64::from(i) / 8.0).collect();
    let mut mults = vec![1; 9];
    (mults[0], mults[8]) = (4, 4);
    let k = KnotVector::clamped(3, &breaks, &mults).unwrap();
    let pts: Vec<Point3> = (0..11)
        .map(|i| {
            let x = f64::from(i) * 0.3;
            Point3::new(x, 0.2 * math::sin(2.0 * x), 0.0)
        })
        .collect();
    let curve = Curve::Nurbs(Arc::new(NurbsCurve::new(k, pts, None).unwrap()));
    let e = Extrusion::new(curve, Vector3::new(0.0, 0.0, 1.0)).unwrap();
    let base = Surface::Extrusion(Arc::new(e));
    Surface::Offset(Arc::new(
        Offset::new(base, 0.1, [[0.0, 1.0], [0.0, 1.0]]).unwrap(),
    ))
}

fn tilted() -> Frame {
    Frame::new(
        Point3::new(0.3, -0.2, 0.5),
        Vector3::new(1.0, 0.4, 0.2),
        Vector3::new(0.0, 1.0, 0.0),
    )
    .unwrap()
}

/// A NURBS cylinder of radius 0.7 over half a turn and a unit height.
pub(crate) fn tube() -> Surface {
    let c = Surface::Cylinder(Cylinder::new(tilted(), 0.7).unwrap());
    let (n, _) = c.to_nurbs([[0.0, PI], [-0.5, 0.5]]).unwrap();
    Surface::Nurbs(Arc::new(n))
}

/// An extrusion of a NURBS circle, and a revolution of a circle off the
/// axis (a torus as a swept surface).
fn swept() -> [Surface; 2] {
    let circle = Circle::new(tilted(), 0.8).unwrap();
    let (nc, _) = circle.to_nurbs().unwrap();
    let ex = Extrusion::new(Curve::Nurbs(Arc::new(nc)), Vector3::new(1.0, 0.5, 0.3)).unwrap();
    let meridian = Frame::new(
        Point3::new(2.0, 0.0, 0.3),
        Vector3::new(0.0, 1.0, 0.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .unwrap();
    let ring = Circle::new(meridian, 0.5).unwrap();
    let rev = Revolution::new(Frame::WORLD, Curve::Circle(ring)).unwrap();
    [
        Surface::Extrusion(Arc::new(ex)),
        Surface::Revolution(Arc::new(rev)),
    ]
}

/// Each base with a box of its parameters and distances either way that
/// keep it regular.
fn cases() -> Vec<(Surface, Cell, [f64; 2])> {
    let [ex, rev] = swept();
    vec![
        (wavy(), [[0.0, 1.0], [0.0, 1.0]], [0.2, -0.2]),
        (tube(), [[0.0, 1.0], [-0.5, 0.5]], [0.3, -0.5]),
        (ex, [[0.5, 4.0], [-1.0, 1.0]], [0.3, -0.5]),
        (rev, [[0.0, TAU], [0.0, TAU]], [0.2, -0.3]),
    ]
}

fn grid(c: Cell) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    for i in 0..=5 {
        for k in 0..=5 {
            out.push((
                c[0][0] + (c[0][1] - c[0][0]) * (0.05 + 0.18 * f64::from(i)),
                c[1][0] + (c[1][1] - c[1][0]) * (0.05 + 0.18 * f64::from(k)),
            ));
        }
    }
    out
}

#[test]
fn points_are_the_base_moved_along_its_normal() {
    for (base, cell, ds) in cases() {
        for d in ds {
            let o = Offset::new(base.clone(), d, cell).unwrap();
            for (u, v) in grid(cell) {
                let n = base.normal(u, v).unwrap().get();
                let want = base.point(u, v) + n * d;
                assert!(o.point(u, v).distance(want) <= 1e-12, "{base:?} by {d}");
                assert_eq!(o.normal(u, v).unwrap(), base.normal(u, v).unwrap());
                // The natural normal along O_u × O_v is the base's.
                let e = o.eval(u, v);
                assert!(e.du.cross(e.dv).dot(n) > 0.0, "{base:?} by {d} at {u}, {v}");
            }
        }
    }
}

#[test]
fn derivatives_are_the_surfaces() {
    let h = 1e-5;
    for (base, cell, ds) in cases() {
        for d in ds {
            let o = Offset::new(base.clone(), d, cell).unwrap();
            for (u, v) in grid(cell) {
                let e = o.eval(u, v);
                let at_u = |a: f64| o.eval(u + a, v);
                let at_v = |a: f64| o.eval(u, v + a);
                let close = |a: Vector3, b: Vector3| (a - b).length() <= 1e-5 * (1.0 + b.length());
                assert!(close(e.du, (at_u(h).point - at_u(-h).point) / (2.0 * h)));
                assert!(close(e.dv, (at_v(h).point - at_v(-h).point) / (2.0 * h)));
                assert!(close(e.duu, (at_u(h).du - at_u(-h).du) / (2.0 * h)));
                assert!(close(e.duv, (at_v(h).du - at_v(-h).du) / (2.0 * h)));
                assert!(close(e.dvv, (at_v(h).dv - at_v(-h).dv) / (2.0 * h)));
            }
        }
    }
}

/// Every value and derivative at a grid of each box lies in the box's
/// enclosures.
#[test]
fn enclosures_hold_over_boxes() {
    for (base, cell, ds) in cases() {
        for d in ds {
            let o = Surface::Offset(Arc::new(Offset::new(base.clone(), d, cell).unwrap()));
            let sheet = Sheet::of(&o);
            let at = |c: [f64; 2], x: f64| c[0] + (c[1] - c[0]) * x;
            for (x, y, w) in [(0.1, 0.2, 0.05), (0.35, 0.25, 0.3), (0.0, 0.0, 1.0)] {
                let b = [
                    [at(cell[0], x), at(cell[0], x + w)],
                    [at(cell[1], y), at(cell[1], y + w)],
                ];
                let p = sheet.jet_box(b).unwrap();
                for (u, v) in grid(b) {
                    let e = o.eval(u, v);
                    let want = [e.point.to_vector(), e.du, e.dv, e.duu, e.duv, e.dvv];
                    for (c, pc) in p.iter().enumerate() {
                        let got = [pc.v, pc.d[0], pc.d[1], pc.h[0], pc.h[1], pc.h[2]];
                        for (g, w) in got.iter().zip(want) {
                            let x = w.to_array()[c];
                            let slack = 1e-9 * (1.0 + x.abs());
                            assert!(
                                g.lo() - slack <= x && x <= g.hi() + slack,
                                "{base:?} by {d} over {b:?}: {x} not in {g:?}"
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn derivative_bounds_hold() {
    for (base, cell, ds) in cases() {
        let o = Surface::Offset(Arc::new(Offset::new(base, ds[1], cell).unwrap()));
        let b = o.derivative_bound(cell);
        for (u, v) in grid(cell) {
            let e = o.eval(u, v);
            assert!(e.duu.length() <= b.duu * (1.0 + 1e-9) + 1e-12);
            assert!(e.duv.length() <= b.duv * (1.0 + 1e-9) + 1e-12);
            assert!(e.dvv.length() <= b.dvv * (1.0 + 1e-9) + 1e-12);
        }
    }
}

/// A parameter line is a box of no width one way: its derivative bounds
/// are finite and hold along it, on its cells' sides (a seam's line at a
/// period's start, where every cell only touches it) as inside them. Such
/// a box once fell between the cells, its bound infinite, and a fit along
/// it read infinity times no velocity as NaN, which passed.
#[test]
fn parameter_lines_have_bounds() {
    for (base, cell, ds) in cases() {
        let o = Surface::Offset(Arc::new(Offset::new(base, ds[0], cell).unwrap()));
        let mid = |c: [f64; 2]| (c[0] + c[1]) / 2.0;
        for (k, at) in [
            (0, cell[0][0]),
            (0, mid(cell[0])),
            (1, cell[1][0]),
            (1, mid(cell[1])),
        ] {
            let mut b = cell;
            b[k] = [at, at];
            let bound = o.derivative_bound(b);
            assert!(bound.duu.is_finite() && bound.dvv.is_finite(), "{b:?}");
            assert!(Sheet::of(&o).jet_box(b).is_some(), "{b:?}");
            for i in 0..=8 {
                let t = b[1 - k][0] + (b[1 - k][1] - b[1 - k][0]) * f64::from(i) / 8.0;
                let (u, v) = if k == 0 { (at, t) } else { (t, at) };
                let e = o.eval(u, v);
                assert!(e.duu.length() <= bound.duu * (1.0 + 1e-9) + 1e-12);
                assert!(e.dvv.length() <= bound.dvv * (1.0 + 1e-9) + 1e-12);
            }
        }
    }
}

#[test]
fn projection_finds_points_on_it_and_off_it() {
    for (base, cell, ds) in cases() {
        let o = Surface::Offset(Arc::new(Offset::new(base, ds[0], cell).unwrap()));
        for (u, v) in grid(cell).into_iter().step_by(5) {
            let p = o.point(u, v);
            assert!(o.distance(p) <= 1e-9, "{o:?} at {u}, {v}");
            // Off it along the normal, by less than the curvature allows.
            let n = o.normal(u, v).unwrap().get();
            let q = p + n * 0.01;
            let f = o.project(q);
            assert!((f.distance - 0.01).abs() <= 1e-9, "{}", f.distance);
            assert!(f.point.distance(p) <= 1e-7);
        }
    }
}

/// Design 1448: a NURBS sphere offset over its whole domain, poles and
/// all, regular either way short of its centre and inverted past it, in
/// two frames; a cone's apex still refuses.
#[test]
fn spheres_offset_through_their_poles() {
    use super::pole::tests::{nurbs_cone, nurbs_sphere, tilted};
    for f in [Frame::WORLD, tilted()] {
        let n = nurbs_sphere(f);
        for d in [0.1, 0.5, -0.4] {
            let o = Offset::new(n.clone(), d, n.domain()).unwrap_or_else(|e| panic!("{d}: {e:?}"));
            assert_eq!(o.turn(), Turn::Regular);
        }
        let o = Offset::inverted_new(n.clone(), -2.0, n.domain()).unwrap();
        assert_eq!(o.turn(), Turn::Inverted);
    }
    // The cone of pole.rs' a_cones_apex_is_no_smooth_pole.
    let n = nurbs_cone();
    assert_eq!(
        Offset::new(n.clone(), 0.1, n.domain()),
        Err(Error::Degenerate)
    );
}

#[test]
fn folds_and_poles_are_refused() {
    // The tube's radius is 0.7: inward past it folds.
    assert_eq!(
        Offset::new(tube(), -0.75, [[0.0, 1.0], [-0.5, 0.5]]),
        Err(Error::Degenerate)
    );
    assert!(Offset::new(tube(), -0.65, [[0.0, 1.0], [-0.5, 0.5]]).is_ok());
    // The revolution's tube has radius 0.5: towards its core circle past
    // that folds.
    let [_, rev] = swept();
    let (p, n) = (rev.point(0.0, 0.0), rev.normal(0.0, 0.0).unwrap().get());
    let core = Point3::new(2.0, 0.0, 0.3);
    let inward = if n.dot(core - p) > 0.0 { 1.0 } else { -1.0 };
    assert_eq!(
        Offset::new(rev.clone(), 0.6 * inward, [[0.0, TAU], [0.0, TAU]]),
        Err(Error::Degenerate)
    );
    assert!(Offset::new(rev, 0.45 * inward, [[0.0, TAU], [0.0, TAU]]).is_ok());
    let sphere = Surface::Sphere(Sphere::new(Frame::WORLD, 1.0).unwrap());
    // Analytic surfaces offset to their own kinds; NaN and empty boxes.
    assert_eq!(
        Offset::new(sphere, 0.1, [[0.0, 1.0], [0.0, 1.0]]),
        Err(Error::Degenerate)
    );
    assert_eq!(
        Offset::new(wavy(), f64::NAN, [[0.0, 1.0], [0.0, 1.0]]),
        Err(Error::NonFinite)
    );
    assert_eq!(
        Offset::new(wavy(), 0.1, [[0.5, 0.5], [0.0, 1.0]]),
        Err(Error::Degenerate)
    );
}

#[test]
fn offsets_of_offsets_add_up() {
    let a = Surface::Offset(Arc::new(
        Offset::new(wavy(), 0.1, [[0.0, 1.0], [0.0, 0.8]]).unwrap(),
    ));
    let b = Offset::new(a.clone(), 0.05, [[0.2, 1.0], [0.0, 1.0]]).unwrap();
    assert_eq!(b.base(), &wavy());
    assert_eq!(b.distance(), 0.1 + 0.05);
    assert_eq!(b.domain(), [[0.2, 1.0], [0.0, 0.8]]);
    let Some(Ok(Surface::Offset(c))) = a.offset(-0.1) else {
        panic!()
    };
    assert_eq!(c.distance(), 0.0);
}

#[test]
fn periodic_boxes_keep_their_period_only_whole() {
    let [_, rev] = swept();
    let whole = Offset::new(rev.clone(), 0.1, [[0.0, TAU], [0.0, TAU]]).unwrap();
    assert_eq!(whole.periods(), (Some(TAU), Some(TAU)));
    assert_eq!(whole.closed_genus(), Some(1));
    // Past the end of a period: the box starts in the period and wraps.
    let part = Offset::new(rev, 0.1, [[TAU - 0.5, TAU + 0.5], [0.0, TAU]]).unwrap();
    assert_eq!(part.periods(), (None, Some(TAU)));
    assert_eq!(part.closed_genus(), None);
    let [lo, hi] = part.domain()[0];
    assert!((hi - lo - 1.0).abs() < 1e-12);
    for u in [lo, lo + 0.4, hi - 0.1] {
        let p = part.point(u, 1.0);
        assert!(part.project(p).distance <= 1e-9);
    }
}

#[test]
fn moved_and_reflected_offsets() {
    let r = Rigid::translation(Vector3::new(0.5, -1.0, 2.0));
    let m = Mirror::new(
        Point3::new(0.5, -1.0, 2.0),
        Vector3::new(1.0, 0.3, -0.6).normalize().unwrap(),
    );
    for (base, cell, ds) in cases() {
        let o = Surface::Offset(Arc::new(Offset::new(base, ds[0], cell).unwrap()));
        let t = o.transformed(&r);
        let (mo, flip) = o.mirrored(&m).unwrap();
        for (u, v) in grid(cell).into_iter().step_by(7) {
            assert!(t.point(u, v).distance(r.apply_point(o.point(u, v))) <= 1e-12);
            let q = flip.apply(crate::geom::Point2::new(u, v));
            let want = m.apply_point(o.point(u, v));
            assert!(mo.point(q.x, q.y).distance(want) <= 1e-12, "{o:?}");
            let sign = if flip.flips_normal() { -1.0 } else { 1.0 };
            let n = m.apply_vector(o.normal(u, v).unwrap().get()) * sign;
            assert!((mo.normal(q.x, q.y).unwrap().get() - n).length() <= 1e-12);
        }
        let corner = r.apply_point(o.point(cell[0][0], cell[1][0]));
        assert!(t.bounds().intersects(&Box3::from_point(corner)));
    }
}

/// The NURBS form keeps within its bound of the offset at the same
/// parameters, its bound within the tolerance asked for; a box off a
/// bounded domain is refused. (The waved patch takes the longest: about
/// 3 s at 1e-4, over 20 s at 1e-5.)
#[test]
fn nurbs_forms_keep_within_their_bound() {
    for (k, (base, cell, ds)) in cases().into_iter().enumerate() {
        let o = Offset::new(base.clone(), ds[0] / 4.0, cell).unwrap();
        let tolerances: &[f64] = if k == 0 { &[1e-4] } else { &[1e-4, 1e-5] };
        for &tolerance in tolerances {
            let (n, r, bound) = o.to_nurbs_within(cell, tolerance).unwrap();
            assert_eq!(r, [crate::geom::Reparam::Identity; 2]);
            assert!(bound <= tolerance, "{bound}");
            assert_eq!(n.domain(), cell);
            for (u, v) in grid(cell) {
                let d = n.point(u, v).distance(o.point(u, v));
                assert!(d <= bound, "{base:?}: {d} past {bound} at {u}, {v}");
            }
        }
    }
    let o = Offset::new(wavy(), 0.05, [[0.0, 1.0], [0.0, 1.0]]).unwrap();
    assert_eq!(
        o.to_nurbs_within([[0.5, 1.5], [0.0, 1.0]], 1e-6).err(),
        Some(Error::Degenerate)
    );
}

/// A NURBS sphere's band clear of its poles.
pub(crate) fn ball() -> (Surface, Cell) {
    let sphere = Surface::Sphere(Sphere::new(Frame::WORLD, 1.0).unwrap());
    let (n, _) = sphere.to_nurbs([[0.0; 2]; 2]).unwrap();
    let n = Surface::Nurbs(Arc::new(n));
    let band = n.domain();
    let band = [band[0], [band[1][0] + 0.3, band[1][1] - 0.3]];
    (n, band)
}

/// The three ways over small cells: regular short of the focal
/// surface; turned past a tube's axis (one factor negative); inverted
/// past a sphere's centre (both), where the expanded product cancels
/// (`-1.4` leaves both factors `-0.4`).
#[test]
fn turn_over_reads_the_three_ways() {
    let cell = [[0.4, 0.41], [0.1, 0.11]];
    let o = Offset::new(tube(), 0.1, [[0.0, 1.0], [-0.5, 0.5]]).unwrap();
    let d = o.local_box(cell).unwrap();
    assert_eq!(turn_over(&d, 0.3, Pass::Plain), Over::Is(Turn::Regular));
    assert_eq!(turn_over(&d, -0.75, Pass::Plain), Over::Is(Turn::Turned));
    let (b, band) = ball();
    let o = Offset::new(b, 0.1, band).unwrap();
    let d = o.local_box([[1.0, 1.0001], [0.0, 0.0001]]).unwrap();
    assert_eq!(turn_over(&d, 0.1, Pass::Plain), Over::Is(Turn::Regular));
    assert_eq!(turn_over(&d, -0.5, Pass::Plain), Over::Is(Turn::Regular));
    assert_eq!(turn_over(&d, -1.4, Pass::Plain), Over::Is(Turn::Inverted));
    assert_eq!(turn_over(&d, -2.0, Pass::Plain), Over::Is(Turn::Inverted));
}

/// Offsets past their focal surfaces, each with its way: the tube and
/// the revolution's tube inward past their radii (one factor negative),
/// the ball inward past its centre (both).
fn passing() -> Vec<(Surface, Cell, f64, Turn)> {
    let [_, rev] = swept();
    let (p, n) = (rev.point(0.0, 0.0), rev.normal(0.0, 0.0).unwrap().get());
    let core = Point3::new(2.0, 0.0, 0.3);
    let inward = if n.dot(core - p) > 0.0 { 1.0 } else { -1.0 };
    let (b, band) = ball();
    vec![
        (tube(), [[0.0, 1.0], [-0.5, 0.5]], -0.75, Turn::Turned),
        (rev, [[0.0, TAU], [0.0, TAU]], 0.6 * inward, Turn::Turned),
        (b, band, -2.0, Turn::Inverted),
    ]
}

#[test]
fn offsets_past_their_focal_surface_keep_their_parameters() {
    for (base, cell, d, way) in passing() {
        assert_eq!(Offset::new(base.clone(), d, cell), Err(Error::Degenerate));
        let o = Offset::inverted_new(base.clone(), d, cell)
            .unwrap_or_else(|e| panic!("{way:?} by {d}: {e:?}"));
        assert_eq!(o.turn(), way);
        assert_eq!(o.turned(), way == Turn::Turned);
        assert!(o.passes_focal());
        let sign = if o.turned() { -1.0 } else { 1.0 };
        for (u, v) in grid(cell) {
            let n = base.normal(u, v).unwrap().get();
            let want = base.point(u, v) + n * d;
            assert!(o.point(u, v).distance(want) < 1e-12, "{way:?} {u} {v}");
            // The natural normal is along `O_u × O_v`, and the base's
            // times the turn's sign.
            let m = o.normal(u, v).unwrap().get();
            assert!((m.dot(n) - sign).abs() < 1e-12, "{way:?} {u} {v}");
            let e = o.eval(u, v);
            assert!(e.du.cross(e.dv).dot(m) > 0.0, "{way:?} {u} {v}");
            let s = Sheet::Offset(&o).normal_jets_at(u, v).unwrap();
            let s = Vector3::new(s[0].v, s[1].v, s[2].v);
            assert!(s.dot(m) > 0.0, "{way:?} {u} {v}");
        }
    }
}

#[test]
fn a_regular_offset_is_regular_either_way() {
    for (base, cell, [a, b]) in cases() {
        for d in [a, b] {
            let o = Offset::inverted_new(base.clone(), d, cell).unwrap();
            assert_eq!(o, Offset::new(base.clone(), d, cell).unwrap());
            assert_eq!(o.turn(), Turn::Regular);
        }
    }
}

#[test]
fn an_offset_folding_in_part_is_refused() {
    // A spline cone offset inward by more than its radius at one end and
    // less than at the other folds where its focal line crosses it.
    let c = Surface::Cone(crate::geom::Cone::new(Frame::WORLD, 1.0, 0.4).unwrap());
    let (n, _) = c.to_nurbs([[0.0, PI], [0.0, 1.0]]).unwrap();
    let n = Surface::Nurbs(Arc::new(n));
    let at = |v: f64| {
        let p = n.point(0.0, v);
        math::sqrt(p.x * p.x + p.y * p.y)
    };
    let (lo, hi) = (at(0.0).min(at(1.0)), at(0.0).max(at(1.0)));
    assert!(hi - lo > 0.2, "{lo} {hi}");
    // The focal line is the axis, `r / cos α` along the normal.
    let reach = |r: f64| r / math::cos(0.4);
    let d = -(reach(lo) + reach(hi)) / 2.0;
    let r = Offset::inverted_new(n.clone(), d, [[0.0, PI], [0.0, 1.0]]);
    assert_eq!(r, Err(Error::Degenerate));
    // Past both radii it is turned whole.
    let o = Offset::inverted_new(n, -(reach(hi) + 0.1), [[0.0, PI], [0.0, 1.0]]).unwrap();
    assert!(o.turned());
}

#[test]
fn offsets_of_turned_offsets_add_along_their_normal() {
    let a = Surface::Offset(Arc::new(
        Offset::inverted_new(tube(), -0.75, [[0.0, 1.0], [-0.5, 0.5]]).unwrap(),
    ));
    // Along the turned offset's normal is against the tube's.
    let b = Offset::inverted_new(a.clone(), 0.05, [[0.0, 1.0], [-0.5, 0.5]]).unwrap();
    assert_eq!(b.distance(), -0.75 - 0.05);
    assert!(b.turned());
    // Regular against the turned offset keeps its turn.
    let c = Offset::new(a.clone(), 0.05, [[0.0, 1.0], [-0.5, 0.5]]).unwrap();
    assert_eq!(c, b);
    // The turned offset is a tube of radius 0.05 about the same axis:
    // 0.1 back along its normal passes that axis, regular against the
    // tube (0.65 inward) but not against the turned offset.
    assert_eq!(
        Offset::new(a.clone(), -0.1, [[0.0, 1.0], [-0.5, 0.5]]),
        Err(Error::Degenerate)
    );
    let back = Offset::inverted_new(a, -0.1, [[0.0, 1.0], [-0.5, 0.5]]).unwrap();
    assert_eq!(back.turn(), Turn::Regular);
}

#[test]
fn turned_offsets_move_and_reflect_with_their_turn() {
    let o = Offset::inverted_new(tube(), -0.75, [[0.0, 1.0], [-0.5, 0.5]]).unwrap();
    let r = Rigid::translation(Vector3::new(0.1, 0.2, 0.3));
    assert!(o.transformed(&r).turned());
    let m = Mirror::new(Point3::ORIGIN, UnitVector3::Y);
    let (mo, _) = o.mirrored(&m).unwrap();
    assert!(mo.turned());
    let want = m.apply_point(o.point(0.4, 0.1));
    let q = mo.project(want).param;
    assert!(mo.point(q.0, q.1).distance(want) < 1e-9);
}

/// STEP reads an offset marked `self_intersect` through
/// `Surface::offset_through`: past the focal surface over the base's
/// whole domain where `Surface::offset` refuses, and the same offset
/// where it is regular.
#[test]
fn offset_through_passes_the_focal_surface() {
    let t = tube();
    assert_eq!(t.offset(-0.8), Some(Err(Error::Degenerate)));
    let Some(Ok(Surface::Offset(o))) = t.offset_through(-0.8) else {
        panic!("turned past the axis")
    };
    assert!(o.turned());
    assert_eq!(t.offset_through(0.2), t.offset(0.2));
}

/// #599: an offset's point lies within its base's grown by `|d|`, so
/// every enclosure is cut there and the offset's box lies within its
/// base's box grown by `|d|`; enclosures still hold sampled points.
#[test]
fn enclosures_lie_within_reach_of_the_base() {
    for (base, cell, [a, b]) in cases() {
        for d in [a, b] {
            let o = Offset::new(base.clone(), d, cell).unwrap();
            let reach = base.bounds().grow(d.abs() * (1.0 + 1e-12));
            let within = |b: Box3| {
                b.min().x >= reach.min().x
                    && b.min().y >= reach.min().y
                    && b.min().z >= reach.min().z
                    && b.max().x <= reach.max().x
                    && b.max().y <= reach.max().y
                    && b.max().z <= reach.max().z
            };
            assert!(within(o.bounds()), "{:?} against {reach:?}", o.bounds());
            let sheet = Sheet::of(&base);
            for c in o.cells() {
                let q = o.jet_box(*c).unwrap();
                let p = sheet.jet_box(*c).unwrap();
                for k in 0..3 {
                    assert!(q[k].v.lo() >= p[k].v.lo() - d.abs() * (1.0 + 1e-12));
                    assert!(q[k].v.hi() <= p[k].v.hi() + d.abs() * (1.0 + 1e-12));
                }
            }
        }
    }
}

/// #599: the unit normal's interval over a part of a cell can leave the
/// turning rates unbounded, which the mesher's estimate and its chord
/// test read. Halved where loose (up to twice), more of a revolution's
/// parts are bounded than enclosed at once, and none is bounded worse.
#[test]
fn derivative_bounds_halve_where_the_turn_is_loose() {
    let [_, rev] = swept();
    let o = Offset::new(rev, 0.2, [[0.0, TAU], [0.0, TAU]]).unwrap();
    let (mut once, mut halved, mut all) = (0, 0, 0);
    for c in o.cells() {
        for i in 0..4 {
            for k in 0..4 {
                let at = |r: [f64; 2], j: usize| {
                    let w = (r[1] - r[0]) / 4.0;
                    [r[0] + w * j as f64, r[0] + w * (j + 1) as f64]
                };
                let q = [at(c[0], i), at(c[1], k)];
                let a = crate::geom::bound2::from_jets(&o.jet_box(q).unwrap());
                let b = o.derivative_bound(q);
                let bounded = |x: &SurfaceBound| x.turn_u.is_finite() && x.turn_v.is_finite();
                all += 1;
                once += usize::from(bounded(&a));
                halved += usize::from(bounded(&b));
                assert!(bounded(&b) || !bounded(&a), "{q:?}: {b:?} against {a:?}");
            }
        }
    }
    println!("{once} bounded at once, {halved} halved, of {all}");
    assert!(
        halved > once,
        "{once} bounded at once, {halved} halved, of {all}"
    );
}

/// On an offset through its poles, points, normals and derivative
/// enclosures within a pole's span come from `H`: defined on the row,
/// and equal to the sphere's own offset.
#[test]
fn an_offset_sphere_evaluates_at_its_poles() {
    use super::pole::tests::{nurbs_sphere, tilted};
    let f = tilted();
    let n = nurbs_sphere(f);
    let o = Offset::new(n.clone(), 0.1, n.domain()).unwrap();
    let [_, rv] = n.domain();
    for v in [rv[0], rv[0] + 1e-9, rv[0] + 0.3, 0.0, rv[1]] {
        for u in [0.0, 1.0, 4.0] {
            let p = o.point(u, v);
            assert!(((p - f.origin()).length() - 1.1).abs() < 1e-12, "{u} {v}");
            let m = o.normal(u, v).unwrap().get();
            assert!(
                (m - (p - f.origin()) * (1.0 / 1.1)).length() < 1e-9,
                "{u} {v}"
            );
        }
    }
    // Enclosures over a box at the pole hold the points in it.
    let b = [[0.5, 0.7], [rv[0], rv[0] + 0.05]];
    let q = o.jet_box(b).unwrap();
    let p = o.point(0.6, rv[0] + 0.01);
    for (k, x) in [p.x, p.y, p.z].into_iter().enumerate() {
        assert!(q[k].v.contains(x));
    }
}

/// A NURBS tube, a whole turn (`Cylinder::to_nurbs` over the whole
/// domain): 7 % short of its axis (factor 0.07) and 7 % past it (`−0.07`),
/// which 17.A's certificate can't settle over the whole domain. The
/// second pass's centred form settles both.
#[test]
fn a_whole_tube_near_its_axis() {
    let c = Surface::Cylinder(Cylinder::new(tilted(), 0.7).unwrap());
    let (n, _) = c.to_nurbs([[0.0, TAU], [-0.5, 0.5]]).unwrap();
    let n = Surface::Nurbs(Arc::new(n));
    let o = Offset::new(n.clone(), -0.65, n.domain()).unwrap();
    assert_eq!(o.turn(), Turn::Regular);
    for d in [-0.72, -0.75, -0.8, -1.0] {
        let o =
            Offset::inverted_new(n.clone(), d, n.domain()).unwrap_or_else(|e| panic!("{d}: {e:?}"));
        assert_eq!(o.turn(), Turn::Turned, "{d}");
    }
}

/// A NURBS sphere 10 % short of its centre: beside the pole the
/// base's own forms vanish with `S_u`, and only the pole's terms settle
/// the cells there.
#[test]
fn a_sphere_near_its_centre() {
    use super::pole::tests::{nurbs_sphere, tilted};
    for f in [Frame::WORLD, tilted()] {
        let n = nurbs_sphere(f);
        for d in [-0.8, -0.9] {
            let o = Offset::new(n.clone(), d, n.domain()).unwrap_or_else(|e| panic!("{d}: {e:?}"));
            assert_eq!(o.turn(), Turn::Regular);
        }
        let o = Offset::inverted_new(n.clone(), -1.4, n.domain()).unwrap();
        assert_eq!(o.turn(), Turn::Inverted);
        // Within a twentieth of the centre it still refuses (a limit).
        assert_eq!(
            Offset::new(n.clone(), -0.95, n.domain()),
            Err(Error::Degenerate)
        );
    }
}

/// The bar case's cost (design 1448 asks the plan to record it): the
/// whole tube at `−0.75` through the second pass. Printed, and bounded
/// loosely so a regression shows.
#[test]
fn the_tube_at_its_bar() {
    let c = Surface::Cylinder(Cylinder::new(tilted(), 0.7).unwrap());
    let (n, _) = c.to_nurbs([[0.0, TAU], [-0.5, 0.5]]).unwrap();
    let n = Surface::Nurbs(Arc::new(n));
    super::reset_centred_counts();
    let o = Offset::inverted_new(n.clone(), -0.75, n.domain()).unwrap();
    let (tries, certified) = super::centred_counts();
    println!("the tube at -0.75: {tries} centred tries, {certified} certified");
    assert!(o.turned());
    assert!(tries <= 4 * 2300, "{tries}");
}

/// An egg revolved from one cubic Bézier piece that leaves the axis
/// square at both ends (review of #1739): both poles' spans are the whole
/// profile, so each pole's `H` reaches the other's row, where `H_s = 0`.
/// Each row is read through its own pole.
pub(crate) fn one_piece_egg() -> Surface {
    let knots = KnotVector::clamped(3, &[0.0, 1.0], &[4, 4]).unwrap();
    let pts = vec![
        Point3::new(0.0, 0.0, -1.0),
        Point3::new(1.2, 0.0, -1.0),
        Point3::new(0.8, 0.0, 1.3),
        Point3::new(0.0, 0.0, 1.3),
    ];
    let c = crate::geom::NurbsCurve::new(knots, pts, None).unwrap();
    Surface::Revolution(Arc::new(
        Revolution::new(Frame::WORLD, Curve::Nurbs(Arc::new(c))).unwrap(),
    ))
}

#[test]
fn a_one_piece_egg_offsets_at_both_poles() {
    let s = one_piece_egg();
    assert_eq!(super::pole::poles(&s).len(), 2);
    for d in [0.1, -0.2] {
        let o = Offset::new(s.clone(), d, s.domain()).unwrap_or_else(|e| panic!("{d}: {e:?}"));
        assert_eq!(o.turn(), Turn::Regular);
        let [_, rv] = s.domain();
        for v in [rv[0], rv[0] + 1e-9, 0.5, rv[1] - 1e-9, rv[1]] {
            for u in [0.0, 1.0, 4.0] {
                let n = s.normal(u, v).unwrap().get();
                let want = s.point(u, v) + n * d;
                assert!((o.point(u, v) - want).length() < 1e-9, "{d} {u} {v}");
                let m = o.normal(u, v).unwrap().get();
                assert!((m - n).length() < 1e-9, "{d} {u} {v}");
            }
        }
        // Enclosures over boxes at either row hold the points in them.
        for b in [[[0.5, 0.7], [0.0, 0.05]], [[0.5, 0.7], [0.95, 1.0]]] {
            let q = o.jet_box(b).unwrap();
            let p = o.point(0.6, (b[1][0] + b[1][1]) / 2.0);
            for (k, x) in [p.x, p.y, p.z].into_iter().enumerate() {
                assert!(q[k].v.contains(x), "{d} {b:?}");
            }
        }
    }
}

/// #1720: the extruded ellipse shrunk by 0.45 folds near both ends of its
/// major axis (its radius of curvature there is `b²/a = 0.36`).
#[test]
fn an_offset_is_regular_up_to_its_fold() {
    let tube = fold::tests::elliptic_tube();
    let cell = [[0.0, TAU], [0.0, 1.0]];
    assert_eq!(
        Offset::inverted_new(tube.clone(), -0.45, cell),
        Err(Error::Degenerate)
    );
    assert!(Offset::folds_over(&tube, -0.45, cell, Watch::of_a_test()));
    assert!(!Offset::folds_over(&tube, -0.3, cell, Watch::of_a_test()));
    for way in [Turn::Regular, Turn::Turned] {
        let o = Offset::part_new(tube.clone(), -0.45, cell, way, Watch::of_a_test()).unwrap();
        assert_eq!(o.turn(), way);
        assert_eq!(o.folds().len(), 4);
        assert!(o.has_folds());
    }
}

#[test]
fn a_part_holds_its_way() {
    let tube = fold::tests::elliptic_tube();
    let cell = [[0.0, TAU], [0.0, 1.0]];
    let regular =
        Offset::part_new(tube.clone(), -0.45, cell, Turn::Regular, Watch::of_a_test()).unwrap();
    let turned =
        Offset::part_new(tube.clone(), -0.45, cell, Turn::Turned, Watch::of_a_test()).unwrap();
    // On the minor axis it is regular; on the major one, turned.
    for (o, u, sign) in [(&regular, PI / 2.0, 1.0), (&turned, 0.0, -1.0)] {
        let n = tube.normal(u, 0.5).unwrap().get();
        let m = o.normal(u, 0.5).unwrap().get();
        assert!((m.dot(n) - sign).abs() < 1e-12, "{u}");
        let e = o.eval(u, 0.5);
        assert!(e.du.cross(e.dv).dot(m) > 0.0, "{u}");
    }
}

#[test]
fn an_unsettled_cell_off_the_folds_refuses() {
    // With no fold to meet, the cells on the folds can't be taken.
    let tube = fold::tests::elliptic_tube();
    let s = Offset::prepared(tube, -0.45, [[0.0, TAU], [0.0, 1.0]]).unwrap();
    let want = Want::Part {
        way: Turn::Regular,
        folds: &[],
    };
    assert!(matches!(
        s.certify(want, Pass::Centred, None, Watch::of_a_test()),
        Err(Stop::Unsettled(_))
    ));
}

#[test]
fn a_part_where_nothing_folds_is_the_offset() {
    for (base, cell, [a, b]) in cases() {
        for d in [a, b] {
            let o =
                Offset::part_new(base.clone(), d, cell, Turn::Regular, Watch::of_a_test()).unwrap();
            assert_eq!(o, Offset::new(base.clone(), d, cell).unwrap());
            assert!(!o.has_folds());
            assert_eq!(
                o.bounds(),
                Offset::new(base.clone(), d, cell).unwrap().bounds()
            );
        }
    }
}

/// STEP reads an offset marked as crossing itself through
/// `offset_through`: one folding in part is its regular part (ryukei
/// 31.D).
#[test]
fn an_offset_through_a_fold_is_its_regular_part() {
    let base = fold::tests::ellipsoid();
    let Surface::Offset(o) = base.offset_through(-0.4).unwrap().unwrap() else {
        panic!("an offset");
    };
    assert!(o.has_folds());
    assert_eq!(o.turn(), Turn::Regular);
}

/// The two long sides of an elliptic tube shrunk past its ends' curvature
/// cross along two rulings, which end on both boxes' sides together:
/// found on the offsets carried on along their rulings (ryukei 31.D).
#[test]
fn offsets_crossing_along_rulings_that_end_together_meet() {
    use crate::geom::offset::fold::tests::elliptic_tube;
    use crate::geom::{Box3, Point3};
    use crate::intersect::{SurfaceHit, surface_surface};
    let s = elliptic_tube();
    let side = |lo: f64| {
        let o = Offset::new(s.clone(), -0.45, [[lo, lo + 2.3], [0.0, 1.0]]).unwrap();
        Surface::Offset(Arc::new(o))
    };
    let region = Box3::new(Point3::new(-2.0, -2.0, -0.1), Point3::new(2.0, 2.0, 1.1));
    let Ok(SurfaceHit::Meet { branches, .. }) =
        surface_surface(&side(0.42), &side(0.42 + PI), &region)
    else {
        panic!("the sides didn't meet");
    };
    assert_eq!(branches.len(), 2);
    for b in &branches {
        let [p, q] = b.range.map(|t| b.curve.point(t));
        assert!(p.y.abs() < 1e-6 && q.y.abs() < 1e-6, "{p:?} {q:?}");
        assert!((p.z - q.z).abs() > 0.99);
    }
}
