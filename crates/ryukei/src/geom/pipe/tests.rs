use super::*;
use crate::geom::{Circle, Cylinder, Ellipse, Frame, KnotVector, Line, Plane, Sphere};
use core::f64::consts::FRAC_PI_2;
use std::sync::Arc;

pub(crate) const R: f64 = 0.25;

/// A wavy cubic spine at height `R` over the plane `z = 0`: a ball of
/// radius `R` on it rolls on the plane.
pub(crate) fn on_plane() -> Pipe {
    let k = KnotVector::clamped(3, &[0.0, 1.0, 2.0], &[4, 1, 4]).unwrap();
    let pts = vec![
        Point3::new(0.0, 0.0, R),
        Point3::new(1.0, 1.0, R),
        Point3::new(2.0, -0.5, R),
        Point3::new(3.0, 0.5, R),
        Point3::new(4.0, 0.0, R),
    ];
    let spine = Curve::Nurbs(Arc::new(NurbsCurve::new(k, pts, None).unwrap()));
    Pipe::new(spine, R, Surface::Plane(Plane::new(Frame::WORLD))).unwrap()
}

/// An ellipse where a plane tilted by 30° about `x` meets the cylinder
/// of radius `3 + R` about `z`: a ball on it rolls round the cylinder of
/// radius 3.
pub(crate) fn round_cylinder() -> Pipe {
    let tilt = 30f64.to_radians();
    let (s, c) = math::sin_cos(tilt);
    let major = Vector3::new(0.0, c, s);
    let normal = Vector3::new(0.0, -s, c);
    let frame = Frame::new(Point3::new(0.0, 0.0, 1.0), normal, major).unwrap();
    let rho = 3.0 + R;
    let spine = Curve::Ellipse(Ellipse::new(frame, rho / c, rho).unwrap());
    let anchor = Surface::Cylinder(Cylinder::new(Frame::WORLD, 3.0).unwrap());
    Pipe::new(spine, R, anchor).unwrap()
}

/// [`on_plane`] anchored on a rail instead: the plane as a NURBS, the
/// rail the spine's shadow (the same control points with `z` dropped). It
/// is the same pipe.
pub(crate) fn on_spline_plane() -> Pipe {
    let p = on_plane();
    let (n, _) = Surface::Plane(Plane::new(Frame::WORLD))
        .to_nurbs([[-1.0, 5.0], [-2.0, 2.0]])
        .unwrap();
    let Curve::Nurbs(spine) = p.spine() else {
        unreachable!()
    };
    let shadow = crate::geom::NurbsCurve2::new(
        spine.knots().clone(),
        spine
            .control_points()
            .map(|q| crate::geom::Point2::new(q.x, q.y))
            .collect(),
        None,
    )
    .unwrap();
    Pipe::on_rail(
        p.spine().clone(),
        R,
        Surface::Nurbs(Arc::new(n)),
        Curve2::Nurbs2(Arc::new(shadow)),
        [0.0, 1.0],
    )
    .unwrap()
}

/// A pipe round an ellipse a little outside a cylinder of radius 3
/// about `z`, anchored on the cylinder as an extrusion of a circle, its
/// rail the circle at the ellipse's height by the same angle.
pub(crate) fn round_extrusion() -> Pipe {
    let e = Ellipse::new(
        Frame::new(
            Point3::new(0.0, 0.0, 0.5),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        3.4,
        3.3,
    )
    .unwrap();
    let base = Curve::Circle(Circle::new(Frame::WORLD, 3.0).unwrap());
    let anchor = Surface::Extrusion(Arc::new(
        crate::geom::Extrusion::new(base, Vector3::new(0.0, 0.0, 1.0)).unwrap(),
    ));
    let rail = Curve2::Line2(
        crate::geom::Line2::new(
            crate::geom::Point2::new(0.0, 0.5),
            crate::geom::Vector2::new(1.0, 0.0),
        )
        .unwrap(),
    );
    Pipe::on_rail(Curve::Ellipse(e), R, anchor, rail, [0.0, 1.0]).unwrap()
}

fn both() -> [Pipe; 3] {
    [on_plane(), round_cylinder(), on_spline_plane()]
}

/// A pipe on a rail is the pipe on an analytic anchor where the rail is
/// that anchor's foot.
#[test]
fn rails_anchor_like_feet() {
    let (a, b) = (on_plane(), on_spline_plane());
    for (s, t) in grid(&a) {
        assert!(
            a.point(s, t).distance(b.point(s, t)) <= 1e-14,
            "at {s}, {t}"
        );
        let (ea, eb) = (a.eval(s, t), b.eval(s, t));
        for (x, y) in [(ea.du, eb.du), (ea.dv, eb.dv), (ea.duu, eb.duu)] {
            assert!((x - y).length() <= 1e-12 * (1.0 + x.length()));
        }
    }
    assert!(b.rail().is_some() && a.rail().is_none());
    assert_ne!(a, b);
}

/// On any rail, `θ = 0` is a radius from the spine towards the rail,
/// across the spine's tangent; derivatives and enclosures hold.
#[test]
fn a_curved_rail() {
    let p = round_extrusion();
    let rail = |s: f64| Point3::new(3.0 * math::cos(s), 3.0 * math::sin(s), 0.5);
    for (s, t) in grid(&p) {
        let c = p.spine().eval(s);
        let w = rail(s) - c.point;
        let t1 = c.d1 / c.d1.length();
        let toward = (w - t1 * w.dot(t1)).normalize().unwrap().get();
        if t == 0.0 {
            assert!(p.point(s, 0.0).distance(c.point + toward * R) <= 1e-13);
        }
        let h = 1e-5;
        let e = p.eval(s, t);
        let close = |a: Vector3, b: Vector3| (a - b).length() <= 1e-5 * (1.0 + b.length());
        assert!(close(
            e.du,
            (p.point(s + h, t) - p.point(s - h, t)) / (2.0 * h)
        ));
        assert!(close(
            e.duu,
            (p.eval(s + h, t).du - p.eval(s - h, t).du) / (2.0 * h)
        ));
    }
    // Enclosures over stretches of a twentieth of a radian: the frame's
    // over a much wider one need not be certified (callers halve).
    for cell in [[[0.1, 0.15], [-0.5, 0.5]], [[2.0, 2.05], [1.0, 3.0]]] {
        let [q, _] = p.jet_box(cell).unwrap();
        for i in 0..=4 {
            for j in 0..=4 {
                let s = cell[0][0] + (cell[0][1] - cell[0][0]) * f64::from(i) / 4.0;
                let t = cell[1][0] + (cell[1][1] - cell[1][0]) * f64::from(j) / 4.0;
                let e = p.eval(s, t);
                for (k, x) in e.point.to_vector().to_array().into_iter().enumerate() {
                    assert!(q[k].v.lo() - 1e-12 <= x && x <= q[k].v.hi() + 1e-12);
                }
                for (k, x) in e.duu.to_array().into_iter().enumerate() {
                    assert!(q[k].h[0].lo() - 1e-9 <= x && x <= q[k].h[0].hi() + 1e-9);
                }
            }
        }
    }
    let b = p.derivative_bound([[0.0, TAU], [-PI, PI]]);
    for (s, t) in grid(&p) {
        assert!(p.eval(s, t).duu.length() <= b.duu * (1.0 + 1e-9));
    }
    // Offsets keep the rail; mirrors map it.
    let o = p.offset(0.05).unwrap();
    assert_eq!(o.rail(), p.rail());
    let m = crate::geom::Mirror::new(
        Point3::new(0.5, -1.0, 2.0),
        Vector3::new(1.0, 0.3, -0.6).normalize().unwrap(),
    );
    let mp = p.mirrored(&m).unwrap();
    for (s, t) in grid(&p) {
        let want = m.apply_point(p.point(s, t));
        assert!(mp.point(s, -t).distance(want) <= 1e-12, "at {s}, {t}");
    }
}

#[test]
fn rail_refusals() {
    let p = on_plane();
    let rail = || on_spline_plane().rail().unwrap().0.clone();
    let anchor = on_spline_plane().anchor().clone();
    let at = |map: [f64; 2], r: f64, anchor: Surface| {
        Pipe::on_rail(p.spine().clone(), r, anchor, rail(), map)
    };
    assert_eq!(at([0.0, 0.0], R, anchor.clone()), Err(Error::Degenerate));
    assert_eq!(
        at([f64::NAN, 1.0], R, anchor.clone()),
        Err(Error::NonFinite)
    );
    assert_eq!(at([0.0, 1.0], 1e-9, anchor.clone()), Err(Error::Degenerate));
    // A rail on the spine itself: nothing to point towards.
    let up = anchor.transformed(&Rigid::translation(Vector3::new(0.0, 0.0, R)));
    assert_eq!(at([0.0, 1.0], R, up), Err(Error::Degenerate));
}

/// Parameters spread over a pipe's domain.
fn grid(p: &Pipe) -> Vec<(f64, f64)> {
    let [d0, d1] = p.spine().domain();
    let mut out = Vec::new();
    for i in 0..=12 {
        for j in 0..=12 {
            let s = d0 + (d1 - d0) * f64::from(i) / 12.0;
            let t = -PI + TAU * f64::from(j) / 12.0;
            out.push((s, t));
        }
    }
    out
}

#[test]
fn circles_about_the_spine() {
    for p in both() {
        for (s, t) in grid(&p) {
            let c = p.spine().eval(s);
            let x = p.point(s, t);
            assert!((x.distance(c.point) - R).abs() <= 1e-14, "at {s}, {t}");
            assert!((x - c.point).dot(c.d1).abs() <= 1e-13 * c.d1.length());
            // The natural normal points away from the spine.
            let n = p.normal(s, t).unwrap().get();
            assert!((n - (x - c.point) / R).length() <= 1e-13);
        }
    }
}

#[test]
fn theta_zero_touches_the_anchor() {
    for p in both() {
        let [d0, d1] = p.spine().domain();
        for i in 0..=40 {
            let s = d0 + (d1 - d0) * f64::from(i) / 40.0;
            let x = p.point(s, 0.0);
            assert!(p.anchor().distance(x) <= 1e-13, "at {s}");
            // And the seam is as far from it as the pipe goes.
            assert!((p.anchor().distance(p.point(s, PI)) - 2.0 * R).abs() <= 1e-3);
        }
    }
    // On the plane the contact is the spine's shadow.
    let p = on_plane();
    let c = p.spine().point(0.7);
    let x = p.point(0.7, 0.0);
    assert!((x - Point3::new(c.x, c.y, 0.0)).length() <= 1e-15);
}

#[test]
fn derivatives_against_differences() {
    for p in both() {
        let [d0, d1] = p.spine().domain();
        for (s, t) in grid(&p) {
            // The spine's third derivative jumps at its knot (s = 1 on
            // the plane's), and with it Suu.
            if s - d0 < 1e-3 || d1 - s < 1e-3 || (p.spine().period().is_none() && s == 1.0) {
                continue;
            }
            let e = p.eval(s, t);
            assert_eq!(e.point, p.point(s, t));
            let h = 1e-5;
            let du = (p.point(s + h, t) - p.point(s - h, t)) / (2.0 * h);
            let dv = (p.point(s, t + h) - p.point(s, t - h)) / (2.0 * h);
            assert!(
                (e.du - du).length() <= 1e-7 * (1.0 + du.length()),
                "{s} {t}"
            );
            assert!((e.dv - dv).length() <= 1e-8, "{s} {t}");
            let duu = (p.eval(s + h, t).du - p.eval(s - h, t).du) / (2.0 * h);
            let duv = (p.eval(s, t + h).du - p.eval(s, t - h).du) / (2.0 * h);
            let dvv = (p.eval(s, t + h).dv - p.eval(s, t - h).dv) / (2.0 * h);
            assert!(
                (e.duu - duu).length() <= 1e-6 * (1.0 + duu.length()),
                "{s} {t} {:?} {duu:?}",
                e.duu
            );
            assert!(
                (e.duv - duv).length() <= 1e-6 * (1.0 + duv.length()),
                "{s} {t}"
            );
            assert!((e.dvv - dvv).length() <= 1e-7, "{s} {t}");
            // du × dv along the natural normal.
            let n = e.normal().unwrap().get();
            assert!((n - p.normal(s, t).unwrap().get()).length() <= 1e-12);
        }
    }
}

#[test]
fn domain_and_periods() {
    let p = on_plane();
    assert_eq!(p.domain(), [[0.0, 2.0], [-PI, PI]]);
    assert_eq!(p.periods(), (None, Some(TAU)));
    assert_eq!(p.closed_genus(), None);
    let q = round_cylinder();
    assert_eq!(q.periods(), (Some(TAU), Some(TAU)));
    assert_eq!(q.closed_genus(), Some(1));
    let s = Surface::Pipe(Arc::new(q.clone()));
    assert_eq!(s.frame(), None);
    assert_eq!(s.domain(), q.domain());
    assert_eq!(s.offset(0.1).unwrap().unwrap().point(1.0, 0.5), {
        let o = q.offset(0.1).unwrap();
        o.point(1.0, 0.5)
    });
}

#[test]
fn offsets_grow_the_radius() {
    for p in both() {
        let o = p.offset(0.05).unwrap();
        assert_eq!(o.radius(), R + 0.05);
        for (s, t) in grid(&p) {
            let n = p.normal(s, t).unwrap().get();
            assert!(o.point(s, t).distance(p.point(s, t) + n * 0.05) <= 1e-13);
        }
        // Down to nothing, or past the spine's curvature, is refused.
        assert_eq!(p.offset(-R), Err(Error::Degenerate));
    }
}

#[test]
fn refusals() {
    let plane = Surface::Plane(Plane::new(Frame::WORLD));
    let line =
        Curve::Line(Line::new(Point3::new(0.0, 0.0, 1.0), Vector3::new(1.0, 0.0, 0.0)).unwrap());
    assert_eq!(Pipe::new(line, 0.5, plane.clone()), Err(Error::Degenerate));
    let circle = Curve::Circle(Circle::new(Frame::WORLD, 1.0).unwrap());
    assert_eq!(
        Pipe::new(circle, 0.5, plane.clone()),
        Err(Error::Degenerate)
    );
    let p = on_plane();
    assert_eq!(
        Pipe::new(p.spine().clone(), f64::NAN, plane.clone()),
        Err(Error::NonFinite)
    );
    assert_eq!(
        Pipe::new(p.spine().clone(), 1e-9, plane.clone()),
        Err(Error::Degenerate)
    );
    // A radius past the spine's curvature folds the pipe.
    assert_eq!(
        Pipe::new(p.spine().clone(), 5.0, plane.clone()),
        Err(Error::Degenerate)
    );
    // A NURBS anchor.
    let (n, _) = Surface::Sphere(Sphere::new(Frame::WORLD, 1.0).unwrap())
        .to_nurbs([[0.0; 2]; 2])
        .unwrap();
    assert_eq!(
        Pipe::new(p.spine().clone(), R, Surface::Nurbs(Arc::new(n))),
        Err(Error::Degenerate)
    );
    // A spine that crosses the anchor.
    let low = Surface::Plane(Plane::new(
        Frame::new(
            Point3::new(0.0, 0.0, R),
            Vector3::new(0.0, 1.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
    ));
    assert_eq!(Pipe::new(p.spine().clone(), R, low), Err(Error::Degenerate));
    // A spine whose tangent runs along the anchor's normal somewhere.
    let k = KnotVector::clamped(2, &[0.0, 1.0], &[3, 3]).unwrap();
    let up = NurbsCurve::new(
        k,
        vec![
            Point3::new(0.0, 0.0, 1.0),
            Point3::new(1.0, 0.0, 1.0),
            Point3::new(1.0, 0.0, 3.0),
        ],
        None,
    )
    .unwrap();
    assert_eq!(
        Pipe::new(Curve::Nurbs(Arc::new(up)), 0.1, plane),
        Err(Error::Degenerate)
    );
}

#[test]
fn projections_find_the_nearest_point() {
    for p in both() {
        // Points off the surface along its normal come back to their foot.
        for (s, t) in grid(&p) {
            for d in [0.0, 0.01, -0.05] {
                let n = p.normal(s, t).unwrap().get();
                let x = p.point(s, t) + n * d;
                let f = p.project(x);
                assert!(
                    (f.distance - d.abs()).abs() <= 1e-12,
                    "{s} {t} {d}: {}",
                    f.distance
                );
                assert!(f.point.distance(p.point(s, t)) <= 1e-9, "{s} {t} {d}");
                assert_eq!(f.point, p.point(f.param.0, f.param.1));
            }
        }
        // Points anywhere are no farther than the nearest of a dense
        // sample of the surface.
        let b = p.bounds();
        let (lo, hi) = (b.min(), b.max());
        let samples: Vec<Point3> = {
            let [d0, d1] = p.spine().domain();
            let mut v = Vec::new();
            for i in 0..=400 {
                for j in 0..=60 {
                    let s = d0 + (d1 - d0) * f64::from(i) / 400.0;
                    let t = -PI + TAU * f64::from(j) / 60.0;
                    v.push(p.point(s, t));
                }
            }
            v
        };
        for k in 0..40 {
            let f = |a: f64, b: f64, i: u32| a + (b - a) * (f64::from(i * 37 % 101) / 100.0);
            let x = Point3::new(
                f(lo.x, hi.x, k),
                f(lo.y, hi.y, k + 13),
                f(lo.z, hi.z, k + 29),
            );
            let near = samples
                .iter()
                .map(|q| q.distance(x))
                .fold(f64::INFINITY, f64::min);
            let got = p.project(x);
            assert!(
                got.distance <= near + 1e-9,
                "{x:?}: {} > {near}",
                got.distance
            );
            assert!((got.point.distance(x) - got.distance).abs() <= 1e-15);
        }
    }
}

#[test]
fn bounds_and_moves() {
    for p in both() {
        let b = p.bounds().grow(1e-12);
        for (s, t) in grid(&p) {
            let x = p.point(s, t);
            assert!(
                x.x >= b.min().x && x.y >= b.min().y && x.z >= b.min().z,
                "{x:?}"
            );
            assert!(x.x <= b.max().x && x.y <= b.max().y && x.z <= b.max().z);
        }
        let r = Rigid::rotation(Vector3::new(1.0, 2.0, 3.0).normalize().unwrap(), 0.7)
            .then_after(&Rigid::translation(Vector3::new(1.0, -2.0, 0.5)));
        let m = p.transformed(&r);
        for (s, t) in grid(&p) {
            assert!(m.point(s, t).distance(r.apply_point(p.point(s, t))) <= 1e-12);
        }
    }
}

#[test]
fn derivative_bounds_hold() {
    for p in both() {
        let [d0, d1] = p.spine().domain();
        let h = (d1 - d0) / 7.0;
        for i in 0..7 {
            let rs = [d0 + h * f64::from(i), d0 + h * f64::from(i + 1)];
            for rt in [[-PI, PI], [-0.3, 0.4], [2.0, 3.0]] {
                let b = Surface::Pipe(Arc::new(p.clone())).derivative_bound([rs, rt]);
                assert!(b.duu.is_finite() && b.turn_u.is_finite(), "{rs:?} {rt:?}");
                for a in 0..=10 {
                    for c in 0..=10 {
                        let s = rs[0] + (rs[1] - rs[0]) * f64::from(a) / 10.0;
                        let t = rt[0] + (rt[1] - rt[0]) * f64::from(c) / 10.0;
                        let e = p.eval(s, t);
                        assert!(e.duu.length() <= b.duu, "duu at {s}, {t}");
                        assert!(e.duv.length() <= b.duv, "duv at {s}, {t}");
                        assert!(e.dvv.length() <= b.dvv, "dvv at {s}, {t}");
                        let k = 1e-6;
                        let turn = |a: Option<UnitVector3>, b: Option<UnitVector3>| {
                            (a.unwrap().get() - b.unwrap().get()).length() / (2.0 * k)
                        };
                        let tu = turn(p.normal(s + k, t), p.normal(s - k, t));
                        assert!(tu <= b.turn_u * (1.0 + 1e-6), "turn_u at {s}, {t}");
                        let tv = turn(p.normal(s, t + k), p.normal(s, t - k));
                        assert!(tv <= b.turn_v * (1.0 + 1e-6), "turn_v at {s}, {t}");
                    }
                }
            }
        }
        // Over a small box the bounds are close to the true values: the
        // frame's enclosures are tabulated over stretches of spine, each
        // narrow to an eighth of its size.
        let (s, t) = (d0 + (d1 - d0) * 0.3, FRAC_PI_2);
        let b = p.derivative_bound([[s, s + 1e-4], [t, t + 1e-4]]);
        assert!(
            b.dvv <= R * 1.01 && b.duu <= p.eval(s, t).duu.length() * 1.5 + 1e-9,
            "{b:?} {:?}",
            p.eval(s, t)
        );
    }
}

#[test]
fn pcurves_on_pipes() {
    // Round the cylinder, the ball touches it along an ellipse with the
    // spine's own parameter: the spine scaled by 3 / (3 + R) towards the
    // axis.
    let p = round_cylinder();
    let Curve::Ellipse(e) = p.spine() else {
        unreachable!()
    };
    let k = 3.0 / (3.0 + R);
    let f = e.frame();
    let major = f.x().get() * e.major();
    let squeezed = Vector3::new(major.x * k, major.y * k, major.z);
    let frame = Frame::new(f.origin(), squeezed.cross(f.y().get()), squeezed).unwrap();
    let contact = Curve::Ellipse(Ellipse::new(frame, squeezed.length(), e.minor() * k).unwrap());
    for i in 0..8 {
        let t = TAU * f64::from(i) / 8.0;
        assert!(contact.point(t).distance(p.point(t, 0.0)) <= 1e-13, "{t}");
    }
    let surface = Surface::Pipe(Arc::new(p.clone()));
    // An exact pcurve: the line θ = 0, by the spine's parameter.
    let (c2, map) = crate::pcurve::exact(&surface, &contact, [0.5, 2.0], 1e-8).unwrap();
    let q = c2.point(map[0] + map[1] * 1.3);
    assert!((q.x - 1.3).abs() <= 1e-9 && q.y.abs() <= 1e-9, "{q:?}");
    // A fitted one, certified through the pipe's first derivative bounds.
    // unmetered: a test
    let (fitted, bound) =
        // unmetered: a test
        crate::intersect::fit_pcurve(&surface, &contact, [0.5, 2.0], &crate::work::Meter::free())
            .unwrap();
    assert!(bound <= 10.0 * crate::tol::LINEAR_RESOLUTION, "{bound}");
    for i in 0..=20 {
        let t = 0.5 + 1.5 * f64::from(i) / 20.0;
        let uv = fitted.point(t);
        assert!(surface.point(uv.x, uv.y).distance(contact.point(t)) <= bound);
    }
    // First derivative bounds hold.
    let (su, sv) = p.first_bound([[0.5, 2.0], [-1.0, 1.0]]);
    for i in 0..=20 {
        for j in 0..=20 {
            let e = p.eval(
                0.5 + 1.5 * f64::from(i) / 20.0,
                -1.0 + 2.0 * f64::from(j) / 20.0,
            );
            assert!(e.du.length() <= su && e.dv.length() <= sv);
        }
    }
}

#[test]
fn nurbs_within_a_tolerance() {
    for (p, range) in [(on_plane(), [0.0, 2.0]), (round_cylinder(), [0.5, 3.0])] {
        let (n, [rs, rt], bound) = p.to_nurbs_within(range, 1e-6).unwrap();
        assert!(bound <= 1e-6, "{bound}");
        assert_eq!((rs, rt), (Reparam::Identity, Reparam::Angle));
        for i in 0..=24 {
            for j in 0..=24 {
                let s = range[0] + (range[1] - range[0]) * f64::from(i) / 24.0;
                let t = TAU * f64::from(j) / 24.0;
                let d = n.point(s, rt.to_nurbs(t)).distance(p.point(s, t));
                assert!(d <= bound, "{d} > {bound} at {s}, {t}");
            }
        }
        // Tighter takes more spans.
        let (fine, ..) = p.to_nurbs_within(range, 1e-8).unwrap();
        assert!(fine.counts()[0] > n.counts()[0]);
    }
    // Outside a clamped spine's domain.
    let p = on_plane();
    assert_eq!(
        p.to_nurbs_within([-1.0, 1.0], 1e-6).err(),
        Some(Error::Degenerate)
    );
}

/// #2048 (ryukei 36.C): a fillet bands a folding pipe only where
/// `Pipe::new` refuses and `Pipe::new_folding` builds, and the two differ
/// only in `r κ < 1`: every other refusal of `refusals` is the folding
/// pipe's too, so a spine refused for anything but folding never reaches
/// the band. The fold alone is built folding.
#[test]
fn only_a_fold_is_built_folding() {
    let plane = Surface::Plane(Plane::new(Frame::WORLD));
    let p = on_plane();
    let line =
        Curve::Line(Line::new(Point3::new(0.0, 0.0, 1.0), Vector3::new(1.0, 0.0, 0.0)).unwrap());
    let circle = Curve::Circle(Circle::new(Frame::WORLD, 1.0).unwrap());
    let (n, _) = Surface::Sphere(Sphere::new(Frame::WORLD, 1.0).unwrap())
        .to_nurbs([[0.0; 2]; 2])
        .unwrap();
    let low = Surface::Plane(Plane::new(
        Frame::new(
            Point3::new(0.0, 0.0, R),
            Vector3::new(0.0, 1.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
    ));
    let k = KnotVector::clamped(2, &[0.0, 1.0], &[3, 3]).unwrap();
    let up = NurbsCurve::new(
        k,
        vec![
            Point3::new(0.0, 0.0, 1.0),
            Point3::new(1.0, 0.0, 1.0),
            Point3::new(1.0, 0.0, 3.0),
        ],
        None,
    )
    .unwrap();
    let others = [
        (line, 0.5, plane.clone()),
        (circle, 0.5, plane.clone()),
        (p.spine().clone(), 1e-9, plane.clone()),
        (p.spine().clone(), R, Surface::Nurbs(Arc::new(n))),
        (p.spine().clone(), R, low),
        (Curve::Nurbs(Arc::new(up)), 0.1, plane.clone()),
    ];
    for (k, (spine, r, anchor)) in others.into_iter().enumerate() {
        assert!(Pipe::new(spine.clone(), r, anchor.clone()).is_err(), "{k}");
        assert!(Pipe::new_folding(spine, r, anchor).is_err(), "{k}");
    }
    assert!(Pipe::new(p.spine().clone(), 5.0, plane.clone()).is_err());
    assert!(Pipe::new_folding(p.spine().clone(), 5.0, plane).is_ok());
}

/// A spline circle of radius 0.5 a unit above the plane `z = 0`: a pipe
/// of radius 0.6 about it folds past the circle's curvature, so
/// `Pipe::new` refuses it and `Pipe::new_folding` builds it, with the
/// same points.
#[test]
fn a_folding_pipe_is_built_only_on_request() {
    let frame = Frame::new(
        Point3::new(0.0, 0.0, 1.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .unwrap();
    let (n, _) = Circle::new(frame, 0.5).unwrap().to_nurbs().unwrap();
    let spine = Curve::Nurbs(Arc::new(n));
    let plane = Surface::Plane(Plane::new(Frame::WORLD));
    assert!(Pipe::new(spine.clone(), 0.6, plane.clone()).is_err());
    let p = Pipe::new_folding(spine.clone(), 0.6, plane.clone()).unwrap();
    assert!(p.folds());
    let regular = Pipe::new(spine.clone(), 0.4, plane.clone()).unwrap();
    assert!(!regular.folds());
    // The same parametrization: θ = 0 towards the plane.
    let q = p.point(0.3, 0.0);
    assert!((q.z - (1.0 - 0.6)).abs() < 1e-12);
}

/// A folding pipe never leaves the envelope, so nothing writes it: where
/// it folds it has no NURBS form. One made folding that doesn't fold
/// keeps its form.
#[test]
fn a_folding_pipe_has_no_nurbs_form() {
    let frame = Frame::new(
        Point3::new(0.0, 0.0, 1.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .unwrap();
    let (n, _) = Circle::new(frame, 0.5).unwrap().to_nurbs().unwrap();
    let spine = Curve::Nurbs(Arc::new(n));
    let plane = Surface::Plane(Plane::new(Frame::WORLD));
    let p = Pipe::new_folding(spine.clone(), 0.6, plane.clone()).unwrap();
    let range = spine.domain();
    assert_eq!(
        p.to_nurbs_within(range, 1e-6).err(),
        Some(Error::Degenerate)
    );
    let q = Pipe::new_folding(spine, 0.4, plane).unwrap();
    assert!(q.to_nurbs_within(range, 1e-6).is_ok());
}

/// The pipe of radius 0.6 about the spline circle of radius 0.5 a unit
/// above the plane `z = 0`, built folding, and the angle `±π/2` at which
/// it points away from the circle's centre (`e₂ = e₁ × t`, so which sign
/// depends on the circle's direction).
pub(crate) fn folding_ring() -> (Pipe, f64) {
    let frame = Frame::new(
        Point3::new(0.0, 0.0, 1.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .unwrap();
    let (n, _) = Circle::new(frame, 0.5).unwrap().to_nurbs().unwrap();
    let raw = Pipe::new_folding(
        Curve::Nurbs(Arc::new(n)),
        0.6,
        Surface::Plane(Plane::new(Frame::WORLD)),
    )
    .unwrap();
    let s = 0.2;
    let out = (raw.spine().point(s) - Point3::new(0.0, 0.0, 1.0))
        .normalize()
        .unwrap()
        .get();
    let away = if raw.normal(s, FRAC_PI_2).unwrap().get().dot(out) > 0.0 {
        FRAC_PI_2
    } else {
        -FRAC_PI_2
    };
    (raw, away)
}

/// That pipe folds on the side towards the circle's centre. Over the
/// quarter turn from the plane to the outside it is regular: banded
/// there it is certified, and its domain in `θ` is the band, not
/// periodic. A band about the inward direction is refused.
#[test]
fn a_band_is_certified_alone() {
    let (raw, away) = folding_ring();
    let band = [away.min(0.0), away.max(0.0)];
    let b = raw.banded(band).unwrap();
    assert!(!b.folds());
    assert_eq!(b.domain()[1], band);
    assert_eq!(b.periods().1, None);
    let inward = -away;
    assert!(raw.banded([inward - 0.2, inward + 0.2]).is_err());
    // Another radius keeps the band, certified over it again.
    assert_eq!(b.with_radius(0.55).unwrap().band(), Some(band));
}

/// A banded pipe projects within its band: a point off the band's side
/// has its foot on the band's nearer edge.
#[test]
fn a_banded_pipe_projects_within_its_band() {
    let (raw, away) = folding_ring();
    let band = [away.min(0.0), away.max(0.0)];
    let b = raw.banded(band).unwrap();
    let s = 0.2;
    // On the band: its own parameters back.
    let mid = 0.5 * (band[0] + band[1]);
    let q = b.project(b.point(s, mid));
    assert!((q.param.0 - s).abs() < 1e-9 && (q.param.1 - mid).abs() < 1e-9);
    // Straight off the side opposite the band: clamped to an edge.
    let p = b.spine().point(s) + (b.spine().point(s) - b.point(s, mid)) * 0.5;
    let q = b.project(p);
    assert!(q.param.1 >= band[0] && q.param.1 <= band[1]);
}

/// A banded pipe's NURBS form is its band of the turn alone, so the turn
/// past it, which folds, is never written: its `v` domain is the band
/// under `Reparam::Angle`, and over the band it is within its bound.
#[test]
fn a_banded_pipes_form_is_its_band() {
    let (raw, away) = folding_ring();
    let band = [away.min(0.0), away.max(0.0)];
    let b = raw.banded(band).unwrap();
    let range = [0.0, 1.0];
    let (n, rp, bound) = b.to_nurbs_within(range, 1e-7).unwrap();
    let v = n.domain()[1];
    for k in 0..2 {
        assert!(
            (v[k] - rp[1].to_nurbs(band[k])).abs() < 1e-12,
            "{v:?} {band:?}"
        );
    }
    for i in 0..=8 {
        for j in 0..=8 {
            let s = range[0] + (range[1] - range[0]) * f64::from(i) / 8.0;
            let t = band[0] + (band[1] - band[0]) * f64::from(j) / 8.0;
            let d = b
                .point(s, t)
                .distance(n.point(rp[0].to_nurbs(s), rp[1].to_nurbs(t)));
            assert!(d <= bound + 1e-12, "({s}, {t}): {d} past {bound}");
        }
    }
}

/// Certification's cost is bounded (ryukei 34.A's review): where cells
/// decide only once fully halved, 29.A's spine pass visits its whole tree,
/// `2^13 − 1` cells, and the band pass, which splits a cell four ways and
/// would visit about `4^12` (16.7 million) cells, stops undecided at
/// `THETA_CELLS`. A cell the band split decides early still certifies.
#[test]
fn certification_is_held_to_its_cells() {
    use std::cell::Cell;
    let n = 1u64 << MAX_DEPTH;
    let leaf = |w: f64, whole: f64| w <= whole / n as f64 * (1.0 + 1e-9);
    let cells = Cell::new(0u64);
    let spine_only = certify_cells(vec![[0.0, 1.0]], Some([0.0, 1.0]), false, None, |r, _| {
        cells.set(cells.get() + 1);
        leaf(r[1] - r[0], 1.0).then_some(true)
    });
    assert_eq!((spine_only, cells.get()), (Verdict::Regular, 2 * n - 1));
    cells.set(0);
    let both = certify_cells(
        vec![[0.0, 1.0]],
        Some([0.0, 1.0]),
        true,
        Some(THETA_CELLS),
        |r, t| {
            cells.set(cells.get() + 1);
            let t = t.expect("a band");
            (leaf(r[1] - r[0], 1.0) && leaf(t[1] - t[0], 1.0)).then_some(true)
        },
    );
    assert_eq!((both, cells.get()), (Verdict::Undecided, THETA_CELLS));
    cells.set(0);
    let early = certify_cells(
        vec![[0.0, 1.0]],
        Some([0.0, 1.0]),
        true,
        Some(THETA_CELLS),
        |_, t| {
            cells.set(cells.get() + 1);
            let t = t.expect("a band");
            (t[1] - t[0] <= 0.5).then_some(true)
        },
    );
    assert_eq!((early, cells.get()), (Verdict::Regular, 5));
}

/// [`least_span`] is what its derivation says, and at that length a
/// span's third derivative is known well enough wherever it sits: times
/// the radius, its enclosure is no wider than the pipe's own scale `1 /
/// r`. A tenth of it, far from the origin, is swamped (#1952's sliver).
#[test]
fn the_least_span_is_the_roundings() {
    assert!((least_span(0.2) / 9.1e-5 - 1.0).abs() < 0.01);
    assert!((least_span(2e-3) / 4.2e-6 - 1.0).abs() < 0.01);
    // An arc of radius 2 r and length l as one cubic by arc length, its
    // points rounded at x = `at`.
    let width = |r: f64, l: f64, at: f64| {
        let p = |t: f64| {
            let (s, c) = math::sin_cos(t / (2.0 * r));
            Vector3::new(2.0 * r * s, 2.0 * r * c, 0.0)
        };
        let d = |t: f64| {
            let (s, c) = math::sin_cos(t / (2.0 * r));
            Vector3::new(c, -s, 0.0)
        };
        let o = Point3::new(at, at, at);
        let pts = vec![
            o + p(0.0),
            o + (p(0.0) + d(0.0) * (l / 3.0)),
            o + (p(l) - d(l) * (l / 3.0)),
            o + p(l),
        ];
        let k = KnotVector::clamped(3, &[0.0, l], &[4, 4]).unwrap();
        let c = Curve::Nurbs(Arc::new(NurbsCurve::new(k, pts, None).unwrap()));
        let d3 = c.jet_box([0.0, l])[3];
        d3.iter().map(|x| x.hi() - x.lo()).fold(0.0, f64::max)
    };
    for r in [0.2, 2e-3] {
        for at in [0.0, 3.0, 499.0] {
            let w = width(r, least_span(r), at);
            assert!(r * w <= 1.0 / r, "r {r} at {at}: {w}");
        }
        let w = width(r, 0.1 * least_span(r), 499.0);
        assert!(r * w > 10.0 / r, "r {r}: {w}");
    }
}
