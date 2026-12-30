//! Bit-exact determinism check. Every CI platform must reproduce the hashes
//! in `tests/golden/determinism.txt`. After a deliberate change, regenerate
//! with `UPDATE_GOLDEN=1 cargo test -p ryukei --test determinism` and review
//! the diff like any other change.

use ryukei::geom::{
    Affine, Axis, Box3, Circle, Circle2, Cone, Curve, Curve2, Cylinder, Ellipse, Ellipse2, Frame,
    Frame2, Line, Line2, Plane, Point2, Point3, Rigid, Sphere, Surface, Torus, Vector2, Vector3,
};
use ryukei::interval::Interval;
use ryukei::math;
use ryukei::mesh::{BodyMesh, MeshParams, tessellate, tessellate_with};
use ryukei::name::Derive;
use ryukei::name::{Event, OpKey};
use ryukei::predicates::{self, Sign};
use ryukei::primitive;
use ryukei::sweep::{Loop, LoopKey, Profile, Segment, SegmentKey, ValidProfile, extrude, revolve};
use ryukei_testkit::euler_script::{Bytes, start, valid_step};
use ryukei_testkit::{Golden, Lcg, mesh, nurbs};

fn math_section(golden: &mut Golden) {
    let mut s = golden.section("math");
    let mut g = Lcg::new(0x6d61_7468);
    for _ in 0..4096 {
        let x = g.next_f64(-1.0e3, 1.0e3);
        let y = g.next_f64(-1.0e3, 1.0e3);
        let p = g.next_f64(1.0e-6, 1.0e3);
        let u = g.next_f64(-1.0, 1.0);
        for v in [
            math::sqrt(p),
            math::fma(x, y, p),
            math::sin(x),
            math::cos(x),
            math::sin_cos(x).0,
            math::sin_cos(x).1,
            math::tan(x),
            math::asin(u),
            math::acos(u),
            math::atan2(y, x),
            math::exp(u * 700.0),
            math::ln(p),
            math::pow(p, u * 10.0),
            math::hypot(x, y),
            math::cbrt(x),
        ] {
            s.f64(v);
        }
    }
}

fn geom_section(golden: &mut Golden) {
    let mut s = golden.section("geom");
    let mut g = Lcg::new(0x6765_6f6d);
    let mut chain = Rigid::IDENTITY;
    for _ in 0..1024 {
        let mut p = || {
            Point3::new(
                g.next_f64(-500.0, 500.0),
                g.next_f64(-500.0, 500.0),
                g.next_f64(-500.0, 500.0),
            )
        };
        let (a, b, c) = (p(), p(), p());
        let angle = g.next_f64(-10.0, 10.0);
        let step = match (b - a).normalize() {
            Some(axis) => {
                Rigid::translation(c.to_vector() * 1e-3).then_after(&Rigid::rotation(axis, angle))
            }
            None => Rigid::IDENTITY,
        };
        chain = step.then_after(&chain);
        let q = chain.apply_point(a);
        let v = (b - a).cross(c - a);
        let n = v
            .normalize()
            .map_or(Vector3::ZERO, |u| chain.apply_unit(u).get());
        let aff = Affine::scale(Vector3::new(angle, 2.0, -0.5)).then_after(&Affine::from(chain));
        let r = aff.inverse().map_or(Point3::ORIGIN, |i| i.apply_point(q));
        let bx = Box3::new(a, b).transform_rigid(&chain);
        for x in [
            q.x,
            q.y,
            q.z,
            v.x,
            v.y,
            v.z,
            n.x,
            n.y,
            n.z,
            r.x,
            r.y,
            r.z,
            bx.min().x,
            bx.max().z,
            a.distance(c),
            aff.determinant(),
        ] {
            s.f64(x);
        }
    }
    chain = chain.reorthonormalize();
    for row in chain.rotation_matrix() {
        for x in row {
            s.f64(x);
        }
    }
}

fn sign_bits(s: Sign) -> u64 {
    match s {
        Sign::Negative => 0,
        Sign::Zero => 1,
        Sign::Positive => 2,
    }
}

fn predicates_section(golden: &mut Golden) {
    let mut s = golden.section("predicates");
    let mut g = Lcg::new(0x7072_6564);
    for _ in 0..1024 {
        let mut c = || g.next_f64(-500.0, 500.0);
        let (a, b, d) = (
            Point3::new(c(), c(), c()),
            Point3::new(c(), c(), c()),
            Point3::new(c(), c(), c()),
        );
        let (t, u) = (c() / 250.0, c() / 250.0);
        // Near-degenerate: on the plane/line through a, b, d up to rounding.
        let on_plane = a + (b - a) * t + (d - a) * u;
        let on_line = Point2::new(a.x, a.y).lerp(Point2::new(b.x, b.y), t);
        let e = Point3::new(c(), c(), c());
        for sign in [
            predicates::orient2d(Point2::new(a.x, a.y), Point2::new(b.x, b.y), on_line),
            predicates::orient3d(a, b, d, on_plane),
            predicates::orient3d(a, b, d, e),
            predicates::incircle(
                Point2::new(a.x, a.y),
                Point2::new(b.x, b.y),
                Point2::new(d.x, d.y),
                on_line,
            ),
            predicates::insphere(a, b, d, e, on_plane),
        ] {
            s.u64(sign_bits(sign));
        }
    }
}

fn interval_section(golden: &mut Golden) {
    let mut s = golden.section("interval");
    let mut g = Lcg::new(0x6976_6c73);
    for _ in 0..1024 {
        let mut iv = || {
            let (a, b) = (g.next_f64(-1.0e3, 1.0e3), g.next_f64(-1.0e3, 1.0e3));
            Interval::new(a.min(b), a.max(b)).unwrap()
        };
        let (a, b, c) = (iv(), iv(), iv());
        let r = (a + b) * c - a;
        let q = r.checked_div(b).unwrap_or(r);
        let root = (a * a + b * b).sqrt().unwrap();
        for x in [r.lo(), r.hi(), q.lo(), q.hi(), root.lo(), root.hi()] {
            s.f64(x);
        }
    }
}

fn analytic_section(golden: &mut Golden) {
    let mut s = golden.section("analytic");
    let mut g = Lcg::new(0x616e_6c79);
    for _ in 0..256 {
        let mut c = || g.next_f64(-10.0, 10.0);
        let (o, z, x) = (
            Point3::new(c(), c(), c()),
            Vector3::new(c(), c(), c()),
            Vector3::new(c(), c(), c()),
        );
        let p = Point3::new(c(), c(), c());
        let (u, v) = (c(), c() / 10.0);
        let (r, k, a) = (
            c().abs() + 0.5,
            (c().abs() + 1.0) / 12.0,
            (c().abs() + 1.0) / 8.0,
        );
        let f = Frame::new(o, z, x).unwrap();
        let curves = [
            Curve::Line(Line::new(o, z).unwrap()),
            Curve::Circle(Circle::new(f, r).unwrap()),
        ];
        for cv in curves {
            let q = cv.point(u);
            let t = cv.tangent(u).unwrap().get();
            for x in [
                q.x,
                q.y,
                q.z,
                t.x,
                t.y,
                t.z,
                cv.distance(p),
                cv.project(p).param,
            ] {
                s.f64(x);
            }
        }
        let surfaces = [
            Surface::Plane(Plane::new(f)),
            Surface::Cylinder(Cylinder::new(f, r).unwrap()),
            Surface::Cone(Cone::new(f, r, a).unwrap()),
            Surface::Sphere(Sphere::new(f, r).unwrap()),
            Surface::Torus(Torus::new(f, r, r * k).unwrap()),
        ];
        for sf in surfaces {
            let q = sf.point(u, v);
            let n = sf.normal(u, v).unwrap().get();
            let (pu, pv) = sf.project(p).param;
            for x in [q.x, q.y, q.z, n.x, n.y, n.z, sf.distance(p), pu, pv] {
                s.f64(x);
            }
        }
    }
}

fn derivatives_section(golden: &mut Golden) {
    let mut s = golden.section("derivatives");
    let mut g = Lcg::new(0x6465_7276);
    for _ in 0..256 {
        let mut c = || g.next_f64(-10.0, 10.0);
        let (o, z, x) = (
            Point3::new(c(), c(), c()),
            Vector3::new(c(), c(), c()),
            Vector3::new(c(), c(), c()),
        );
        let (u, v) = (c(), c() / 10.0);
        let (r, k, a) = (
            c().abs() + 0.5,
            (c().abs() + 1.0) / 12.0,
            (c().abs() + 1.0) / 8.0,
        );
        let f = Frame::new(o, z, x).unwrap();
        let curves = [
            Curve::Line(Line::new(o, z).unwrap()),
            Curve::Circle(Circle::new(f, r).unwrap()),
        ];
        for cv in curves {
            let e = cv.eval(u);
            let b = cv.bounds([u, u + r]);
            for p in [e.point, b.min(), b.max()] {
                s.f64(p.x);
                s.f64(p.y);
                s.f64(p.z);
            }
            for w in [e.d1, e.d2] {
                s.f64(w.x);
                s.f64(w.y);
                s.f64(w.z);
            }
            s.f64(cv.curvature(u).unwrap());
        }
        let surfaces = [
            Surface::Plane(Plane::new(f)),
            Surface::Cylinder(Cylinder::new(f, r).unwrap()),
            Surface::Cone(Cone::new(f, r, a).unwrap()),
            Surface::Sphere(Sphere::new(f, r).unwrap()),
            Surface::Torus(Torus::new(f, r, r * k).unwrap()),
        ];
        for sf in surfaces {
            let e = sf.eval(u, v);
            let b = sf.bounds();
            for p in [e.point, b.min(), b.max()] {
                s.f64(p.x);
                s.f64(p.y);
                s.f64(p.z);
            }
            for w in [e.du, e.dv, e.duu, e.duv, e.dvv] {
                s.f64(w.x);
                s.f64(w.y);
                s.f64(w.z);
            }
            match sf.principal_curvatures(u, v) {
                Some(k) => {
                    s.f64(k.k1);
                    s.f64(k.k2);
                    for w in [k.dir1.get(), k.dir2.get()] {
                        s.f64(w.x);
                        s.f64(w.y);
                        s.f64(w.z);
                    }
                }
                None => s.u64(0),
            }
        }
    }
}

fn ellipse_section(golden: &mut Golden) {
    let mut s = golden.section("ellipse");
    let mut g = Lcg::new(0x656c_6c70);
    for _ in 0..512 {
        let mut c = || g.next_f64(-10.0, 10.0);
        let (o, z, x) = (
            Point3::new(c(), c(), c()),
            Vector3::new(c(), c(), c()),
            Vector3::new(c(), c(), c()),
        );
        let a = c().abs() + 0.5;
        let k = (c().abs() + 0.1) / 10.1;
        let e = Curve::Ellipse(Ellipse::new(Frame::new(o, z, x).unwrap(), a, a * k).unwrap());
        // Query points near the centre, where the solver works hardest.
        let p = o + Vector3::new(c(), c(), c()) * (a / 10.0);
        let t = c();
        let ev = e.eval(t);
        let foot = e.project(p);
        let b = e.bounds([0.0, 1.0]);
        for q in [ev.point, foot.point, b.min(), b.max()] {
            s.f64(q.x);
            s.f64(q.y);
            s.f64(q.z);
        }
        for w in [ev.d1, ev.d2] {
            s.f64(w.x);
            s.f64(w.y);
            s.f64(w.z);
        }
        s.f64(foot.param);
        s.f64(foot.distance);
        s.f64(e.curvature(t).unwrap());
    }
}

fn conversion_section(golden: &mut Golden) {
    let mut s = golden.section("conversion");
    let mut g = Lcg::new(0x636f_6e76);
    for _ in 0..64 {
        let mut c = || g.next_f64(-10.0, 10.0);
        let (o, z, x) = (
            Point3::new(c(), c(), c()),
            Vector3::new(c(), c(), c()),
            Vector3::new(c(), c(), c()),
        );
        let (r, k, a) = (
            c().abs() + 0.5,
            (c().abs() + 1.0) / 12.0,
            (c().abs() + 1.0) / 8.0,
        );
        let (t, h) = (c(), c().abs() + 0.1);
        let f = Frame::new(o, z, x).unwrap();
        let curves = [
            Curve::Line(Line::new(o, z).unwrap()),
            Curve::Circle(Circle::new(f, r).unwrap()),
            Curve::Ellipse(Ellipse::new(f, r, r * k).unwrap()),
        ];
        for cv in curves {
            let (n, rp) = cv.to_nurbs([t, t + h]).unwrap();
            for p in n.control_points() {
                s.f64(p.x);
                s.f64(p.y);
                s.f64(p.z);
            }
            for &w in n.weights() {
                s.f64(w);
            }
            s.f64(rp.to_nurbs(t));
            s.f64(rp.from_nurbs(t));
        }
        let cone = Cone::new(f, r, a).unwrap();
        let surfaces = [
            Surface::Plane(Plane::new(f)),
            Surface::Cylinder(Cylinder::new(f, r).unwrap()),
            Surface::Cone(cone),
            Surface::Sphere(Sphere::new(f, r).unwrap()),
            Surface::Torus(Torus::new(f, r, r * k).unwrap()),
        ];
        let v0 = cone.apex_v().max(t);
        for sf in surfaces {
            let (n, _) = sf.to_nurbs([[t, t + h], [v0, v0 + h]]).unwrap();
            for p in n.control_points() {
                s.f64(p.x);
                s.f64(p.y);
                s.f64(p.z);
            }
            for &w in n.weights() {
                s.f64(w);
            }
        }
    }
}

fn projection_section(golden: &mut Golden) {
    let mut s = golden.section("projection");
    let mut g = Lcg::new(0x7072_6f6a);
    let point = |g: &mut Lcg| {
        Point3::new(
            g.next_f64(-8.0, 8.0),
            g.next_f64(-8.0, 8.0),
            g.next_f64(-8.0, 8.0),
        )
    };
    for _ in 0..64 {
        let c = nurbs::any_curve(&mut g);
        for _ in 0..4 {
            let p = point(&mut g);
            let foot = c.project(p);
            for x in [
                foot.param,
                foot.point.x,
                foot.point.y,
                foot.point.z,
                foot.distance,
            ] {
                s.f64(x);
            }
            s.u64(c.local_minima(p).len() as u64);
        }
    }
    for _ in 0..16 {
        let sf = nurbs::any_surface(&mut g);
        for _ in 0..2 {
            let p = point(&mut g);
            let foot = sf.project(p);
            let (u, v) = foot.param;
            for x in [
                u,
                v,
                foot.point.x,
                foot.point.y,
                foot.point.z,
                foot.distance,
            ] {
                s.f64(x);
            }
        }
    }
}

fn pcurves_section(golden: &mut Golden) {
    let mut s = golden.section("pcurves");
    let mut g = Lcg::new(0x7063_7276);
    for _ in 0..128 {
        let mut c = || g.next_f64(-10.0, 10.0);
        let (o, x) = (Point2::new(c(), c()), Vector2::new(c(), c()));
        let (r, k, t) = (c().abs() + 0.5, (c().abs() + 1.0) / 12.0, c());
        let p = Point2::new(c(), c());
        let f = Frame2::new(o, x, t > 0.0).unwrap();
        let curves = [
            Curve2::Line2(Line2::new(o, x).unwrap()),
            Curve2::Circle2(Circle2::new(f, r).unwrap()),
            Curve2::Ellipse2(Ellipse2::new(f, r, r * k).unwrap()),
        ];
        for cv in curves {
            let e = cv.eval(t);
            let foot = cv.project(p);
            for v in [e.point.x, e.point.y, e.d1.x, e.d1.y, e.d2.x, e.d2.y] {
                s.f64(v);
            }
            for v in [foot.param, foot.point.x, foot.point.y, foot.distance] {
                s.f64(v);
            }
        }
    }
    for _ in 0..64 {
        let n = nurbs::any_curve2(&mut g);
        let p = Point2::new(g.next_f64(-8.0, 8.0), g.next_f64(-8.0, 8.0));
        let foot = n.project(p);
        for v in [foot.param, foot.point.x, foot.point.y, foot.distance] {
            s.f64(v);
        }
    }
}

fn nurbs_bodies_section(golden: &mut Golden) {
    let mut s = golden.section("nurbs_bodies");
    let axis = Vector3::new(1.0, -2.0, 0.5).normalize().unwrap();
    let at = Rigid::translation(Vector3::new(12.5, -3.25, 100.0))
        .then_after(&Rigid::rotation(axis, 2.5));
    let key = OpKey(0x6e75_7262);
    let bodies = [
        primitive::block(key, 1.5, 2.25, 0.75, &at),
        primitive::cylinder(key, 0.5, 3.0, &at),
        primitive::cone(key, 1.25, 2.0, &at),
        primitive::frustum(key, 2.0, 0.5, 1.0, &at),
    ];
    for result in bodies {
        let (mut body, _) = result.unwrap();
        nurbs::convert_body(&mut body).unwrap();
        s.str(&body.dump());
    }
}

fn primitives_section(golden: &mut Golden) {
    let mut s = golden.section("primitives");
    let axis = Vector3::new(1.0, -2.0, 0.5).normalize().unwrap();
    let placements = [
        Rigid::IDENTITY,
        Rigid::translation(Vector3::new(12.5, -3.25, 100.0))
            .then_after(&Rigid::rotation(axis, 2.5)),
    ];
    for (i, at) in placements.iter().enumerate() {
        let key = OpKey(0x7072_696d + i as u128);
        let bodies = [
            primitive::block(key, 1.5, 2.25, 0.75, at),
            primitive::cylinder(key, 0.5, 3.0, at),
            primitive::cone(key, 1.25, 2.0, at),
            primitive::frustum(key, 2.0, 0.5, 1.0, at),
            primitive::sphere(key, 4.0, at),
            primitive::torus(key, 3.0, 0.75, at),
        ];
        for result in bodies {
            let (body, journal) = result.unwrap();
            s.str(&body.dump());
            for e in journal.events() {
                if let Event::Created(n) = e {
                    s.u64(n.to_u128() as u64);
                    s.u64((n.to_u128() >> 64) as u64);
                }
            }
        }
    }
}

/// Every field of a mesh, bit for bit.
fn hash_mesh(s: &mut ryukei_testkit::Section<'_>, m: &BodyMesh) {
    s.u64(m.positions.len() as u64);
    for p in &m.positions {
        for x in p.to_array() {
            s.f64(x);
        }
    }
    for c in &m.corners {
        s.u64(u64::from(c.position));
        s.f64(c.uv.x);
        s.f64(c.uv.y);
        for x in c.normal.get().to_array() {
            s.f64(x);
        }
    }
    for t in &m.triangles {
        for &i in t {
            s.u64(u64::from(i));
        }
    }
    for f in &m.faces {
        s.u64(f.face.index() as u64);
        for x in [
            f.corners.start,
            f.corners.end,
            f.triangles.start,
            f.triangles.end,
        ] {
            s.u64(u64::from(x));
        }
    }
    for e in &m.edges {
        s.u64(e.edge.index() as u64);
        for (&i, &t) in e.positions.iter().zip(&e.params) {
            s.u64(u64::from(i));
            s.f64(t);
        }
    }
    s.u64(m.faults.len() as u64);
}

fn meshes_section(golden: &mut Golden) {
    let mut s = golden.section("meshes");
    let axis = Vector3::new(1.0, -2.0, 0.5).normalize().unwrap();
    let at = Rigid::translation(Vector3::new(12.5, -3.25, 100.0))
        .then_after(&Rigid::rotation(axis, 2.5));
    let key = OpKey(0x6d65_7368);
    for place in [Rigid::IDENTITY, at] {
        let bodies = [
            primitive::block(key, 1.5, 2.25, 0.75, &place),
            primitive::cylinder(key, 0.5, 3.0, &place),
            primitive::cone(key, 1.25, 2.0, &place),
            primitive::frustum(key, 2.0, 0.5, 1.0, &place),
            primitive::sphere(key, 4.0, &place),
            primitive::torus(key, 3.0, 0.75, &place),
        ];
        for result in bodies {
            let (body, _) = result.unwrap();
            for p in [MeshParams::new(2e-3, 0.3), MeshParams::new(2e-2, 0.8)] {
                hash_mesh(&mut s, &tessellate(&body, &p).unwrap());
            }
        }
    }
    let mut bodies: Vec<_> = [
        primitive::block(key, 1.5, 2.25, 0.75, &at),
        primitive::cylinder(key, 0.5, 3.0, &at),
        primitive::cone(key, 1.25, 2.0, &at),
        primitive::frustum(key, 2.0, 0.5, 1.0, &at),
    ]
    .into_iter()
    .map(|r| {
        let mut b = r.unwrap().0;
        nurbs::convert_body(&mut b).unwrap();
        b
    })
    .collect();
    bodies.push(mesh::bump_block(key, [1.5, 2.25, 0.75], 0.5, &at).unwrap());
    for body in &bodies {
        hash_mesh(
            &mut s,
            &tessellate(body, &MeshParams::new(2e-2, 0.5)).unwrap(),
        );
    }
}

fn euler_section(golden: &mut Golden) {
    let mut s = golden.section("euler");
    let mut g = Lcg::new(0x6575_6c72);
    let data: Vec<u8> = (0..4000).map(|_| (g.next_u64() >> 56) as u8).collect();
    let mut body = start();
    let mut bytes = Bytes::new(&data);
    let mut n = 0u128;
    while !bytes.is_empty() {
        n += 1;
        if let Some(step) = valid_step(&mut body, OpKey(1000 + n), &mut bytes) {
            s.str(step.op);
            for e in step.journal.events() {
                let (tag, names) = match e {
                    Event::Created(n) => (0, vec![*n]),
                    Event::Deleted(n) => (1, vec![*n]),
                    Event::Modified(n) => (2, vec![*n]),
                    Event::Split { parent, children } => (
                        3,
                        [*parent]
                            .into_iter()
                            .chain(children.iter().copied())
                            .collect(),
                    ),
                    Event::Merged { parents, child } => {
                        (4, parents.iter().copied().chain([*child]).collect())
                    }
                    Event::Placed { from, to, .. } => (5, vec![*from, *to]),
                    Event::Replaced { old, new } => {
                        (6, [*old].into_iter().chain(new.iter().copied()).collect())
                    }
                };
                s.u64(tag);
                for n in names {
                    s.u64(n.to_u128() as u64);
                    s.u64((n.to_u128() >> 64) as u64);
                }
            }
        }
    }
    s.str(&body.dump());
}

/// A profile in a tilted frame: loops of lines and arcs, `(x, y)` pairs
/// in order for a polygon or `(cx, cy, r)` for a whole circle.
fn sweep_profile(loops: &[&[f64]], circle: &[bool]) -> ValidProfile {
    let frame = Frame::new(
        Point3::new(2.5, -1.0, 0.75),
        Vector3::new(0.25, -0.5, 1.0),
        Vector3::new(1.0, 0.5, 0.0),
    )
    .unwrap();
    let mut key = 0u128;
    let loops = loops
        .iter()
        .zip(circle)
        .enumerate()
        .map(|(l, (pts, &round))| {
            let segments = if round {
                key += 1;
                let f = Frame2::new(Point2::new(pts[0], pts[1]), Vector2::new(1.0, 0.0), true);
                vec![Segment {
                    key: SegmentKey(key),
                    curve: Curve2::Circle2(Circle2::new(f.unwrap(), pts[2]).unwrap()),
                    t0: 0.0,
                    t1: core::f64::consts::TAU,
                }]
            } else {
                let n = pts.len() / 2;
                (0..n)
                    .map(|i| {
                        key += 1;
                        let j = (i + 1) % n;
                        let a = Point2::new(pts[2 * i], pts[2 * i + 1]);
                        let b = Point2::new(pts[2 * j], pts[2 * j + 1]);
                        Segment {
                            key: SegmentKey(key),
                            curve: Curve2::Line2(Line2::through(a, b).unwrap()),
                            t0: 0.0,
                            t1: a.distance(b),
                        }
                    })
                    .collect()
            };
            Loop {
                key: LoopKey(l as u128 + 1),
                segments,
            }
        })
        .collect();
    ValidProfile::new(Profile { frame, loops }).unwrap()
}

/// A rectangle, counterclockwise, for `text_section` (as `unite_props.rs`'s `rect`).
fn unite_rect(key: u128, x: f64, y: f64, w: f64, h: f64) -> Loop {
    let pts = [(x, y), (x + w, y), (x + w, y + h), (x, y + h)];
    Loop {
        key: LoopKey(key),
        segments: (0..4)
            .map(|i| {
                let (a, b) = (pts[i], pts[(i + 1) % 4]);
                let (p, q) = (Point2::new(a.0, a.1), Point2::new(b.0, b.1));
                Segment {
                    key: SegmentKey(key * 10 + i as u128),
                    curve: Curve2::Line2(Line2::through(p, q).unwrap()),
                    t0: 0.0,
                    t1: p.distance(q),
                }
            })
            .collect(),
    }
}

/// A disc's circle, counterclockwise, for `text_section`.
fn unite_disc(key: u128, x: f64, y: f64, r: f64) -> Loop {
    let f = Frame2::new(Point2::new(x, y), Vector2::new(1.0, 0.0), true).unwrap();
    Loop {
        key: LoopKey(key),
        segments: vec![Segment {
            key: SegmentKey(key * 10),
            curve: Curve2::Circle2(Circle2::new(f, r).unwrap()),
            t0: 0.0,
            t1: core::f64::consts::TAU,
        }],
    }
}

/// Unions of overlapping loops (ryucad 55.A): crossing squares, a shared
/// edge, and a bar through a disc.
fn text_section(golden: &mut Golden) {
    use ryukei::sweep::unite_loops;
    let mut s = golden.section("text");
    let key = OpKey(0x7465_7874);
    let cases: Vec<Vec<Loop>> = vec![
        vec![
            unite_rect(1, 0.0, 0.0, 2.0, 2.0),
            unite_rect(2, 1.0, 1.0, 2.0, 2.0),
        ],
        vec![
            unite_rect(1, 0.0, 0.0, 1.0, 1.0),
            unite_rect(2, 1.0, 0.0, 1.0, 1.0),
        ],
        vec![
            unite_disc(1, 0.0, 0.0, 2.0),
            unite_rect(2, -2.5, -0.25, 5.0, 0.5),
        ],
    ];
    for loops in cases {
        let u = unite_loops(key, Frame::WORLD, loops).unwrap();
        for lump in u.profile.lumps() {
            for l in std::iter::once(&lump.outer).chain(&lump.holes) {
                s.u64(l.key.0 as u64);
                s.u64((l.key.0 >> 64) as u64);
                s.f64(l.area);
                for seg in &l.segments {
                    s.u64(seg.key.0 as u64);
                    s.f64(seg.t0);
                    s.f64(seg.t1);
                }
            }
        }
    }
}

fn sweeps_section(golden: &mut Golden) {
    let mut s = golden.section("sweeps");
    let key = OpKey(0x7377_6570);
    let square = [0.0, 0.0, 2.0, 0.0, 2.0, 1.5, 0.0, 1.5];
    let off_axis = [1.0, 0.0, 2.0, 0.0, 2.0, 1.5, 1.0, 1.5];
    let against = [0.0, 0.0, 1.0, 0.0, 1.0, 1.5, 0.0, 1.5];
    let holed = sweep_profile(&[&square, &[1.0, 0.75, 0.4]], &[false, true]);
    let lumps = sweep_profile(&[&square, &[4.0, 0.75, 0.5]], &[false, true]);
    let ring = sweep_profile(&[&off_axis, &[1.5, 0.75, 0.25]], &[false, true]);
    let torus = sweep_profile(&[&[2.0, 0.0, 0.5]], &[true]);
    let solid = sweep_profile(&[&against], &[false]);
    // A NURBS blob off the axis: an extrusion and a revolution.
    let curve = nurbs::blob2(&mut Lcg::new(0x626c_6f62), Point2::new(2.0, 0.5), 0.75);
    let [t0, t1] = curve.domain();
    let blob = ValidProfile::new(Profile {
        frame: *solid.frame(),
        loops: vec![Loop {
            key: LoopKey(1),
            segments: vec![Segment {
                key: SegmentKey(1),
                curve: Curve2::Nurbs2(std::sync::Arc::new(curve)),
                t0,
                t1,
            }],
        }],
    })
    .unwrap();
    let frame = holed.frame();
    let (n, x, y) = (frame.z().get(), frame.x().get(), frame.y().get());
    let axis = Axis::new(frame.origin(), y).unwrap();
    let bodies = [
        extrude(key, &holed, n, 0.0, 1.0),
        extrude(key, &holed, n + x * 0.5, -0.25, 0.75),
        extrude(key, &lumps, -n, 0.0, 0.5),
        revolve(key, &ring, axis, 0.25, 2.0),
        // A cavity: the ring turned whole.
        revolve(key, &ring, axis, 0.0, core::f64::consts::TAU),
        revolve(key, &torus, axis, 0.0, core::f64::consts::TAU),
        revolve(key, &solid, axis, 0.0, core::f64::consts::TAU),
        revolve(key, &solid, axis, -1.0, 1.0),
        extrude(key, &blob, n, 0.0, 1.0),
        revolve(key, &blob, axis, 0.0, 1.5),
    ];
    for result in bodies {
        let (body, journal) = result.unwrap();
        s.str(&body.dump());
        for e in journal.events() {
            if let Event::Created(n) = e {
                s.u64(n.to_u128() as u64);
                s.u64((n.to_u128() >> 64) as u64);
            }
        }
        hash_mesh(
            &mut s,
            &tessellate(&body, &MeshParams::new(2e-2, 0.5)).unwrap(),
        );
    }
}

/// Intersections: curve–surface hits, surface–surface branches with their
/// pcurves (closed forms and traced), face–face stretches and the
/// self-intersection check.
fn intersections_section(golden: &mut Golden) {
    use ryukei::intersect::{
        CurveHit, FaceMeet, Side, SurfaceHit, curve_surface, face_face, surface_surface,
    };
    let mut s = golden.section("intersections");
    let side = |x: Side| match x {
        Side::Negative => 0u64,
        Side::Positive => 1,
        Side::Beyond => 2,
    };
    let f = |o: (f64, f64, f64), z: (f64, f64, f64)| {
        Frame::new(
            Point3::new(o.0, o.1, o.2),
            Vector3::new(z.0, z.1, z.2),
            Vector3::new(1.0, 0.2, 0.1),
        )
        .unwrap()
    };
    let z = (0.0, 0.0, 1.0);
    let surfaces = [
        Surface::Plane(Plane::new(f((0.0, 0.0, 0.3), (0.2, 0.1, 1.0)))),
        Surface::Cylinder(Cylinder::new(f((0.0, 0.0, 0.0), z), 1.0).unwrap()),
        Surface::Cone(Cone::new(f((0.1, 0.0, 0.0), z), 1.0, 0.5).unwrap()),
        Surface::Sphere(Sphere::new(f((1.2, 0.0, 0.0), z), 1.0).unwrap()),
        Surface::Torus(Torus::new(f((0.0, 0.0, 0.0), z), 3.0, 1.0).unwrap()),
        Surface::Cylinder(Cylinder::new(f((0.0, 0.3, 0.0), (1.0, 0.0, 0.0)), 0.6).unwrap()),
        Surface::Sphere(Sphere::new(f((0.0, 0.0, 1.5), z), 2.0).unwrap()),
    ];
    let mut g = Lcg::new(0x696e_7473);
    for surface in &surfaces {
        for _ in 0..16 {
            let o = Point3::new(
                g.next_f64(-3.0, 3.0),
                g.next_f64(-3.0, 3.0),
                g.next_f64(-3.0, 3.0),
            );
            let d = Vector3::new(
                g.next_f64(-1.0, 1.0),
                g.next_f64(-1.0, 1.0),
                g.next_f64(-1.0, 1.0),
            );
            let curve = if g.next_f64(0.0, 1.0) < 0.5 {
                Line::new(o, d).map(Curve::Line).ok()
            } else {
                Frame::new(o, d, Vector3::new(1.0, 0.0, 0.0))
                    .ok()
                    .and_then(|fr| Circle::new(fr, g.next_f64(0.5, 3.0)).ok())
                    .map(Curve::Circle)
            };
            let Some(curve) = curve else { continue };
            let range = match curve {
                Curve::Line(_) => [-6.0, 6.0],
                _ => [0.0, core::f64::consts::TAU],
            };
            match curve_surface(&curve, range, surface, 1e-8) {
                Err(_) => s.u64(99),
                Ok(hits) => {
                    for h in hits {
                        match h {
                            CurveHit::Point {
                                t,
                                point,
                                before,
                                after,
                            } => {
                                s.f64(t);
                                s.f64(point.x);
                                s.u64(side(before) * 3 + side(after));
                            }
                            CurveHit::On { t } => {
                                s.f64(t[0]);
                                s.f64(t[1]);
                            }
                        }
                    }
                }
            }
        }
    }
    let region = Box3::new(Point3::new(-6.0, -6.0, -6.0), Point3::new(6.0, 6.0, 6.0));
    for (i, a) in surfaces.iter().enumerate() {
        for b in &surfaces[i + 1..] {
            match surface_surface(a, b, &region) {
                Err(_) => s.u64(99),
                Ok(SurfaceHit::Coincident { same }) => s.u64(u64::from(same)),
                Ok(SurfaceHit::Meet { branches, points }) => {
                    for br in branches {
                        s.f64(br.tolerance);
                        s.u64(u64::from(br.tangent));
                        for k in 0..=8 {
                            let t = br.range[0] + (br.range[1] - br.range[0]) * f64::from(k) / 8.0;
                            let p = br.curve.point(t);
                            for x in [p.x, p.y, p.z] {
                                s.f64(x);
                            }
                            for (c2, map) in &br.pcurves {
                                let q = c2.point(map[0] + map[1] * t);
                                s.f64(q.x);
                                s.f64(q.y);
                            }
                        }
                    }
                    for p in points {
                        s.f64(p.x);
                    }
                }
            }
        }
    }
    let (block, _) = primitive::block(OpKey(1), 2.0, 2.0, 2.0, &Rigid::IDENTITY).unwrap();
    let (rod, _) = primitive::cylinder(
        OpKey(2),
        0.5,
        3.0,
        &Rigid::translation(Vector3::new(1.0, 1.0, -0.5)),
    )
    .unwrap();
    for fa in block.faces() {
        for fb in rod.faces() {
            match face_face((&block, fa), (&rod, fb)) {
                Ok(FaceMeet::Meet {
                    stretches,
                    contacts,
                    ..
                }) => {
                    s.u64(stretches.len() as u64 * 16 + contacts.len() as u64);
                    for st in stretches {
                        s.f64(st.range[0]);
                        s.f64(st.range[1]);
                    }
                }
                Ok(FaceMeet::Coincident { rims, .. }) => s.u64(1000 + rims.len() as u64),
                Err(_) => s.u64(99),
            }
        }
    }
    let torus = primitive::torus(OpKey(3), 2.0, 0.5, &Rigid::IDENTITY)
        .unwrap()
        .0;
    for body in [&block, &rod, &torus] {
        s.u64(ryukei::check::check_intersections(body).len() as u64);
    }
}

/// Intersections where a surface has no implicit form: curves against
/// splines and swept surfaces, splines against analytic surfaces and each
/// other, coincidence, and the self-intersection check of a swept body.
fn general_section(golden: &mut Golden) {
    use ryukei::geom::{Extrusion, Revolution};
    use ryukei::intersect::{CurveHit, SurfaceHit, curve_surface, surface_surface};
    use std::sync::Arc;
    let mut s = golden.section("general");
    let f = |o: (f64, f64, f64), z: (f64, f64, f64)| {
        Frame::new(
            Point3::new(o.0, o.1, o.2),
            Vector3::new(z.0, z.1, z.2),
            Vector3::new(1.0, 0.2, 0.1),
        )
        .unwrap()
    };
    let tau = core::f64::consts::TAU;
    let z = (0.0, 0.0, 1.0);
    let spline =
        |s: Surface, range: [[f64; 2]; 2]| Surface::Nurbs(Arc::new(s.to_nurbs(range).unwrap().0));
    let circle = Circle::new(f((0.2, 0.1, 0.0), (0.1, 0.0, 1.0)), 0.8).unwrap();
    let meridian = Frame::new(
        Point3::new(1.5, 0.0, 0.0),
        Vector3::new(0.0, -1.0, 0.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .unwrap();
    let surfaces = [
        spline(
            Surface::Plane(Plane::new(f((0.0, 0.0, 0.3), (0.2, 0.1, 1.0)))),
            [[-2.0, 2.0], [-2.0, 2.0]],
        ),
        spline(
            Surface::Cylinder(Cylinder::new(f((0.0, 0.0, 0.0), z), 1.0).unwrap()),
            [[0.0, tau], [-2.0, 2.0]],
        ),
        spline(
            Surface::Sphere(Sphere::new(f((1.2, 0.0, 0.0), z), 1.0).unwrap()),
            [[0.0, tau], [-1.4, 1.4]],
        ),
        Surface::Extrusion(Arc::new(
            Extrusion::new(
                Curve::Nurbs(Arc::new(circle.to_nurbs().unwrap().0)),
                Vector3::new(0.1, 0.2, 1.0),
            )
            .unwrap(),
        )),
        Surface::Revolution(Arc::new(
            Revolution::new(
                Frame::WORLD,
                Curve::Circle(Circle::new(meridian, 0.5).unwrap()),
            )
            .unwrap(),
        )),
    ];
    let mut g = Lcg::new(0x6765_6e65);
    for surface in &surfaces {
        for _ in 0..6 {
            let o = Point3::new(
                g.next_f64(-2.0, 2.0),
                g.next_f64(-2.0, 2.0),
                g.next_f64(-2.0, 2.0),
            );
            let d = Vector3::new(
                g.next_f64(-1.0, 1.0),
                g.next_f64(-1.0, 1.0),
                g.next_f64(-1.0, 1.0),
            );
            let Ok(line) = Line::new(o, d) else { continue };
            match curve_surface(&Curve::Line(line), [-5.0, 5.0], surface, 1e-8) {
                Err(_) => s.u64(99),
                Ok(hits) => {
                    for h in hits {
                        match h {
                            CurveHit::Point { t, point, .. } => {
                                s.f64(t);
                                s.f64(point.x);
                            }
                            CurveHit::On { t } => {
                                s.f64(t[0]);
                                s.f64(t[1]);
                            }
                        }
                    }
                }
            }
        }
    }
    let analytic = [
        Surface::Plane(Plane::new(f((0.0, 0.2, 0.0), (1.0, 0.3, 0.2)))),
        Surface::Cylinder(Cylinder::new(f((0.0, 0.3, 0.0), (1.0, 0.0, 0.0)), 0.6).unwrap()),
        Surface::Sphere(Sphere::new(f((0.0, 0.0, 1.5), z), 2.0).unwrap()),
    ];
    let region = Box3::new(Point3::new(-6.0, -6.0, -6.0), Point3::new(6.0, 6.0, 6.0));
    let mut pairs: Vec<(&Surface, &Surface)> = Vec::new();
    for a in &surfaces {
        pairs.push((a, &analytic[0]));
    }
    pairs.push((&surfaces[1], &analytic[1]));
    pairs.push((&surfaces[2], &analytic[2]));
    pairs.push((&surfaces[0], &surfaces[1]));
    pairs.push((&surfaces[1], &surfaces[2]));
    pairs.push((&surfaces[3], &surfaces[0]));
    pairs.push((&surfaces[4], &surfaces[0]));
    for (a, b) in pairs {
        match surface_surface(a, b, &region) {
            Err(_) => s.u64(99),
            Ok(SurfaceHit::Coincident { same }) => s.u64(u64::from(same)),
            Ok(SurfaceHit::Meet { branches, points }) => {
                for br in branches {
                    s.f64(br.tolerance);
                    s.u64(u64::from(br.tangent));
                    for k in 0..=8 {
                        let t = br.range[0] + (br.range[1] - br.range[0]) * f64::from(k) / 8.0;
                        let p = br.curve.point(t);
                        for x in [p.x, p.y, p.z] {
                            s.f64(x);
                        }
                        for (c2, map) in &br.pcurves {
                            let q = c2.point(map[0] + map[1] * t);
                            s.f64(q.x);
                            s.f64(q.y);
                        }
                    }
                }
                for p in points {
                    s.f64(p.x);
                }
            }
        }
    }
    // Coincident: a spline and its analytic surface, a part of it.
    let cyl = Surface::Cylinder(Cylinder::new(f((0.0, 0.0, 0.0), z), 1.0).unwrap());
    let part = spline(cyl.clone(), [[0.0, tau], [-0.5, 0.7]]);
    for (a, b) in [(&surfaces[1], &cyl), (&part, &surfaces[1])] {
        match surface_surface(a, b, &region) {
            Ok(SurfaceHit::Coincident { same }) => s.u64(u64::from(same)),
            _ => s.u64(99),
        }
    }
    // The self-intersection check of a periodic cubic blob extruded, its
    // side an extrusion meeting its planar caps.
    let n = 8;
    let pts: Vec<Point2> = (0..n)
        .map(|i| {
            let (sn, cs) = ryukei::math::sin_cos(tau * f64::from(i) / f64::from(n));
            let k = [1.0, 0.8, 1.1, 0.9][i as usize % 4];
            Point2::new(k * cs, k * sn)
        })
        .collect();
    let knots: Vec<f64> = (0..=n).map(f64::from).collect();
    let kv = ryukei::geom::KnotVector::periodic(3, &knots, &vec![1; n as usize + 1]).unwrap();
    let blob = Curve2::Nurbs2(Arc::new(
        ryukei::geom::NurbsCurve2::new(kv, pts, None).unwrap(),
    ));
    let profile = ValidProfile::new(Profile {
        frame: Frame::WORLD,
        loops: vec![Loop {
            key: LoopKey(1),
            segments: vec![Segment {
                key: SegmentKey(1),
                curve: blob,
                t0: 0.0,
                t1: f64::from(n),
            }],
        }],
    })
    .unwrap();
    let (body, _) =
        ryukei::sweep::extrude(OpKey(4), &profile, Vector3::new(0.0, 0.2, 1.0), 0.0, 1.0).unwrap();
    s.u64(ryukei::check::check_intersections(&body).len() as u64);
}

fn booleans_section(golden: &mut Golden) {
    use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
    let mut s = golden.section("booleans");
    let axis = Vector3::new(1.0, -2.0, 0.5).normalize().unwrap();
    let far = Rigid::translation(Vector3::new(12.5, -3.25, 100.0))
        .then_after(&Rigid::rotation(axis, 2.5));
    let key = OpKey(0x626f_6f6c);
    let at = |x: f64, y: f64, z: f64| Rigid::translation(Vector3::new(x, y, z));
    let y_axis = Vector3::new(0.0, 1.0, 0.0).normalize().unwrap();
    // A rod turned onto the x axis, through the upright one's middle.
    let across =
        at(-1.5, 0.0, 1.5).then_after(&Rigid::rotation(y_axis, core::f64::consts::FRAC_PI_2));
    let block = primitive::block(key, 2.0, 2.0, 2.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let rod = primitive::cylinder(key, 0.5, 3.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let thin = primitive::cylinder(key, 0.35, 3.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let ball = primitive::sphere(key, 0.8, &Rigid::IDENTITY).unwrap().0;
    let torus = primitive::torus(key, 1.0, 0.3, &Rigid::IDENTITY).unwrap().0;
    let slab = primitive::block(key, 3.0, 3.0, 0.4, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let cone = primitive::cone(key, 0.8, 1.5, &Rigid::IDENTITY).unwrap().0;
    // Each case: the target, then its tools in place.
    let cases: [(&ryukei::topo::Body, Vec<(&ryukei::topo::Body, Rigid)>); 5] = [
        (&block, vec![(&rod, at(1.0, 1.0, -0.5))]),
        (
            &block,
            vec![
                (&rod, at(0.6, 0.6, -0.5)),
                (&rod, at(1.4, 1.4, -0.5)),
                (&ball, at(2.0, 2.0, 2.0)),
            ],
        ),
        (&rod, vec![(&thin, across)]),
        (&torus, vec![(&slab, at(-1.5, -1.5, -0.1))]),
        (&cone, vec![(&ball, at(0.2, 0.0, 1.0))]),
    ];
    for place in [Rigid::IDENTITY, far] {
        for (target, tools) in &cases {
            let target = target.transformed(&place).unwrap();
            let tools: Vec<Tool> = tools
                .iter()
                .enumerate()
                .map(|(i, (body, p))| Tool {
                    key: ToolKey(i as u128 + 1),
                    body,
                    place: place.then_after(p),
                })
                .collect();
            for op in [BooleanOp::Unite, BooleanOp::Intersect, BooleanOp::Subtract] {
                match boolean(key, op, &target, &tools) {
                    Ok((body, journal)) => {
                        s.str(&body.dump());
                        s.u64(journal.events().len() as u64);
                        if body.counts().faces > 0 {
                            hash_mesh(
                                &mut s,
                                &tessellate(&body, &MeshParams::new(2e-2, 0.5)).unwrap(),
                            );
                        }
                    }
                    Err(e) => s.str(&format!("{e:?}")),
                }
            }
        }
    }
}

fn pipes_section(golden: &mut Golden) {
    use ryukei::geom::{KnotVector, NurbsCurve, Pipe};
    use ryukei::intersect::{CurveHit, SurfaceHit, curve_pipe, pipe_surface};
    use std::sync::Arc;
    let mut s = golden.section("pipes");
    let axis = Vector3::new(1.0, -2.0, 0.5).normalize().unwrap();
    let far = Rigid::translation(Vector3::new(12.5, -3.25, 100.0))
        .then_after(&Rigid::rotation(axis, 2.5));
    // A wavy spine rolling on the plane z = 0, and an ellipse rolling
    // round a cylinder.
    let k = KnotVector::clamped(3, &[0.0, 1.0, 2.0], &[4, 1, 4]).unwrap();
    let r = 0.25;
    let pts = [(0.0, 0.0), (1.0, 1.0), (2.0, -0.5), (3.0, 0.5), (4.0, 0.0)]
        .iter()
        .map(|&(x, y)| Point3::new(x, y, r))
        .collect();
    let wavy = Curve::Nurbs(Arc::new(NurbsCurve::new(k, pts, None).unwrap()));
    let on_plane = Surface::Pipe(Arc::new(
        Pipe::new(wavy, r, Surface::Plane(Plane::new(Frame::WORLD))).unwrap(),
    ));
    let (sn, cs) = (0.5, 0.75f64.sqrt());
    let tilted = Frame::new(
        Point3::new(0.0, 0.0, 1.0),
        Vector3::new(0.0, -sn, cs),
        Vector3::new(0.0, cs, sn),
    )
    .unwrap();
    let ellipse = Curve::Ellipse(Ellipse::new(tilted, 3.25 / cs, 3.25).unwrap());
    let round = Surface::Pipe(Arc::new(
        Pipe::new(
            ellipse,
            r,
            Surface::Cylinder(Cylinder::new(Frame::WORLD, 3.0).unwrap()),
        )
        .unwrap(),
    ));
    let mut g = Lcg::new(0x7069_7065);
    for pipe in [&on_plane, &round] {
        for place in [Rigid::IDENTITY, far] {
            let p = pipe.transformed(&place);
            let [[s0, s1], _] = p.domain();
            for _ in 0..24 {
                let (u, v) = (g.next_f64(s0, s1), g.next_f64(-3.0, 3.0));
                let e = p.eval(u, v);
                for x in [e.point.to_vector(), e.du, e.dv, e.duu, e.duv, e.dvv] {
                    for c in x.to_array() {
                        s.f64(c);
                    }
                }
                let q = e.point + Vector3::new(0.01, -0.02, 0.015);
                let f = p.project(q);
                s.f64(f.param.0);
                s.f64(f.param.1);
                s.f64(f.distance);
                let b = p.derivative_bound([[u, u + 0.01], [v, v + 0.1]]);
                for x in [b.duu, b.duv, b.dvv, b.turn_u, b.turn_v] {
                    s.f64(x);
                }
            }
        }
    }
    // A closed tube on its body, meshed.
    let mut b = ryukei::topo::Body::new();
    let surface = b.add_surface(round.clone());
    let (m, _) = ryukei::euler::mvfs(&mut b, OpKey(1), round.point(0.0, 0.0), surface).unwrap();
    ryukei::euler::kvr(&mut b, m.loop_).unwrap();
    s.str(&b.dump());
    hash_mesh(
        &mut s,
        &tessellate(&b, &MeshParams::new(2e-2, 0.5)).unwrap(),
    );
    // Where the wavy tube meets a plane across it and a sphere.
    let c = match &on_plane {
        Surface::Pipe(p) => p.spine().point(0.8),
        _ => unreachable!(),
    };
    let across = Frame::new(
        Point3::new(1.5, 0.0, 0.0),
        Vector3::new(1.0, 0.1, 0.0),
        Vector3::new(0.0, 1.0, 0.0),
    )
    .unwrap();
    let ball = Frame::new(c, Vector3::new(0.0, 0.0, 1.0), Vector3::new(1.0, 0.0, 0.0)).unwrap();
    let region = Box3::new(Point3::new(-9.0, -9.0, -9.0), Point3::new(9.0, 9.0, 9.0));
    for other in [
        Surface::Plane(Plane::new(across)),
        Surface::Sphere(Sphere::new(ball, 0.4).unwrap()),
    ] {
        match pipe_surface(&on_plane, &other, &region) {
            Ok(SurfaceHit::Meet { branches, points }) => {
                s.u64(points.len() as u64);
                for br in &branches {
                    s.f64(br.tolerance);
                    let [r0, r1] = br.range;
                    for i in 0..=8 {
                        for x in br
                            .curve
                            .point(r0 + (r1 - r0) * f64::from(i) / 8.0)
                            .to_array()
                        {
                            s.f64(x);
                        }
                    }
                }
            }
            other => s.str(&format!("{other:?}")),
        }
    }
    for _ in 0..8 {
        let o = Point3::new(
            g.next_f64(-1.0, 1.0),
            g.next_f64(-1.0, 1.0),
            g.next_f64(0.0, 1.0),
        );
        let d = Vector3::new(
            g.next_f64(0.5, 1.0),
            g.next_f64(-0.3, 0.3),
            g.next_f64(-0.2, 0.2),
        );
        let line = Curve::Line(Line::new(o, d).unwrap());
        match curve_pipe(&line, [0.0, 5.0], &on_plane, 1e-8) {
            Ok(hits) => {
                for h in hits {
                    match h {
                        CurveHit::Point { t, .. } => s.f64(t),
                        CurveHit::On { t } => {
                            s.f64(t[0]);
                            s.f64(t[1]);
                        }
                    }
                }
            }
            Err(e) => s.str(&format!("{e:?}")),
        }
    }
}

fn blends_section(golden: &mut Golden) {
    use ryukei::blend::{BlendKind, Chamfer, EdgeBlend, blend};
    use ryukei::name::{FaceRole, Name, Role};
    let mut s = golden.section("blends");
    let axis = Vector3::new(1.0, -2.0, 0.5).normalize().unwrap();
    let far = Rigid::translation(Vector3::new(12.5, -3.25, 100.0))
        .then_after(&Rigid::rotation(axis, 2.5));
    let key = OpKey(0x626c_656e);
    let face = |r: FaceRole| Name::derive(key, Role::Face(r), &[]);
    let edge = |a: FaceRole, b: FaceRole| {
        let mut f = [face(a), face(b)];
        f.sort();
        Name::derive(key, Role::Edge, &f)
    };
    let fillet = |radius: f64| BlendKind::Fillet { radius };
    let chamfer = BlendKind::Chamfer;
    let box_edge = edge(FaceRole::PlusX, FaceRole::PlusZ);
    let kinds = [
        fillet(0.25),
        chamfer(Chamfer::Equal { distance: 0.2 }),
        chamfer(Chamfer::Distances {
            first: 0.1,
            second: 0.3,
            first_face: face(FaceRole::PlusX),
        }),
        chamfer(Chamfer::DistanceAngle {
            distance: 0.2,
            angle: 0.5,
            face: face(FaceRole::PlusZ),
        }),
    ];
    for place in [Rigid::IDENTITY, far] {
        let mut cases: Vec<(ryukei::topo::Body, Vec<EdgeBlend>)> = Vec::new();
        let b = primitive::block(key, 1.0, 2.0, 3.0, &place).unwrap().0;
        for kind in kinds {
            cases.push((
                b.clone(),
                vec![EdgeBlend {
                    edge: box_edge,
                    kind,
                }],
            ));
        }
        let c = primitive::cylinder(key, 1.0, 1.5, &place).unwrap().0;
        let rims: Vec<Name> = c.edges().map(|e| c.edge(e).unwrap().name).collect();
        for kind in [fillet(0.2), chamfer(Chamfer::Equal { distance: 0.15 })] {
            let all = rims.iter().map(|&edge| EdgeBlend { edge, kind }).collect();
            cases.push((c.clone(), all));
        }
        for (body, blends) in &cases {
            match blend(key, body, blends) {
                Ok((r, journal)) => {
                    s.str(&r.dump());
                    s.u64(journal.events().len() as u64);
                    hash_mesh(
                        &mut s,
                        &tessellate(&r, &MeshParams::new(2e-2, 0.5)).unwrap(),
                    );
                }
                Err(e) => s.str(&format!("{e:?}")),
            }
        }
    }
}

/// ryukei 32.A (#1782): fillets past half an arc's radius, each a band
/// of a spindle torus: a cylinder's rims at 0.6 and 0.9 of its radius, at
/// the origin and placed far off askew. The body, its journal's length
/// and its mesh.
fn fillet_fixes_section(golden: &mut Golden) {
    use ryukei::blend::{BlendKind, EdgeBlend, blend};
    let mut s = golden.section("fillet_fixes");
    let axis = Vector3::new(1.0, -2.0, 0.5).normalize().unwrap();
    let far = Rigid::translation(Vector3::new(12.5, -3.25, 100.0))
        .then_after(&Rigid::rotation(axis, 2.5));
    let key = OpKey(0x3241);
    for place in [Rigid::IDENTITY, far] {
        let c = primitive::cylinder(key, 1.0, 3.0, &place).unwrap().0;
        for radius in [0.6, 0.9] {
            let blends: Vec<EdgeBlend> = c
                .edges()
                .map(|e| EdgeBlend {
                    edge: c.edge(e).unwrap().name,
                    kind: BlendKind::Fillet { radius },
                })
                .collect();
            match blend(key, &c, &blends) {
                Ok((r, journal)) => {
                    s.str(&r.dump());
                    s.u64(journal.events().len() as u64);
                    hash_mesh(
                        &mut s,
                        &tessellate(&r, &MeshParams::new(2e-2, 0.5)).unwrap(),
                    );
                }
                Err(e) => s.str(&format!("{e:?}")),
            }
        }
    }
}

/// ryukei 38.C (#1826): fillets at their arcs' own radius, the ball
/// standing still at each corner: a plate's rim, here and far off askew,
/// a pocket's floor, and the chain round a cube's one rounded edge. The
/// body, its journal's length and its mesh.
fn fillets_at_the_arcs_radius_section(golden: &mut Golden) {
    use ryukei::blend::{BlendKind, EdgeBlend, blend};
    use ryukei::topo::Body;
    use ryukei_testkit::blend_bytes::still_case;
    let mut s = golden.section("fillets_at_the_arcs_radius");
    let key = OpKey(0x3843);
    let mut record = |b: &Body, blends: &[EdgeBlend]| {
        let (r, journal) = blend(key, b, blends).unwrap();
        s.str(&r.dump());
        s.u64(journal.events().len() as u64);
        hash_mesh(
            &mut s,
            &tessellate(&r, &MeshParams::new(2e-2, 0.5)).unwrap(),
        );
    };
    let axis = Vector3::new(1.0, -2.0, 0.5).normalize().unwrap();
    let far = Rigid::translation(Vector3::new(12.5, -3.25, 100.0))
        .then_after(&Rigid::rotation(axis, 2.5));
    for pocket in 0..2u8 {
        // A radius of 0.25, runs of 0.25 and 1.25, twice as high.
        let case = still_case(&[0, 1, 0, 0, 0, 3, 0, 0, 0, pocket]).unwrap();
        record(&case.body, &case.blends);
        if pocket == 0 {
            record(&case.body.transformed(&far).unwrap(), &case.blends);
        }
    }
    let cube = primitive::block(key, 1.0, 1.0, 1.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let rounded = |b: &Body, f: &dyn Fn([Point3; 2]) -> bool| -> Vec<EdgeBlend> {
        b.edges()
            .map(|e| b.edge(e).unwrap())
            .filter(|e| f([e.start, e.end].map(|v| b.vertex(v).unwrap().point)))
            .map(|e| EdgeBlend {
                edge: e.name,
                kind: BlendKind::Fillet { radius: 0.25 },
            })
            .collect()
    };
    let upright = rounded(&cube, &|p| p.iter().all(|p| p.x > 0.9 && p.y > 0.9));
    let (b, _) = blend(OpKey(0x3844), &cube, &upright).unwrap();
    let chain = rounded(&b, &|p| {
        p.iter().all(|p| p.z > 0.9 && (p.x > 0.999 || p.y > 0.999))
    });
    assert_eq!((upright.len(), chain.len()), (1, 3));
    record(&b, &chain);
}

/// ryukei 32.B's blends (design 1531, #1786): a prism whose side is kinked
/// 1e-6 rad, its top's edges filleted, the kink taken as tangent; and a
/// rounded prism notched from below, the notch's bottom edge filleted,
/// then a pass from the notch's upright down that fillet's end curve and
/// round the foot, whose rail face changes from the wall to the
/// underside. Each body, its journal's length and its mesh.
fn fillet_runs_section(golden: &mut Golden) {
    use ryukei::blend::{BlendKind, EdgeBlend, blend};
    use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
    use ryukei::name::{Journal, Name};
    use ryukei::topo::Body;
    let mut s = golden.section("fillet_runs");
    let key = OpKey(0x3242);
    let record =
        |s: &mut ryukei_testkit::Section, r: Result<(Body, Journal), ryukei::Error>| match r {
            Ok((r, journal)) => {
                s.str(&r.dump());
                s.u64(journal.events().len() as u64);
                hash_mesh(s, &tessellate(&r, &MeshParams::new(2e-4, 0.5)).unwrap());
            }
            Err(e) => s.str(&format!("{e:?}")),
        };
    let fillets = |edges: &[Name], radius: f64| -> Vec<EdgeBlend> {
        edges
            .iter()
            .map(|&edge| EdgeBlend {
                edge,
                kind: BlendKind::Fillet { radius },
            })
            .collect()
    };
    // The edges whose two ends pass `f`.
    let edges = |b: &Body, f: &dyn Fn(Point3) -> bool| -> Vec<Name> {
        b.edges()
            .filter(|&e| {
                let x = b.edge(e).unwrap();
                f(b.vertex(x.start).unwrap().point) && f(b.vertex(x.end).unwrap().point)
            })
            .map(|e| b.edge(e).unwrap().name)
            .collect()
    };
    // The kinked prism, in sweep_profile's tilted frame.
    let profile = sweep_profile(
        &[&[0.0, 0.0, 0.02, 0.0, 0.04, 2e-8, 0.04, 0.01, 0.0, 0.01]],
        &[false],
    );
    let frame = profile.frame();
    let up = frame.z().get();
    let h = 0.005;
    let prism = extrude(key, &profile, up, 0.0, h).unwrap().0;
    let top = edges(&prism, &|p| ((p - frame.origin()).dot(up) - h).abs() < 1e-9);
    record(&mut s, blend(key, &prism, &fillets(&top, 0.002)));
    // The notched rounded prism, in millimetres.
    let mm = 1e-3;
    let p = Point2::new;
    let line = |k: u128, a: Point2, b: Point2| Segment {
        key: SegmentKey(k),
        curve: Curve2::Line2(Line2::through(a, b).unwrap()),
        t0: 0.0,
        t1: a.distance(b),
    };
    let big = 5.0 * mm;
    let arc = |k: u128, x: f64, y: f64, t0: f64| Segment {
        key: SegmentKey(k),
        curve: Curve2::Circle2(
            Circle2::new(
                Frame2::new(p(x, y), Vector2::new(1.0, 0.0), true).unwrap(),
                big,
            )
            .unwrap(),
        ),
        t0,
        t1: t0 + core::f64::consts::FRAC_PI_2,
    };
    let (w, l) = (40.0 * mm, 30.0 * mm);
    let (a, b) = (w - big, l - big);
    let half = core::f64::consts::FRAC_PI_2;
    let z = Vector3::new(0.0, 0.0, 1.0);
    let base = ValidProfile::new(Profile {
        frame: Frame::new(Point3::ORIGIN, z, Vector3::new(1.0, 0.0, 0.0)).unwrap(),
        loops: vec![Loop {
            key: LoopKey(1),
            segments: vec![
                line(11, p(big, 0.0), p(a, 0.0)),
                arc(12, a, big, -half),
                line(13, p(w, big), p(w, b)),
                arc(14, a, b, 0.0),
                line(15, p(a, l), p(big, l)),
                arc(16, big, b, half),
                line(17, p(0.0, b), p(0.0, big)),
                arc(18, big, big, 2.0 * half),
            ],
        }],
    })
    .unwrap();
    let rounded = extrude(key, &base, z, 0.0, 10.0 * mm).unwrap().0;
    let notch = primitive::block(OpKey(3), 10.0 * mm, 11.0 * mm, 6.0 * mm, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let tool = Tool {
        key: ToolKey(1),
        body: &notch,
        place: Rigid::translation(Vector3::new(10.0 * mm, -mm, -mm)),
    };
    let notched = boolean(OpKey(4), BooleanOp::Subtract, &rounded, &[tool])
        .unwrap()
        .0;
    let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
    let foot = edges(&notched, &|q| near(q.x, 10.0 * mm) && near(q.z, 0.0));
    let (first, _) = blend(key, &notched, &fillets(&foot, 3.0 * mm)).unwrap();
    let in_notch = |q: Point3| q.y > 0.5 * mm && q.x > 6.0 * mm && q.x < 21.0 * mm;
    let on_wall = |q: Point3| near(q.y, 0.0) && q.x > 6.0 * mm && q.x <= 10.0 * mm + 1e-9;
    let mut pass = edges(&first, &|q| near(q.z, 0.0) && !in_notch(q));
    pass.extend(edges(&first, &on_wall));
    record(&mut s, blend(key, &first, &fillets(&pass, mm)));
}

fn fillet_ends_section(golden: &mut Golden) {
    use ryukei::blend::{BlendKind, Chamfer, EdgeBlend, blend};
    use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
    use ryukei::name::{Journal, Name};
    use ryukei::topo::Body;
    let mut s = golden.section("fillet_ends");
    let key = OpKey(0x3243);
    let record =
        |s: &mut ryukei_testkit::Section, r: Result<(Body, Journal), ryukei::Error>| match r {
            Ok((r, journal)) => {
                s.str(&r.dump());
                s.u64(journal.events().len() as u64);
                hash_mesh(s, &tessellate(&r, &MeshParams::new(2e-4, 0.5)).unwrap());
            }
            Err(e) => s.str(&format!("{e:?}")),
        };
    // A 40 × 30 × 10 mm prism with R5 corners, notched from below past
    // x = 6 mm: the notch's bottom edge ends on each wall just past its
    // straight run's tangent vertex.
    let mm = 1e-3;
    let p = Point2::new;
    let line = |k: u128, a: Point2, b: Point2| Segment {
        key: SegmentKey(k),
        curve: Curve2::Line2(Line2::through(a, b).unwrap()),
        t0: 0.0,
        t1: a.distance(b),
    };
    let big = 5.0 * mm;
    let arc = |k: u128, x: f64, y: f64, t0: f64| Segment {
        key: SegmentKey(k),
        curve: Curve2::Circle2(
            Circle2::new(
                Frame2::new(p(x, y), Vector2::new(1.0, 0.0), true).unwrap(),
                big,
            )
            .unwrap(),
        ),
        t0,
        t1: t0 + core::f64::consts::FRAC_PI_2,
    };
    let (w, l) = (40.0 * mm, 30.0 * mm);
    let (a, b) = (w - big, l - big);
    let half = core::f64::consts::FRAC_PI_2;
    let z = Vector3::new(0.0, 0.0, 1.0);
    let base = ValidProfile::new(Profile {
        frame: Frame::new(Point3::ORIGIN, z, Vector3::new(1.0, 0.0, 0.0)).unwrap(),
        loops: vec![Loop {
            key: LoopKey(1),
            segments: vec![
                line(11, p(big, 0.0), p(a, 0.0)),
                arc(12, a, big, -half),
                line(13, p(w, big), p(w, b)),
                arc(14, a, b, 0.0),
                line(15, p(a, l), p(big, l)),
                arc(16, big, b, half),
                line(17, p(0.0, b), p(0.0, big)),
                arc(18, big, big, 2.0 * half),
            ],
        }],
    })
    .unwrap();
    let rounded = extrude(key, &base, z, 0.0, 10.0 * mm).unwrap().0;
    let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
    // The notch's key picks the rail face: 3 the underside, 7 the notch's
    // side (railed on the underside again, its other face, #1786).
    for (k, kind) in [
        (3, BlendKind::Fillet { radius: 2.0 * mm }),
        (7, BlendKind::Fillet { radius: 2.0 * mm }),
        (3, BlendKind::Chamfer(Chamfer::Equal { distance: 2.0 * mm })),
    ] {
        let notch = primitive::block(OpKey(k), 35.0 * mm, 32.0 * mm, 7.0 * mm, &Rigid::IDENTITY)
            .unwrap()
            .0;
        let tool = Tool {
            key: ToolKey(1),
            body: &notch,
            place: Rigid::translation(Vector3::new(6.0 * mm, -mm, -mm)),
        };
        let notched = boolean(OpKey(5), BooleanOp::Subtract, &rounded, &[tool])
            .unwrap()
            .0;
        let edge: Vec<Name> = notched
            .edges()
            .filter(|&e| {
                let x = notched.edge(e).unwrap();
                let [p, q] = [x.start, x.end].map(|v| notched.vertex(v).unwrap().point);
                near(p.x, 6.0 * mm) && near(q.x, 6.0 * mm) && near(p.z, 0.0) && near(q.z, 0.0)
            })
            .map(|e| notched.edge(e).unwrap().name)
            .collect();
        let blends: Vec<EdgeBlend> = edge.iter().map(|&edge| EdgeBlend { edge, kind }).collect();
        record(&mut s, blend(key, &notched, &blends));
    }
}

fn fillet_trims_section(golden: &mut Golden) {
    use ryukei::blend::{BlendKind, EdgeBlend, blend};
    use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
    use ryukei::name::{Journal, Name};
    use ryukei::topo::Body;
    let mut s = golden.section("fillet_trims");
    let key = OpKey(0x3244);
    let record =
        |s: &mut ryukei_testkit::Section, r: Result<(Body, Journal), ryukei::Error>| match r {
            Ok((r, journal)) => {
                s.str(&r.dump());
                s.u64(journal.events().len() as u64);
                hash_mesh(s, &tessellate(&r, &MeshParams::new(2e-4, 0.5)).unwrap());
            }
            Err(e) => s.str(&format!("{e:?}")),
        };
    // #1816's gusset: a 60 × 40 × 5 mm plate, a 5 mm upright along its
    // left edge, and a 6 mm triangle between them with legs 40 and 35 mm;
    // its six concave edges as one closed loop, the tips at 2 and 0.5 mm.
    let mm = 1e-3;
    let p = Point2::new;
    let line = |k: u128, a: Point2, b: Point2| Segment {
        key: SegmentKey(k),
        curve: Curve2::Line2(Line2::through(a, b).unwrap()),
        t0: 0.0,
        t1: a.distance(b),
    };
    let rib = ValidProfile::new(Profile {
        frame: Frame::new(
            Point3::new(0.0, 17.0 * mm, 0.0),
            Vector3::new(0.0, -1.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        loops: vec![Loop {
            key: LoopKey(1),
            segments: vec![
                line(11, p(5.0 * mm, 5.0 * mm), p(45.0 * mm, 5.0 * mm)),
                line(12, p(45.0 * mm, 5.0 * mm), p(5.0 * mm, 40.0 * mm)),
                line(13, p(5.0 * mm, 40.0 * mm), p(5.0 * mm, 5.0 * mm)),
            ],
        }],
    })
    .unwrap();
    let rib = extrude(OpKey(5), &rib, Vector3::new(0.0, 1.0, 0.0), 0.0, 6.0 * mm)
        .unwrap()
        .0;
    let block = |k: u128, x: f64, y: f64, z: f64| {
        primitive::block(OpKey(k), x * mm, y * mm, z * mm, &Rigid::IDENTITY)
            .unwrap()
            .0
    };
    let (plate, upright) = (block(1, 60.0, 40.0, 5.0), block(2, 5.0, 40.0, 55.0));
    let tools = [
        Tool {
            key: ToolKey(1),
            body: &upright,
            place: Rigid::translation(Vector3::new(0.0, 0.0, 5.0 * mm)),
        },
        Tool {
            key: ToolKey(2),
            body: &rib,
            place: Rigid::IDENTITY,
        },
    ];
    let gusset = boolean(OpKey(6), BooleanOp::Unite, &plate, &tools)
        .unwrap()
        .0;
    // The concave edges on the gusset's sides: every line edge with both
    // ends on them, off the plate's and the upright's outer edges.
    let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
    let side = |y: f64| (17.0 * mm - 1e-9..=23.0 * mm + 1e-9).contains(&y);
    let (mut longs, mut tips): (Vec<Name>, Vec<Name>) = (Vec::new(), Vec::new());
    for e in gusset.edges() {
        let x = gusset.edge(e).unwrap();
        let [a, b] = [x.start, x.end].map(|v| gusset.vertex(v).unwrap().point);
        if !(side(a.y) && side(b.y)) {
            continue;
        }
        let on_plate = near(a.z, 5.0 * mm) && near(b.z, 5.0 * mm);
        let on_upright = near(a.x, 5.0 * mm) && near(b.x, 5.0 * mm);
        if (on_plate || on_upright) && near(a.y, b.y) && a.distance(b) > mm {
            longs.push(x.name);
        } else if (on_plate && near(a.x, 45.0 * mm) && near(b.x, 45.0 * mm))
            || (on_upright && near(a.z, 40.0 * mm) && near(b.z, 40.0 * mm))
        {
            tips.push(x.name);
        }
    }
    assert_eq!((longs.len(), tips.len()), (4, 2));
    let fillet = |edge: Name, radius: f64| EdgeBlend {
        edge,
        kind: BlendKind::Fillet { radius },
    };
    for tip in [2.0 * mm, 0.5 * mm] {
        let blends: Vec<EdgeBlend> = longs
            .iter()
            .map(|&e| fillet(e, 2.0 * mm))
            .chain(tips.iter().map(|&e| fillet(e, tip)))
            .collect();
        record(&mut s, blend(key, &gusset, &blends));
    }
}

/// ryukei 34.A's fillet pipes past half their curvature (#1835): an
/// elliptic prism's top rim (semi-axes 2 and 1, least curvature radius
/// 0.5) filleted at 0.4, a pipe banded between its feet, and at 0.2, a
/// whole turn, at the origin and placed off it, turned about z. Both
/// build; the body, its journal's length and its mesh.
fn fillet_pipe_bands_section(golden: &mut Golden) {
    use ryukei::blend::{BlendKind, EdgeBlend, blend};
    let mut s = golden.section("fillet_pipe_bands");
    let z = Vector3::new(0.0, 0.0, 1.0).normalize().unwrap();
    let off =
        Rigid::translation(Vector3::new(1.25, -0.325, 0.5)).then_after(&Rigid::rotation(z, 2.5));
    let key = OpKey(0x3441);
    for place in [Rigid::IDENTITY, off] {
        let b = ryukei_testkit::blend_bytes::elliptic_prism(2.0, 1.0, 1.0, &place).unwrap();
        let back = place.inverse();
        let rim = b
            .edges()
            .find(|&e| {
                let x = b.edge(e).unwrap();
                let up = back.apply_point(b.vertex(x.start).unwrap().point);
                matches!(b.curve(x.curve), Some(Curve::Ellipse(_))) && up.z > 0.5
            })
            .unwrap();
        for radius in [0.4, 0.2] {
            let blends = [EdgeBlend {
                edge: b.edge(rim).unwrap().name,
                kind: BlendKind::Fillet { radius },
            }];
            let (r, journal) = blend(key, &b, &blends).expect("both sizes build");
            s.str(&r.dump());
            s.u64(journal.events().len() as u64);
            hash_mesh(
                &mut s,
                &tessellate(&r, &MeshParams::new(2e-2, 0.5)).unwrap(),
            );
        }
    }
}

fn corners_section(golden: &mut Golden) {
    use FaceRole::*;
    use ryukei::blend::{BlendKind, Chamfer, EdgeBlend, blend};
    use ryukei::name::{FaceRole, Name, Role};
    let mut s = golden.section("corners");
    let axis = Vector3::new(1.0, -2.0, 0.5).normalize().unwrap();
    let far = Rigid::translation(Vector3::new(12.5, -3.25, 100.0))
        .then_after(&Rigid::rotation(axis, 2.5));
    let key = OpKey(0x636f_726e);
    let face = |r: FaceRole| Name::derive(key, Role::Face(r), &[]);
    let edge = |a: FaceRole, b: FaceRole| {
        let mut f = [face(a), face(b)];
        f.sort();
        Name::derive(key, Role::Edge, &f)
    };
    let fillet = |e: Name, radius: f64| EdgeBlend {
        edge: e,
        kind: BlendKind::Fillet { radius },
    };
    let chamfer = |e: Name, distance: f64| EdgeBlend {
        edge: e,
        kind: BlendKind::Chamfer(Chamfer::Equal { distance }),
    };
    let [e1, e2, e3] = [edge(PlusX, PlusZ), edge(PlusY, PlusZ), edge(PlusX, PlusY)];
    let all: Vec<Name> = [
        (PlusX, PlusY),
        (PlusX, MinusY),
        (MinusX, PlusY),
        (MinusX, MinusY),
        (PlusX, PlusZ),
        (PlusX, MinusZ),
        (MinusX, PlusZ),
        (MinusX, MinusZ),
        (PlusY, PlusZ),
        (PlusY, MinusZ),
        (MinusY, PlusZ),
        (MinusY, MinusZ),
    ]
    .iter()
    .map(|&(a, b)| edge(a, b))
    .collect();
    let cases: Vec<Vec<EdgeBlend>> = vec![
        // A ball corner, every edge, trims, a mitre, a roll.
        vec![fillet(e1, 0.2), fillet(e2, 0.2), fillet(e3, 0.2)],
        all.iter().map(|&e| fillet(e, 0.25)).collect(),
        vec![fillet(e2, 0.2), fillet(e3, 0.2)],
        vec![fillet(e2, 0.15), chamfer(e3, 0.3)],
        vec![chamfer(e1, 0.2), chamfer(e2, 0.2), chamfer(e3, 0.2)],
        vec![fillet(e1, 0.3), fillet(e2, 0.1), fillet(e3, 0.1)],
    ];
    for place in [Rigid::IDENTITY, far] {
        let b = primitive::block(key, 1.0, 2.0, 3.0, &place).unwrap().0;
        for blends in &cases {
            match blend(key, &b, blends) {
                Ok((r, journal)) => {
                    s.str(&r.dump());
                    s.u64(journal.events().len() as u64);
                    hash_mesh(
                        &mut s,
                        &tessellate(&r, &MeshParams::new(2e-2, 0.5)).unwrap(),
                    );
                }
                Err(e) => s.str(&format!("{e:?}")),
            }
        }
    }
}

fn blend_booleans_section(golden: &mut Golden) {
    use ryukei::blend::{BlendKind, EdgeBlend, blend};
    use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
    use ryukei::check::check_intersections;
    use ryukei::geom::Pipe;
    use ryukei::intersect::beside;
    use std::sync::Arc;
    let mut s = golden.section("blend_booleans");
    let axis = Vector3::new(1.0, -2.0, 0.5).normalize().unwrap();
    let far = Rigid::translation(Vector3::new(12.5, -3.25, 100.0))
        .then_after(&Rigid::rotation(axis, 2.5));
    let key = OpKey(0x626f_6f6c);
    // A cylinder's rounded rim halved by a block and drilled by a rod.
    for place in [Rigid::IDENTITY, far] {
        let c = primitive::cylinder(key, 1.0, 1.0, &place).unwrap().0;
        let rim = c.edges().next().unwrap();
        let blends = [EdgeBlend {
            edge: c.edge(rim).unwrap().name,
            kind: BlendKind::Fillet { radius: 0.2 },
        }];
        let (r, _) = blend(key, &c, &blends).unwrap();
        let half = Rigid::translation(Vector3::new(0.0, -1.5, -1.0)).then_after(&place);
        let block = primitive::block(OpKey(2), 3.0, 3.0, 3.0, &half).unwrap().0;
        let down = Rigid::translation(Vector3::new(0.9, 0.0, -1.0)).then_after(&place);
        let rod = primitive::cylinder(OpKey(3), 0.05, 3.0, &down).unwrap().0;
        for tool in [&block, &rod] {
            let t = Tool {
                key: ToolKey(1),
                body: tool,
                place: Rigid::IDENTITY,
            };
            match boolean(key, BooleanOp::Subtract, &r, &[t]) {
                Ok((b, journal)) => {
                    s.str(&b.dump());
                    s.u64(journal.events().len() as u64);
                    s.u64(check_intersections(&b).len() as u64);
                    hash_mesh(
                        &mut s,
                        &tessellate(&b, &MeshParams::new(2e-2, 0.5)).unwrap(),
                    );
                }
                Err(e) => s.str(&format!("{e:?}")),
            }
        }
    }
    // An ellipse rolling round a cylinder: its NURBS form, and its side
    // of the cylinder and of a plane across it.
    let (sn, cs) = (0.5, 0.75f64.sqrt());
    let tilted = Frame::new(
        Point3::new(0.0, 0.0, 1.0),
        Vector3::new(0.0, -sn, cs),
        Vector3::new(0.0, cs, sn),
    )
    .unwrap();
    let ellipse = Curve::Ellipse(Ellipse::new(tilted, 3.25 / cs, 3.25).unwrap());
    let anchor = Surface::Cylinder(Cylinder::new(Frame::WORLD, 3.0).unwrap());
    let pipe = Pipe::new(ellipse, 0.25, anchor.clone()).unwrap();
    let (n, _, bound) = pipe.to_nurbs_within([0.5, 2.5], 1e-6).unwrap();
    s.f64(bound);
    for p in n.control_points() {
        for c in p.to_vector().to_array() {
            s.f64(c);
        }
    }
    let surface = Surface::Pipe(Arc::new(pipe));
    let rail = Curve2::Line2(Line2::new(Point2::new(0.0, 0.0), Vector2::new(1.0, 0.0)).unwrap());
    let across = Surface::Plane(Plane::new(
        Frame::new(
            Point3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
        )
        .unwrap(),
    ));
    for other in [&anchor, &across] {
        let cell = [[0.5, 2.5], [-0.5, 0.5]];
        s.str(&format!(
            "{:?}",
            beside(&surface, other, cell, &[(&rail, [0.0, 3.0])], 1e-3)
        ));
    }
}

/// Bodies written as a file must describe them and healed again: the
/// seamed shapes and the bodies healed from them, for the primitives and
/// for seeded sweeps, booleans and blends.
fn heal_section(golden: &mut Golden) {
    use ryukei::blend::blend;
    use ryukei::boolean::boolean;
    use ryukei::heal::{HealOptions, heal, seamed};
    use ryukei_testkit::blend_bytes::blend_case;
    use ryukei_testkit::boolean_bytes::boolean_case;
    use ryukei_testkit::sweep_bytes::sweep;
    let mut s = golden.section("heal");
    let t = Rigid::rotation(Vector3::new(1.0, 2.0, 0.5).normalize().unwrap(), 0.7);
    let k = OpKey(1);
    let mut bodies = vec![
        primitive::block(k, 1.0, 2.0, 3.0, &t).unwrap().0,
        primitive::cylinder(k, 1.0, 2.0, &t).unwrap().0,
        primitive::cone(k, 1.0, 2.0, &t).unwrap().0,
        primitive::sphere(k, 1.0, &t).unwrap().0,
        primitive::torus(k, 2.0, 0.5, &t).unwrap().0,
    ];
    let bytes = |seed: u64| {
        let mut g = Lcg::new(seed);
        (0..96)
            .map(|_| (g.next_u64() >> 56) as u8)
            .collect::<Vec<u8>>()
    };
    for seed in 0..12 {
        if let Some((b, _)) = sweep(&bytes(seed)) {
            bodies.push(b);
        }
        if let Some(case) = boolean_case(&bytes(seed))
            && let Ok((b, _)) = boolean(OpKey(9), case.op, &case.target, &case.tools())
        {
            bodies.push(b);
        }
        if let Some(case) = blend_case(&bytes(seed))
            && let Ok((b, _)) = blend(OpKey(9), &case.body, &case.blends)
        {
            bodies.push(b);
        }
    }
    for b in &bodies {
        let shape = seamed(b, 1e-7).unwrap();
        s.str(&format!("{shape:?}"));
        let (h, journal, report) = heal(OpKey(3), &shape, &HealOptions::default()).unwrap();
        s.str(&h.dump());
        s.str(&format!("{journal:?} {report:?}"));
    }
}

/// References (design 364, plan 21.A): the bodies the `heal` section
/// heals, written as a file must describe them and built as references,
/// with their reports and meshes; and a block with a copy of one face,
/// laid out face by face.
fn reference_section(golden: &mut Golden) {
    use ryukei::heal::{ReferenceOptions, reference, seamed};
    use ryukei::mesh::{MeshParams, tessellate};
    let mut s = golden.section("reference");
    let t = Rigid::rotation(Vector3::new(1.0, 2.0, 0.5).normalize().unwrap(), 0.7);
    let k = OpKey(1);
    let mut bodies = vec![
        primitive::block(k, 1.0, 2.0, 3.0, &t).unwrap().0,
        primitive::cylinder(k, 1.0, 2.0, &t).unwrap().0,
        primitive::cone(k, 1.0, 2.0, &t).unwrap().0,
        primitive::sphere(k, 1.0, &t).unwrap().0,
        primitive::torus(k, 2.0, 0.5, &t).unwrap().0,
    ];
    {
        use ryukei::blend::blend;
        use ryukei::boolean::boolean;
        use ryukei_testkit::blend_bytes::blend_case;
        use ryukei_testkit::boolean_bytes::boolean_case;
        use ryukei_testkit::sweep_bytes::sweep;
        let bytes = |seed: u64| {
            let mut g = Lcg::new(seed);
            (0..96)
                .map(|_| (g.next_u64() >> 56) as u8)
                .collect::<Vec<u8>>()
        };
        for seed in 0..12 {
            if let Some((b, _)) = sweep(&bytes(seed)) {
                bodies.push(b);
            }
            if let Some(case) = boolean_case(&bytes(seed))
                && let Ok((b, _)) = boolean(OpKey(9), case.op, &case.target, &case.tools())
            {
                bodies.push(b);
            }
            if let Some(case) = blend_case(&bytes(seed))
                && let Ok((b, _)) = blend(OpKey(9), &case.body, &case.blends)
            {
                bodies.push(b);
            }
        }
    }
    // A boolean that leaves nothing has no face to lay out: a reference
    // refuses it.
    let mut shapes: Vec<_> = bodies
        .iter()
        .filter(|b| b.faces().next().is_some())
        .map(|b| seamed(b, 1e-7).unwrap())
        .collect();
    // The block with a copy of its first face: every edge of it used
    // three times.
    let mut copied = shapes[0].clone();
    let face = copied.faces[0].clone();
    copied.faces.push(face);
    let last = copied.faces.len() - 1;
    copied.shells[0].faces.push(last);
    shapes.push(copied);
    for shape in &shapes {
        let (r, report) = reference(OpKey(3), shape, &ReferenceOptions::default()).unwrap();
        s.str(&r.dump());
        s.str(&format!("{report:?}"));
        let m = tessellate(&r, &MeshParams::new(1e-2, 0.5)).unwrap();
        s.u64(m.triangles.len() as u64);
        s.u64(m.faults.len() as u64);
    }
}

/// Strips (#598): the crossing sliver, a Coilcraft coil's wire end, as a
/// reference meshed at two chords narrower and wider than it.
fn strips_section(golden: &mut Golden) {
    use ryukei::heal::{ReferenceOptions, reference};
    use ryukei::mesh::{MeshParams, tessellate};
    let mut s = golden.section("strips");
    let r = 0.445e-3;
    for a in [r + 8e-8, r + 3e-7] {
        let (body, _) = reference(
            OpKey(3),
            &ryukei_testkit::mesh::crossing_sliver(r, a),
            &ReferenceOptions::default(),
        )
        .unwrap();
        s.str(&body.dump());
        for chord in [2e-6, 5e-7] {
            let m =
                tessellate(&body, &MeshParams::new(chord, core::f64::consts::PI / 12.0)).unwrap();
            hash_mesh(&mut s, &m);
            s.u64(m.faults.len() as u64);
        }
    }
}

/// Mirror images: the primitives and seeded sweeps, booleans and blends
/// reflected in an oblique plane, with their meshes.
fn mirror_section(golden: &mut Golden) {
    use ryukei::blend::blend;
    use ryukei::boolean::boolean;
    use ryukei_testkit::blend_bytes::blend_case;
    use ryukei_testkit::boolean_bytes::boolean_case;
    use ryukei_testkit::sweep_bytes::sweep;
    let mut s = golden.section("mirror");
    let t = Rigid::rotation(Vector3::new(1.0, 2.0, 0.5).normalize().unwrap(), 0.7);
    let k = OpKey(1);
    let mut bodies = vec![
        primitive::block(k, 1.0, 2.0, 3.0, &t).unwrap().0,
        primitive::cylinder(k, 1.0, 2.0, &t).unwrap().0,
        primitive::cone(k, 1.0, 2.0, &t).unwrap().0,
        primitive::sphere(k, 1.0, &t).unwrap().0,
        primitive::torus(k, 2.0, 0.5, &t).unwrap().0,
    ];
    let bytes = |seed: u64| {
        let mut g = Lcg::new(seed);
        (0..96)
            .map(|_| (g.next_u64() >> 56) as u8)
            .collect::<Vec<u8>>()
    };
    for seed in 0..12 {
        if let Some((b, _)) = sweep(&bytes(seed)) {
            bodies.push(b);
        }
        if let Some(case) = boolean_case(&bytes(seed))
            && let Ok((b, _)) = boolean(OpKey(9), case.op, &case.target, &case.tools())
        {
            bodies.push(b);
        }
        if let Some(case) = blend_case(&bytes(seed))
            && let Ok((b, _)) = blend(OpKey(9), &case.body, &case.blends)
        {
            bodies.push(b);
        }
    }
    let plane = Plane::new(
        Frame::new(
            Point3::new(0.3, -0.2, 0.1),
            Vector3::new(1.0, 0.4, -0.7),
            Vector3::new(0.0, 1.0, 0.0),
        )
        .unwrap(),
    );
    for b in &bodies {
        match b.mirrored(&plane) {
            Ok(m) => {
                s.str(&m.dump());
                if m.counts().faces > 0 {
                    hash_mesh(
                        &mut s,
                        &tessellate(&m, &MeshParams::new(2e-2, 0.5)).unwrap(),
                    );
                }
            }
            Err(e) => s.str(&format!("{e:?}")),
        }
    }
}

/// The body codec: the encodings of the primitives and of seeded sweeps,
/// booleans and blends, of the journals that made them, and of the
/// primitives' meshes.
fn codec_section(golden: &mut Golden) {
    use ryukei::blend::blend;
    use ryukei::boolean::boolean;
    use ryukei::codec::{encode_body, encode_journal, encode_mesh};
    use ryukei_testkit::blend_bytes::blend_case;
    use ryukei_testkit::boolean_bytes::boolean_case;
    use ryukei_testkit::sweep_bytes::sweep;
    let mut s = golden.section("codec");
    let t = Rigid::rotation(Vector3::new(1.0, 2.0, 0.5).normalize().unwrap(), 0.7);
    let k = OpKey(1);
    let mut made = vec![
        primitive::block(k, 1.0, 2.0, 3.0, &t).unwrap(),
        primitive::cylinder(k, 1.0, 2.0, &t).unwrap(),
        primitive::cone(k, 1.0, 2.0, &t).unwrap(),
        primitive::sphere(k, 1.0, &t).unwrap(),
        primitive::torus(k, 2.0, 0.5, &t).unwrap(),
    ];
    let bytes = |seed: u64| {
        let mut g = Lcg::new(seed);
        (0..96)
            .map(|_| (g.next_u64() >> 56) as u8)
            .collect::<Vec<u8>>()
    };
    for seed in 0..12 {
        if let Some((b, _)) = sweep(&bytes(seed)) {
            made.push((b, ryukei::name::Journal::new()));
        }
        if let Some(case) = boolean_case(&bytes(seed))
            && let Ok(r) = boolean(OpKey(9), case.op, &case.target, &case.tools())
        {
            made.push(r);
        }
        if let Some(case) = blend_case(&bytes(seed))
            && let Ok(r) = blend(OpKey(9), &case.body, &case.blends)
        {
            made.push(r);
        }
    }
    for (b, j) in &made {
        s.bytes(&encode_body(b));
        s.bytes(&encode_journal(j));
    }
    for (b, _) in &made[..5] {
        let m = tessellate(b, &MeshParams::new(2e-2, 0.5)).unwrap();
        s.bytes(&encode_mesh(&m));
    }
}

/// A loop of keyed lines through `pts` (`x, y` pairs) and a circle.
fn keyed_loops(pts: &[(f64, f64)], circle: Option<(f64, f64, f64)>) -> Vec<Loop> {
    let n = pts.len();
    let mut out = vec![Loop {
        key: LoopKey(1),
        segments: (0..n)
            .map(|i| {
                let (p, q) = (pts[i], pts[(i + 1) % n]);
                let (p, q) = (Point2::new(p.0, p.1), Point2::new(q.0, q.1));
                Segment {
                    key: SegmentKey(10 + i as u128),
                    curve: Curve2::Line2(Line2::through(p, q).unwrap()),
                    t0: 0.0,
                    t1: p.distance(q),
                }
            })
            .collect(),
    }];
    if let Some((x, y, r)) = circle {
        let f = Frame2::new(Point2::new(x, y), Vector2::new(1.0, 0.0), true).unwrap();
        out.push(Loop {
            key: LoopKey(2),
            segments: vec![Segment {
                key: SegmentKey(50),
                curve: Curve2::Circle2(Circle2::new(f, r).unwrap()),
                t0: 0.0,
                t1: core::f64::consts::TAU,
            }],
        });
    }
    out
}

fn square_pts(h: f64) -> Vec<(f64, f64)> {
    vec![(-h, -h), (h, -h), (h, h), (-h, h)]
}

/// Hashes a body, the names its journal creates and its mesh.
fn hash_body(
    s: &mut ryukei_testkit::Section<'_>,
    body: &ryukei::topo::Body,
    journal: &ryukei::name::Journal,
) {
    s.str(&body.dump());
    for e in journal.events() {
        if let Event::Created(n) = e {
            s.u64(n.to_u128() as u64);
            s.u64((n.to_u128() >> 64) as u64);
        }
    }
    hash_mesh(s, &tessellate(body, &MeshParams::new(2e-2, 0.5)).unwrap());
}

/// Sweeps along paths: the sweep surface's points, derivatives, frames
/// and NURBS forms, and bodies along open and closed paths of lines,
/// arcs and splines.
fn sweeps_along_section(golden: &mut Golden) {
    use ryukei::geom::{FrameLaw, KnotVector, NurbsCurve, Sweep, UnitVector3};
    use ryukei::sweep::{AlongOptions, Path, PathSegment, along};
    use std::sync::Arc;
    let mut s = golden.section("sweeps_along");
    let key = OpKey(0x616c_6f6e);
    let k = KnotVector::clamped(3, &[0.0, 1.0, 2.0], &[4, 1, 4]).unwrap();
    let wavy = Curve::Nurbs(Arc::new(
        NurbsCurve::new(
            k,
            vec![
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(1.0, 0.0, 0.0),
                Point3::new(2.0, 1.0, 0.5),
                Point3::new(3.0, 0.5, 1.5),
                Point3::new(4.0, 0.0, 2.0),
            ],
            None,
        )
        .unwrap(),
    ));
    let across = Frame::new(
        Point3::ORIGIN,
        Vector3::new(1.0, 0.0, 0.0),
        Vector3::new(0.0, 1.0, 0.0),
    )
    .unwrap();
    let z = UnitVector3::exact(Vector3::new(0.0, 0.0, 1.0)).unwrap();
    // The surface alone, by each law.
    for law in [FrameLaw::Minimal, FrameLaw::Binormal(z)] {
        let arc = Curve::Circle(Circle::new(across, 0.2).unwrap());
        let w = Sweep::new(
            (arc, [0.3, 2.5]),
            (wavy.clone(), [0.0, 2.0]),
            across,
            law,
            0.7,
            1.5,
        )
        .unwrap();
        for i in 0..=6 {
            for j in 0..=8 {
                let (u, t) = (0.3 + 2.2 * f64::from(i) / 6.0, 2.0 * f64::from(j) / 8.0);
                let e = Surface::Sweep(Arc::new(w.clone())).eval(u, t);
                for v in [e.point.to_vector(), e.du, e.dv, e.duu, e.duv, e.dvv] {
                    s.f64(v.x);
                    s.f64(v.y);
                    s.f64(v.z);
                }
            }
        }
        let foot = Surface::Sweep(Arc::new(w.clone())).project(Point3::new(1.5, 0.7, 0.9));
        s.f64(foot.param.0);
        s.f64(foot.param.1);
        let (n, _, bound) = w.to_nurbs_within([0.0, 2.0], 1e-6).unwrap();
        s.f64(bound);
        for p in n.control_points() {
            s.f64(p.x);
            s.f64(p.y);
            s.f64(p.z);
        }
    }
    // Bodies: a bar round a bend of lines and an arc; a twisted, growing
    // tube along the spline, and one upright; a tube round a closed
    // rounded rectangle.
    let line = |from: Point3, dir: Vector3| Curve::Line(Line::new(from, dir).unwrap());
    let part = |key: u128, curve: Curve, range: [f64; 2]| PathSegment {
        key: SegmentKey(key),
        curve,
        range,
    };
    let quarter = |key: u128, c: (f64, f64), r: f64, a: f64| {
        let f = Frame::new(
            Point3::new(c.0, c.1, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap();
        part(
            key,
            Curve::Circle(Circle::new(f, r).unwrap()),
            [a, a + core::f64::consts::FRAC_PI_2],
        )
    };
    let x = Vector3::new(1.0, 0.0, 0.0);
    let y = Vector3::new(0.0, 1.0, 0.0);
    let bend = Path {
        segments: vec![
            part(1, line(Point3::ORIGIN, x), [0.0, 2.0]),
            quarter(2, (2.0, 1.0), 1.0, -core::f64::consts::FRAC_PI_2),
            part(3, line(Point3::new(3.0, 1.0, 0.0), y), [0.0, 2.0]),
        ],
    };
    let rectangle = Path {
        segments: vec![
            part(1, line(Point3::ORIGIN, x), [0.0, 2.0]),
            quarter(2, (2.0, 0.5), 0.5, -core::f64::consts::FRAC_PI_2),
            part(3, line(Point3::new(2.5, 0.5, 0.0), y), [0.0, 3.0]),
            quarter(4, (2.0, 3.5), 0.5, 0.0),
            part(5, line(Point3::new(2.0, 4.0, 0.0), -x), [0.0, 2.0]),
            quarter(6, (0.0, 3.5), 0.5, core::f64::consts::FRAC_PI_2),
            part(7, line(Point3::new(-0.5, 3.5, 0.0), -y), [0.0, 3.0]),
            quarter(8, (0.0, 0.5), 0.5, core::f64::consts::PI),
        ],
    };
    let spline = Path {
        segments: vec![part(1, wavy, [0.0, 2.0])],
    };
    let profile = |loops: Vec<Loop>| {
        ValidProfile::new(Profile {
            frame: across,
            loops,
        })
        .unwrap()
    };
    let bar = profile(keyed_loops(&square_pts(0.2), None));
    let tube = profile(vec![keyed_loops(&[], Some((0.0, 0.0, 0.12))).remove(1)]);
    let plain = AlongOptions::default();
    let twisted = AlongOptions {
        twist: 0.5,
        scale: 1.3,
        ..plain
    };
    let upright = AlongOptions {
        law: FrameLaw::Binormal(z),
        ..plain
    };
    for (p, path, opts) in [
        (&bar, &bend, plain),
        (&tube, &spline, twisted),
        (&tube, &spline, upright),
        (&tube, &rectangle, plain),
    ] {
        let (body, journal) = along(key, p, path, &opts).unwrap();
        hash_body(&mut s, &body, &journal);
    }
}

/// Lofts: a frustum, a frustum with a hole and end tangents, and a ring.
fn lofts_section(golden: &mut Golden) {
    use ryukei::geom::UnitVector3;
    use ryukei::sweep::{LoftOptions, Tangent, loft};
    let mut s = golden.section("lofts");
    let key = OpKey(0x6c6f_6674);
    let at = |frame: Frame, loops: Vec<Loop>| ValidProfile::new(Profile { frame, loops }).unwrap();
    let level = |h: f64| {
        Frame::new(
            Point3::new(0.0, 0.0, h),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap()
    };
    let z = UnitVector3::exact(Vector3::new(0.0, 0.0, 1.0)).unwrap();
    let frustum = [
        at(level(0.0), keyed_loops(&square_pts(1.0), None)),
        at(level(1.0), keyed_loops(&square_pts(0.5), None)),
    ];
    let holed = [
        at(
            level(0.0),
            keyed_loops(&square_pts(1.0), Some((0.0, 0.0, 0.3))),
        ),
        at(
            level(0.6),
            keyed_loops(&square_pts(0.8), Some((0.1, 0.0, 0.25))),
        ),
        at(
            level(1.5),
            keyed_loops(&square_pts(0.6), Some((0.0, 0.0, 0.2))),
        ),
    ];
    let ring: Vec<ValidProfile> = (0..4)
        .map(|k| {
            let (sa, ca) = math::sin_cos(core::f64::consts::TAU * f64::from(k) / 4.0);
            let f = Frame::new(
                Point3::new(3.0 * ca, 3.0 * sa, 0.0),
                Vector3::new(-sa, ca, 0.0),
                Vector3::new(ca, sa, 0.0),
            )
            .unwrap();
            at(f, keyed_loops(&square_pts(0.5), None))
        })
        .collect();
    let tangent = Some(Tangent {
        direction: z,
        weight: 1.0,
    });
    let ends = LoftOptions {
        closed: false,
        start: tangent,
        end: tangent,
    };
    let closed = LoftOptions {
        closed: true,
        ..LoftOptions::default()
    };
    for (sections, opts) in [
        (&frustum[..], LoftOptions::default()),
        (&holed[..], ends),
        (&ring[..], closed),
    ] {
        let (body, journal) = loft(key, sections, &opts).unwrap();
        hash_body(&mut s, &body, &journal);
    }
}

/// Booleans and healing on every surface: spline forms of primitives
/// drilled, halved through poles, cut along knot lines and flush with
/// each other; lofts drilled, standing on a block and closed round on
/// themselves; a spline rim tightened.
fn general_booleans_section(golden: &mut Golden) {
    use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
    use ryukei::heal::{HealOptions, heal, seamed};
    use ryukei::sweep::{LoftOptions, loft};
    let mut s = golden.section("general_booleans");
    let spline = |mut b: ryukei::topo::Body| {
        nurbs::convert_body(&mut b).unwrap();
        b
    };
    let at = |x: f64, y: f64, z: f64| Rigid::translation(Vector3::new(x, y, z));
    let run = |op, target: &ryukei::topo::Body, tool: &ryukei::topo::Body, place: Rigid| {
        let tools = [Tool {
            key: ToolKey(1),
            body: tool,
            place,
        }];
        boolean(OpKey(0x6765_6e62), op, target, &tools).unwrap()
    };
    let square = |h: f64, first: u128, side: f64, turn: f64| {
        let (sn, cs) = math::sin_cos(turn);
        let d = side / 2.0;
        let pts = [(-d, -d), (d, -d), (d, d), (-d, d)];
        let segments = (0..4)
            .map(|i| {
                let (p, q) = (pts[i], pts[(i + 1) % 4]);
                let (p, q) = (Point2::new(p.0, p.1), Point2::new(q.0, q.1));
                Segment {
                    key: SegmentKey(first + i as u128),
                    curve: Curve2::Line2(Line2::through(p, q).unwrap()),
                    t0: 0.0,
                    t1: p.distance(q),
                }
            })
            .collect();
        ValidProfile::new(Profile {
            frame: Frame::new(
                Point3::new(0.0, 0.0, h),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(cs, sn, 0.0),
            )
            .unwrap(),
            loops: vec![Loop {
                key: LoopKey(1),
                segments,
            }],
        })
        .unwrap()
    };
    let plate = primitive::block(OpKey(1), 4.0, 4.0, 1.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let rod = primitive::cylinder(OpKey(2), 0.5, 3.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let ball = spline(
        primitive::sphere(OpKey(3), 1.0, &Rigid::IDENTITY)
            .unwrap()
            .0,
    );
    let block = primitive::block(OpKey(7), 2.0, 3.0, 3.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let (frustum, _) = loft(
        OpKey(5),
        &[square(0.0, 10, 1.0, 0.0), square(1.0, 20, 0.5, 0.3)],
        &LoftOptions::default(),
    )
    .unwrap();
    let base = primitive::block(OpKey(8), 2.0, 2.0, 1.0, &at(-1.0, -1.0, -1.0))
        .unwrap()
        .0;
    let unit = |k| {
        primitive::block(OpKey(k), 1.0, 1.0, 1.0, &Rigid::IDENTITY)
            .unwrap()
            .0
    };
    let cases = [
        (
            BooleanOp::Subtract,
            spline(plate.clone()),
            spline(rod.clone()),
            at(2.0, 2.0, -1.0),
        ),
        (
            BooleanOp::Intersect,
            ball.clone(),
            block.clone(),
            at(0.0, -1.5, -1.5),
        ),
        (
            BooleanOp::Subtract,
            ball.clone(),
            block.clone(),
            Rigid::IDENTITY,
        ),
        (BooleanOp::Unite, base, frustum, Rigid::IDENTITY),
        (
            BooleanOp::Unite,
            spline(unit(1)),
            spline(unit(2)),
            at(1.0, 0.5, 0.0),
        ),
    ];
    for (op, target, tool, place) in &cases {
        let (body, journal) = run(*op, target, tool, *place);
        hash_body(&mut s, &body, &journal);
    }
    // A closed loft of circles: one face with no loops.
    let rings: Vec<ValidProfile> = (0..4)
        .map(|k| {
            let a = core::f64::consts::TAU * f64::from(k) / 4.0;
            let (sn, cs) = math::sin_cos(a);
            ValidProfile::new(Profile {
                frame: Frame::new(
                    Point3::new(3.0 * cs, 3.0 * sn, 0.0),
                    Vector3::new(-sn, cs, 0.0),
                    Vector3::new(cs, sn, 0.0),
                )
                .unwrap(),
                loops: keyed_loops(&[], Some((0.0, 0.0, 0.5))).split_off(1),
            })
            .unwrap()
        })
        .collect();
    let opts = LoftOptions {
        closed: true,
        ..LoftOptions::default()
    };
    let (tube, journal) = loft(OpKey(9), &rings, &opts).unwrap();
    hash_body(&mut s, &tube, &journal);
    // A spline plate's rim moved 2 µm off its faces and tightened back.
    let (holed, _) = run(BooleanOp::Subtract, &plate, &rod, at(2.0, 2.0, -1.0));
    let mut shape = seamed(&spline(holed), 1e-6).unwrap();
    for e in 0..shape.edges.len() {
        let c = &shape.curves[shape.edges[e].curve];
        let [t0, t1] = shape.edges[e].interval;
        let p = c.point((t0 + t1) / 2.0);
        if (math::hypot(p.x - 2.0, p.y - 2.0) - 0.5).abs() < 1e-6 && (p.z - 1.0).abs() < 1e-6 {
            let moved = c.transformed(&at(2e-6, 1e-6, 0.0));
            shape.curves.push(moved);
            shape.edges[e].curve = shape.curves.len() - 1;
        }
    }
    let (healed, journal, _) = heal(OpKey(10), &shape, &HealOptions::default()).unwrap();
    hash_body(&mut s, &healed, &journal);
}

/// Measurement: entity properties, distances, angles and mass
/// properties, value and bound bits, on one thread and four.
fn measure_section(golden: &mut Golden) {
    use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
    use ryukei::measure::{
        DistanceOptions, Entity, MassOptions, Properties, Value, angle, distance, mass, properties,
    };
    let mut s = golden.section("measure");
    let value = |s: &mut ryukei_testkit::Section<'_>, v: Value| {
        s.f64(v.value());
        s.f64(v.bound());
    };
    let at = |x: f64, y: f64, z: f64| Rigid::translation(Vector3::new(x, y, z));
    let plate = primitive::block(OpKey(1), 4.0, 4.0, 1.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let rod = primitive::cylinder(OpKey(2), 0.5, 3.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let holed = boolean(
        OpKey(3),
        BooleanOp::Subtract,
        &plate,
        &[Tool {
            key: ToolKey(1),
            body: &rod,
            place: at(2.0, 2.0, -1.0),
        }],
    )
    .unwrap()
    .0;
    let ball = primitive::sphere(OpKey(4), 0.5, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let work = || {
        let mut out: Vec<Value> = Vec::new();
        let mut points: Vec<Point3> = Vec::new();
        for b in [&plate, &rod, &holed, &ball] {
            let m = mass(b, 7850.0, &MassOptions::default()).unwrap();
            out.extend([m.volume, m.area, m.mass]);
            points.push(m.centre);
            out.push(Value::Bounded {
                value: m.centre_bound,
                bound: m.inertia_bound,
            });
            for row in m.inertia {
                out.extend(row.map(Value::Exact));
            }
            out.extend(m.principal_moments.map(Value::Exact));
        }
        for e in holed.edges() {
            if let Properties::Edge { length, .. } = properties(&holed, Entity::Edge(e)).unwrap() {
                out.push(length);
            }
        }
        for f in rod.faces() {
            if let Properties::Face { area, .. } = properties(&rod, Entity::Face(f)).unwrap() {
                out.push(area);
            }
        }
        for place in [at(1.3, 0.2, 0.4), at(0.6, 0.6, 1.4)] {
            let d = distance(
                (&ball, Entity::Body, &Rigid::IDENTITY),
                (&holed, Entity::Body, &place),
                &DistanceOptions::default(),
            )
            .unwrap();
            out.push(d.distance);
            points.extend(d.points);
        }
        let f = holed.faces().next().unwrap();
        let g = holed.faces().nth(1).unwrap();
        let turn = Rigid::rotation(Vector3::new(0.0, 0.0, 1.0).normalize().unwrap(), 0.7);
        if let Ok(a) = angle(
            (&holed, Entity::Face(f), &Rigid::IDENTITY),
            (&holed, Entity::Face(g), &turn),
        ) {
            out.extend([a.angle, a.supplement]);
        }
        (out, points)
    };
    let pool = |n| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(n)
            .build()
            .unwrap()
    };
    let one = pool(1).install(work);
    assert_eq!(one, pool(4).install(work));
    for v in one.0 {
        value(&mut s, v);
    }
    for p in one.1 {
        for x in p.to_array() {
            s.f64(x);
        }
    }
}

/// `measure::extent` (ryucad 35.D): a block, a rod, a ball and a torus
/// along three directions in closed form, and the ball's NURBS twin's
/// meshed path, each value, bound and point, on one thread and four.
fn extent_section(golden: &mut Golden) {
    use ryukei::measure::{Entity, ExtentOptions, extent};
    let mut s = golden.section("extent");
    let at = |x: f64, y: f64, z: f64| Rigid::translation(Vector3::new(x, y, z));
    let mut bodies: Vec<ryukei::topo::Body> = vec![
        primitive::block(OpKey(1), 4.0, 4.0, 1.0, &Rigid::IDENTITY)
            .unwrap()
            .0,
        primitive::cylinder(OpKey(2), 0.5, 3.0, &at(0.2, 0.1, 0.0))
            .unwrap()
            .0,
        primitive::sphere(OpKey(3), 0.5, &Rigid::IDENTITY)
            .unwrap()
            .0,
        primitive::torus(OpKey(4), 2.0, 0.5, &Rigid::IDENTITY)
            .unwrap()
            .0,
    ];
    let mut twin = bodies[2].clone();
    ryukei_testkit::nurbs::convert_body(&mut twin).unwrap();
    bodies.push(twin);
    let dirs = [
        Vector3::new(1.0, 0.0, 0.0),
        Vector3::new(0.3, -0.4, 1.0),
        Vector3::new(-1.0, 2.0, 0.5),
    ];
    // A hundredth of the size: a NURBS face's certified mesh at the
    // default's chord takes minutes in a debug build.
    let opts = ExtentOptions {
        tolerance: 1e-2,
        ..ExtentOptions::default()
    };
    let work = || {
        let mut out = Vec::new();
        for b in &bodies {
            for d in dirs {
                let e = extent(
                    (b, Entity::Body, &Rigid::IDENTITY),
                    d.normalize().unwrap(),
                    &opts,
                )
                .unwrap();
                out.push(e);
            }
        }
        out
    };
    let pool = |n| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(n)
            .build()
            .unwrap()
    };
    let one = pool(1).install(work);
    assert_eq!(one, pool(4).install(work));
    for e in one {
        for v in [e.min, e.max] {
            s.f64(v.value());
            s.f64(v.bound());
        }
        for p in e.points {
            for x in p.to_array() {
                s.f64(x);
            }
        }
    }
}

/// `measure::farthest` (ryucad 35.D): two blocks and a vertex against a
/// ball (closed forms), two balls and a ball against a block (meshed),
/// each value, bound and pair of points, on one thread and four.
fn farthest_section(golden: &mut Golden) {
    use ryukei::measure::{DistanceOptions, Entity, farthest};
    let mut s = golden.section("farthest");
    let at = |x: f64, y: f64, z: f64| Rigid::translation(Vector3::new(x, y, z));
    let block = primitive::block(OpKey(1), 1.0, 2.0, 3.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let ball = primitive::sphere(OpKey(2), 0.5, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let v = block.vertices().next().unwrap();
    // A thousandth of the size: the balls' meshes at the default's chord
    // take minutes in a debug build.
    let o = DistanceOptions {
        tolerance: 1e-3,
        ..DistanceOptions::default()
    };
    let work = || {
        vec![
            farthest(
                (&block, Entity::Body, &Rigid::IDENTITY),
                (&block, Entity::Body, &at(5.0, 0.0, 0.0)),
                &o,
            )
            .unwrap(),
            farthest(
                (&block, Entity::Vertex(v), &at(3.0, 0.0, 0.0)),
                (&ball, Entity::Body, &Rigid::IDENTITY),
                &o,
            )
            .unwrap(),
            farthest(
                (&ball, Entity::Body, &Rigid::IDENTITY),
                (&ball, Entity::Body, &at(3.0, 0.5, 0.0)),
                &o,
            )
            .unwrap(),
            farthest(
                (&ball, Entity::Body, &at(0.0, 0.0, 4.0)),
                (&block, Entity::Body, &Rigid::IDENTITY),
                &o,
            )
            .unwrap(),
        ]
    };
    let pool = |n| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(n)
            .build()
            .unwrap()
    };
    let one = pool(1).install(work);
    assert_eq!(one, pool(4).install(work));
    for d in one {
        s.f64(d.distance.value());
        s.f64(d.distance.bound());
        for p in d.points {
            for x in p.to_array() {
                s.f64(x);
            }
        }
    }
}

/// Thin regions (`measure::thin`, ryucad 36): a skin 3 µm thick under a
/// plate's top, found exactly, and a bore 5 µm from a side, by the mesh.
fn thin_section(golden: &mut Golden) {
    use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
    use ryukei::measure::{ThinKind, ThinOptions, thin};
    let mut s = golden.section("thin");
    let at = |x: f64, y: f64, z: f64| Rigid::translation(Vector3::new(x, y, z));
    let plate = primitive::block(OpKey(1), 0.02, 0.02, 0.006, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let cut = |r: f64, place: Rigid| {
        let bore = primitive::cylinder(OpKey(2), r, 0.007, &Rigid::IDENTITY)
            .unwrap()
            .0;
        let tool = Tool {
            key: ToolKey(1),
            body: &bore,
            place,
        };
        boolean(OpKey(3), BooleanOp::Subtract, &plate, &[tool])
            .unwrap()
            .0
    };
    let bodies = [
        cut(0.003, at(0.01, 0.01, 0.006 - 3e-6 - 0.007)),
        cut(0.004, at(0.004 + 5e-6, 0.01, -0.0005)),
    ];
    let opts = ThinOptions { threshold: 1e-5 };
    for b in &bodies {
        let r = thin(b, &opts).unwrap();
        s.u64(r.thin.len() as u64);
        s.u64(r.unchecked.len() as u64);
        for t in &r.thin {
            s.u64(match t.kind {
                ThinKind::Wall => 0,
                ThinKind::Gap => 1,
                ThinKind::Narrow => 2,
            });
            s.f64(t.distance.value());
            s.f64(t.distance.bound());
            for p in t.points {
                for x in p.to_array() {
                    s.f64(x);
                }
            }
        }
    }
}

/// Certified lengths of curves over ranges (`measure::curve_length`, plan
/// 13.A): lines and circles exact, an ellipse, a NURBS and a NURBS circle
/// bounded, each value and bound, on one thread and four.
fn curve_length_section(golden: &mut Golden) {
    use ryukei::measure::curve_length;
    let mut s = golden.section("curve_length");
    let f = Frame::new(
        Point3::new(0.1, -0.2, 0.3),
        Vector3::new(0.2, 0.3, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .unwrap();
    let curves = [
        Curve::Line(Line::new(Point3::ORIGIN, Vector3::new(0.3, -0.4, 1.2)).unwrap()),
        Curve::Circle(Circle::new(f, 0.7).unwrap()),
        Curve::Ellipse(Ellipse::new(f, 0.9, 0.25).unwrap()),
        Curve::Nurbs(std::sync::Arc::new(nurbs::curve(
            &mut Lcg::new(0x6375_7276),
            3,
            4,
            false,
        ))),
        Curve::Nurbs(std::sync::Arc::new(
            Circle::new(f, 0.4).unwrap().to_nurbs().unwrap().0,
        )),
    ];
    let work = || {
        let mut out = Vec::new();
        for c in &curves {
            let [a, b] = match c {
                Curve::Line(_) => [-0.5, 2.0],
                c => c.domain(),
            };
            for (t0, t1) in [(a, b), (a + 0.1 * (b - a), a + 0.6 * (b - a))] {
                for rel in [1e-6, 1e-9] {
                    out.push(curve_length(c, [t0, t1], rel));
                }
            }
        }
        out
    };
    let pool = |n| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(n)
            .build()
            .unwrap()
    };
    let one = pool(1).install(work);
    assert_eq!(one, pool(4).install(work));
    for v in one {
        let v = v.expect("every range certifies");
        s.f64(v.value());
        s.f64(v.bound());
    }
}

/// Helices' NURBS forms (`geom::Helix::to_nurbs`, plan 13.B): tight and
/// loose, tapered either way, both hands, a fraction of a turn and ten
/// turns, each form's knots, control points and certified bound.
fn helix_section(golden: &mut Golden) {
    use ryukei::geom::{Hand, Helix};
    let mut s = golden.section("helix");
    let frame = Frame::new(
        Point3::new(0.01, -0.02, 0.03),
        Vector3::new(0.2, 0.3, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .unwrap();
    for (radius, pitch, taper, turns, hand) in [
        (0.01, 0.002, 0.0, 1.0, Hand::Right),
        (0.008, 0.002, 0.0, 10.0, Hand::Left),
        (0.003, 0.0005, 0.15, 2.5, Hand::Right),
        (0.05, 0.01, -0.2, 0.3, Hand::Left),
    ] {
        let h = Helix {
            frame,
            radius,
            pitch,
            taper,
            turns,
            hand,
        };
        for tol in [1e-7, 1e-5] {
            let (n, bound) = h.to_nurbs(tol).unwrap();
            s.f64(bound);
            for k in n.knots().knots() {
                s.f64(*k);
            }
            for p in n.control_points() {
                s.f64(p.x);
                s.f64(p.y);
                s.f64(p.z);
            }
        }
    }
}

/// Paths checked as `along` checks them (`sweep::Path::check`, plan
/// 13.B): open and closed chains, and each refusal.
fn path_check_section(golden: &mut Golden) {
    use core::f64::consts::{FRAC_PI_2, TAU};
    use ryukei::sweep::{Path, PathSegment};
    let mut s = golden.section("path_check");
    let line = |o: Point3, d: Vector3| Curve::Line(Line::new(o, d).unwrap());
    let part = |key: u128, curve: Curve, range: [f64; 2]| PathSegment {
        key: SegmentKey(key),
        curve,
        range,
    };
    let f = Frame::new(
        Point3::new(2.0, 1.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .unwrap();
    let bent = || Path {
        segments: vec![
            part(
                1,
                line(Point3::ORIGIN, Vector3::new(1.0, 0.0, 0.0)),
                [0.0, 2.0],
            ),
            part(
                2,
                Curve::Circle(Circle::new(f, 1.0).unwrap()),
                [-FRAC_PI_2, 0.0],
            ),
            part(
                3,
                line(Point3::new(3.0, 1.0, 0.0), Vector3::new(0.0, 1.0, 0.0)),
                [0.0, 2.0],
            ),
        ],
    };
    let mut paths = vec![bent(), Path { segments: vec![] }];
    paths.push(Path {
        segments: vec![part(
            1,
            Curve::Circle(Circle::new(f, 1.0).unwrap()),
            [0.5, 0.5 + TAU],
        )],
    });
    let mut p = bent();
    p.segments[2].curve = line(Point3::new(3.0, 1.0, 0.0), Vector3::new(0.1, 1.0, 0.0));
    paths.push(p);
    let mut p = bent();
    p.segments[2].key = SegmentKey(1);
    paths.push(p);
    let mut p = bent();
    p.segments[1].range = [0.0, TAU];
    paths.push(p);
    for p in &paths {
        match p.check() {
            Ok(closed) => s.u64(u64::from(closed)),
            Err(e) => s.str(&format!("{e:?}")),
        }
    }
}

/// Offset surfaces of a spline, an extrusion and a revolution: points and
/// derivatives at a grid, feet of points near them and their derivative
/// bounds; and a pipe on a rail.
fn offsets_section(golden: &mut Golden) {
    use ryukei::geom::{Extrusion, KnotVector, NurbsCurve, NurbsSurface, Offset, Pipe, Revolution};
    use std::sync::Arc;
    let mut s = golden.section("offsets");
    let ku = KnotVector::clamped(3, &[0.0, 0.4, 1.0], &[4, 1, 4]).unwrap();
    let kv = KnotVector::clamped(3, &[0.0, 0.3, 0.7, 1.0], &[4, 1, 1, 4]).unwrap();
    let mut pts = Vec::new();
    let mut w = Vec::new();
    for i in 0..5 {
        for j in 0..6 {
            let (x, y) = (f64::from(i) * 0.5, f64::from(j) * 0.4);
            pts.push(Point3::new(
                x,
                y,
                0.3 * math::sin(x * 1.3) * math::cos(y + 0.2),
            ));
            w.push(1.0 + 0.3 * f64::from((i + 2 * j) % 3));
        }
    }
    let wavy = Surface::Nurbs(Arc::new(NurbsSurface::new([ku, kv], pts, Some(w)).unwrap()));
    let tilted = Frame::new(
        Point3::new(0.3, -0.2, 0.5),
        Vector3::new(1.0, 0.4, 0.2),
        Vector3::new(0.0, 1.0, 0.0),
    )
    .unwrap();
    let (circle, _) = Circle::new(tilted, 0.8).unwrap().to_nurbs().unwrap();
    let extrusion = Surface::Extrusion(Arc::new(
        Extrusion::new(Curve::Nurbs(Arc::new(circle)), Vector3::new(1.0, 0.5, 0.3)).unwrap(),
    ));
    let meridian = Frame::new(
        Point3::new(2.0, 0.0, 0.3),
        Vector3::new(0.0, 1.0, 0.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .unwrap();
    let ring = Circle::new(meridian, 0.5).unwrap();
    let revolution = Surface::Revolution(Arc::new(
        Revolution::new(Frame::WORLD, Curve::Circle(ring)).unwrap(),
    ));
    let cases = [
        (wavy, [[0.0, 1.0], [0.0, 1.0]], 0.2),
        (extrusion, [[0.5, 4.0], [-1.0, 1.0]], -0.5),
        (
            revolution,
            [[0.0, core::f64::consts::TAU], [0.0, core::f64::consts::TAU]],
            0.2,
        ),
    ];
    let mut g = Lcg::new(0x6f66_6673);
    for (base, cell, d) in &cases {
        let o = Surface::Offset(Arc::new(Offset::new(base.clone(), *d, *cell).unwrap()));
        for _ in 0..16 {
            let u = g.next_f64(cell[0][0], cell[0][1]);
            let v = g.next_f64(cell[1][0], cell[1][1]);
            let e = o.eval(u, v);
            for x in [e.point.to_vector(), e.du, e.dv, e.duu, e.duv, e.dvv] {
                for c in x.to_array() {
                    s.f64(c);
                }
            }
            let n = o.normal(u, v).unwrap().get();
            let f = o.project(e.point + n * 0.01);
            s.f64(f.param.0);
            s.f64(f.param.1);
            s.f64(f.distance);
        }
        let b = o.derivative_bound(*cell);
        for x in [b.duu, b.duv, b.dvv, b.turn_u, b.turn_v] {
            s.f64(x);
        }
    }
    // A pipe on a rail: the plane as a spline, the rail the spine's shadow.
    let k = KnotVector::clamped(3, &[0.0, 1.0, 2.0], &[4, 1, 4]).unwrap();
    let r = 0.25;
    let xy = [(0.0, 0.0), (1.0, 1.0), (2.0, -0.5), (3.0, 0.5), (4.0, 0.0)];
    let spine = NurbsCurve::new(
        k.clone(),
        xy.iter().map(|&(x, y)| Point3::new(x, y, r)).collect(),
        None,
    )
    .unwrap();
    let shadow = ryukei::geom::NurbsCurve2::new(
        k,
        xy.iter().map(|&(x, y)| Point2::new(x, y)).collect(),
        None,
    )
    .unwrap();
    let (flat, _) = Surface::Plane(Plane::new(Frame::WORLD))
        .to_nurbs([[-1.0, 5.0], [-2.0, 2.0]])
        .unwrap();
    let pipe = Pipe::on_rail(
        Curve::Nurbs(Arc::new(spine)),
        r,
        Surface::Nurbs(Arc::new(flat)),
        Curve2::Nurbs2(Arc::new(shadow)),
        [0.0, 1.0],
    )
    .unwrap();
    for _ in 0..32 {
        let (u, v) = (g.next_f64(0.0, 2.0), g.next_f64(-3.0, 3.0));
        let e = Surface::Pipe(Arc::new(pipe.clone())).eval(u, v);
        for x in [e.point.to_vector(), e.du, e.dv, e.duu] {
            for c in x.to_array() {
                s.f64(c);
            }
        }
    }
}

/// Blends on spline faces: a box's edge, every edge of a box (ball
/// corners), its top rim filleted and chamfered, a cylinder's rim, an
/// extruded spline circle's rim, and a twisted loft's laterals filleted
/// and chamfered.
fn spline_blends_section(golden: &mut Golden) {
    use ryukei::blend::{BlendKind, Chamfer, EdgeBlend, blend};
    use ryukei::name::{FaceRole, Name, Role};
    use ryukei::sweep::{LoftOptions, loft};
    let mut s = golden.section("spline_blends");
    let key = OpKey(0x7370_626c);
    let spline = |mut b: ryukei::topo::Body| {
        nurbs::convert_body(&mut b).unwrap();
        b
    };
    let edge = |k: OpKey, a: FaceRole, b: FaceRole| {
        let mut f = [
            Name::derive(k, Role::Face(a), &[]),
            Name::derive(k, Role::Face(b), &[]),
        ];
        f.sort();
        Name::derive(k, Role::Edge, &f)
    };
    let fillet = |e: Name, radius: f64| EdgeBlend {
        edge: e,
        kind: BlendKind::Fillet { radius },
    };
    let chamfer = |e: Name, distance: f64| EdgeBlend {
        edge: e,
        kind: BlendKind::Chamfer(Chamfer::Equal { distance }),
    };
    let k = OpKey(1);
    let bx = spline(
        primitive::block(k, 1.0, 2.0, 3.0, &Rigid::IDENTITY)
            .unwrap()
            .0,
    );
    use FaceRole::*;
    let all: Vec<Name> = [
        (PlusX, PlusY),
        (PlusX, MinusY),
        (MinusX, PlusY),
        (MinusX, MinusY),
        (PlusX, PlusZ),
        (PlusX, MinusZ),
        (MinusX, PlusZ),
        (MinusX, MinusZ),
        (PlusY, PlusZ),
        (PlusY, MinusZ),
        (MinusY, PlusZ),
        (MinusY, MinusZ),
    ]
    .iter()
    .map(|&(a, b)| edge(k, a, b))
    .collect();
    let top: Vec<Name> = [PlusX, MinusX, PlusY, MinusY]
        .iter()
        .map(|&f| edge(k, f, PlusZ))
        .collect();
    let cyl = spline(
        primitive::cylinder(OpKey(2), 1.0, 1.0, &Rigid::IDENTITY)
            .unwrap()
            .0,
    );
    let rim = cyl.edge(cyl.edges().next().unwrap()).unwrap().name;
    let mut cases: Vec<(ryukei::topo::Body, Vec<EdgeBlend>)> = vec![
        (bx.clone(), vec![fillet(edge(k, PlusX, PlusZ), 0.25)]),
        (bx.clone(), all.iter().map(|&e| fillet(e, 0.25)).collect()),
        (bx.clone(), top.iter().map(|&e| fillet(e, 0.15)).collect()),
        (bx.clone(), top.iter().map(|&e| chamfer(e, 0.15)).collect()),
        (cyl.clone(), vec![fillet(rim, 0.2)]),
        (cyl, vec![chamfer(rim, 0.2)]),
    ];
    // A twisted loft: its sides are curved splines.
    let square = |h: f64, turn: f64| {
        let (sn, cs) = math::sin_cos(turn);
        let pts = [(-0.5, -0.5), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)];
        let segments = (0..4)
            .map(|i| {
                let (p, q) = (pts[i], pts[(i + 1) % 4]);
                let (p, q) = (Point2::new(p.0, p.1), Point2::new(q.0, q.1));
                Segment {
                    key: SegmentKey(10 + i as u128),
                    curve: Curve2::Line2(Line2::through(p, q).unwrap()),
                    t0: 0.0,
                    t1: p.distance(q),
                }
            })
            .collect();
        ValidProfile::new(Profile {
            frame: Frame::new(
                Point3::new(0.0, 0.0, h),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(cs, sn, 0.0),
            )
            .unwrap(),
            loops: vec![Loop {
                key: LoopKey(1),
                segments,
            }],
        })
        .unwrap()
    };
    let (twisted, _) = loft(
        OpKey(5),
        &[square(0.0, 0.0), square(1.0, core::f64::consts::PI / 6.0)],
        &LoftOptions::default(),
    )
    .unwrap();
    let laterals: Vec<Name> = twisted
        .edges()
        .filter(|&e| {
            let ed = twisted.edge(e).unwrap();
            let z = [ed.start, ed.end].map(|v| twisted.vertex(v).unwrap().point.z);
            (z[0] - z[1]).abs() > 0.5
        })
        .map(|e| twisted.edge(e).unwrap().name)
        .collect();
    cases.push((
        twisted.clone(),
        laterals.iter().map(|&e| fillet(e, 0.05)).collect(),
    ));
    cases.push((
        twisted,
        laterals.iter().map(|&e| chamfer(e, 0.05)).collect(),
    ));
    for (body, blends) in &cases {
        let (b, journal) = blend(key, body, blends).unwrap();
        hash_body(&mut s, &b, &journal);
    }
}

/// Sweeps' offsets: points, derivatives and projections of the wavy
/// sweep's offset each way, its third derivatives, and the NURBS form of
/// an offset of a spline cylinder.
fn sweep_offsets_section(golden: &mut Golden) {
    use ryukei::geom::{FrameLaw, KnotVector, NurbsCurve, Sweep};
    use std::sync::Arc;
    let mut s = golden.section("sweep_offsets");
    let k = KnotVector::clamped(3, &[0.0, 1.0, 2.0], &[4, 1, 4]).unwrap();
    let wavy = Curve::Nurbs(Arc::new(
        NurbsCurve::new(
            k,
            vec![
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(1.0, 0.0, 0.0),
                Point3::new(2.0, 1.0, 0.5),
                Point3::new(3.0, 0.5, 1.5),
                Point3::new(4.0, 0.0, 2.0),
            ],
            None,
        )
        .unwrap(),
    ));
    let across = Frame::new(
        Point3::ORIGIN,
        Vector3::new(1.0, 0.0, 0.0),
        Vector3::new(0.0, 1.0, 0.0),
    )
    .unwrap();
    let arc = Curve::Circle(Circle::new(across, 0.2).unwrap());
    let w = Surface::Sweep(Arc::new(
        Sweep::new(
            (arc, [0.3, 2.5]),
            (wavy, [0.0, 2.0]),
            across,
            FrameLaw::Minimal,
            0.7,
            1.5,
        )
        .unwrap(),
    ));
    for d in [0.05, -0.1] {
        let o = w.offset(d).unwrap().unwrap();
        for i in 0..=4 {
            for j in 0..=6 {
                let (u, t) = (0.3 + 2.2 * f64::from(i) / 4.0, 2.0 * f64::from(j) / 6.0);
                let e = o.eval(u, t);
                for v in [e.point.to_vector(), e.du, e.dv, e.duu, e.duv, e.dvv] {
                    s.f64(v.x);
                    s.f64(v.y);
                    s.f64(v.z);
                }
            }
        }
        let foot = o.project(Point3::new(1.5, 0.7, 0.9));
        s.f64(foot.param.0);
        s.f64(foot.param.1);
    }
    let tilted = Frame::new(
        Point3::new(0.3, -0.2, 0.5),
        Vector3::new(1.0, 0.4, 0.2),
        Vector3::new(0.0, 1.0, 0.0),
    )
    .unwrap();
    let c = Surface::Cylinder(Cylinder::new(tilted, 0.7).unwrap());
    let (n, _) = c
        .to_nurbs([[0.0, core::f64::consts::PI], [-0.5, 0.5]])
        .unwrap();
    let Some(Ok(Surface::Offset(o))) = Surface::Nurbs(Arc::new(n)).offset(0.075) else {
        panic!("an offset");
    };
    let (n, _, bound) = o.to_nurbs_within([[0.0, 1.0], [-0.5, 0.5]], 1e-5).unwrap();
    s.f64(bound);
    for p in n.control_points() {
        s.f64(p.x);
        s.f64(p.y);
        s.f64(p.z);
    }
}

/// An L-shaped prism: `[0, 2] × [0, 2]` less `[1, 2] × [1, 2]`, `h` high.
fn l_block(key: OpKey, h: f64) -> ryukei::topo::Body {
    let pts = [
        (0.0, 0.0),
        (2.0, 0.0),
        (2.0, 1.0),
        (1.0, 1.0),
        (1.0, 2.0),
        (0.0, 2.0),
    ];
    let segments = (0..6)
        .map(|i| {
            let (p, q) = (pts[i], pts[(i + 1) % 6]);
            let (p, q) = (Point2::new(p.0, p.1), Point2::new(q.0, q.1));
            Segment {
                key: SegmentKey(10 + i as u128),
                curve: Curve2::Line2(Line2::through(p, q).unwrap()),
                t0: 0.0,
                t1: p.distance(q),
            }
        })
        .collect();
    let profile = ValidProfile::new(Profile {
        frame: Frame::WORLD,
        loops: vec![Loop {
            key: LoopKey(1),
            segments,
        }],
    })
    .unwrap();
    extrude(key, &profile, Vector3::new(0.0, 0.0, 1.0), 0.0, h)
        .unwrap()
        .0
}

/// Offset bodies: a box grown, shrunk and grown but its top, a cylinder
/// both ways, and an L both ways (its inner corner's fills end on a face
/// and trim each other).
fn offset_bodies_section(golden: &mut Golden) {
    use ryukei::name::{FaceRole, Name, Role};
    use ryukei::offset::{OffsetSpec, offset_body};
    let mut s = golden.section("offset_bodies");
    let key = OpKey(0x6f66_6662);
    let off = OpKey(0x6f66_6663);
    let by = |d: f64| OffsetSpec {
        distance: d,
        faces: Vec::new(),
    };
    let (b, _) = primitive::block(key, 1.0, 0.6, 0.4, &Rigid::IDENTITY).unwrap();
    let top = OffsetSpec {
        distance: 0.1,
        faces: vec![(Name::derive(key, Role::Face(FaceRole::PlusZ), &[]), 0.0)],
    };
    let (c, _) = primitive::cylinder(key, 0.3, 0.5, &Rigid::IDENTITY).unwrap();
    let l = l_block(key, 0.6);
    for (body, spec) in [
        (&b, by(0.1)),
        (&b, by(-0.1)),
        (&b, top),
        (&c, by(0.05)),
        (&c, by(-0.05)),
        (&l, by(0.1)),
        (&l, by(-0.1)),
    ] {
        let (o, j) = offset_body(off, body, &spec).unwrap();
        hash_body(&mut s, &o, &j);
    }
}

/// Shells: a box open at its top, inwards and outwards, and a cylinder
/// cup.
fn shells_section(golden: &mut Golden) {
    use ryukei::name::{FaceRole, Name, Role};
    use ryukei::offset::{ShellSpec, shell};
    let mut s = golden.section("shells");
    let key = OpKey(0x7368_656c);
    let (b, _) = primitive::block(key, 1.0, 0.6, 0.4, &Rigid::IDENTITY).unwrap();
    let (c, _) = primitive::cylinder(key, 0.3, 0.5, &Rigid::IDENTITY).unwrap();
    let face = |r: FaceRole| Name::derive(key, Role::Face(r), &[]);
    for (body, open, outward) in [
        (&b, FaceRole::PlusZ, false),
        (&b, FaceRole::PlusZ, true),
        (&c, FaceRole::Top, false),
    ] {
        let spec = ShellSpec {
            thickness: 0.05,
            outward,
            open: vec![face(open)],
            faces: Vec::new(),
        };
        let (o, j) = shell(OpKey(0x7368_656d), body, &spec).unwrap();
        hash_body(&mut s, &o, &j);
    }
}

/// Thickened and offset sheets (design 295, plan 12.E): a square both
/// ways, a quarter cylinder, a sphere's patch (cone walls), an L of two
/// box faces, an open box made a tray, a closed sphere made a shell with
/// a cavity; and the square, the L and the open box offset as sheets.
fn thicken_section(golden: &mut Golden) {
    use ryukei::geom::{Cylinder, Plane, Sphere, Surface};
    use ryukei::name::{FaceRole, Name, Role};
    use ryukei::offset::{OffsetSpec, ThickenSpec, offset_body, thicken};
    use ryukei::sheet::{extract, from_surface, remove};
    let mut s = golden.section("thicken");
    let key = OpKey(0x7468_6963);
    let patch = |surface: Surface, rect| from_surface(key, &surface, rect).unwrap().0;
    let (block, _) = primitive::block(key, 1.0, 0.6, 0.4, &Rigid::IDENTITY).unwrap();
    let face = |r: FaceRole| Name::derive(key, Role::Face(r), &[]);
    let (ball, _) = primitive::sphere(key, 1.0, &Rigid::IDENTITY).unwrap();
    let sheets = [
        patch(
            Surface::Plane(Plane::new(Frame::WORLD)),
            [[0.0, 1.0], [0.0, 1.0]],
        ),
        patch(
            Surface::Cylinder(Cylinder::new(Frame::WORLD, 1.0).unwrap()),
            [[0.0, core::f64::consts::FRAC_PI_2], [0.0, 0.5]],
        ),
        patch(
            Surface::Sphere(Sphere::new(Frame::WORLD, 1.0).unwrap()),
            [[0.0, 1.0], [0.2, 0.9]],
        ),
        extract(
            key,
            &block,
            &[face(FaceRole::PlusZ), face(FaceRole::MinusY)],
        )
        .unwrap()
        .0,
        remove(key, &block, &[face(FaceRole::PlusZ)]).unwrap().0,
        remove(key, &ball, &[]).unwrap().0,
    ];
    let thick = OpKey(0x7468_6964);
    for (k, sheet) in sheets.iter().enumerate() {
        let spec = ThickenSpec {
            front: if k == 4 { 0.0 } else { 0.05 },
            back: 0.03,
            faces: Vec::new(),
        };
        let (o, j) = thicken(thick, sheet, &spec).unwrap();
        hash_body(&mut s, &o, &j);
    }
    for k in [0, 3, 4] {
        let spec = OffsetSpec {
            distance: 0.02,
            faces: Vec::new(),
        };
        let (o, j) = offset_body(thick, &sheets[k], &spec).unwrap();
        hash_body(&mut s, &o, &j);
    }
}

/// Blends on sheets (design 295, plan 12.F): an L of two box faces
/// filleted and chamfered to its open ends, an open box with one upright
/// edge rounded inside (an end on the bottom, open at the rim) and
/// chamfered round its bottom, and a cup (a cylinder without its top) filleted round its
/// bottom rim.
fn sheet_blends_section(golden: &mut Golden) {
    use ryukei::blend::{BlendKind, Chamfer, EdgeBlend, blend};
    use ryukei::name::{FaceRole, Name, Role};
    use ryukei::sheet::{extract, remove};
    let mut s = golden.section("sheet_blends");
    let key = OpKey(0x7368_626c);
    let (block, _) = primitive::block(key, 1.0, 0.6, 0.4, &Rigid::IDENTITY).unwrap();
    let face = |r: FaceRole| Name::derive(key, Role::Face(r), &[]);
    let edge = |a: FaceRole, b: FaceRole| {
        let mut f = [face(a), face(b)];
        f.sort();
        Name::derive(key, Role::Edge, &f)
    };
    let fillet = |edge: Name, radius: f64| EdgeBlend {
        edge,
        kind: BlendKind::Fillet { radius },
    };
    let chamfer = |edge: Name, distance: f64| EdgeBlend {
        edge,
        kind: BlendKind::Chamfer(Chamfer::Equal { distance }),
    };
    use FaceRole::*;
    let l = extract(key, &block, &[face(PlusZ), face(MinusY)])
        .unwrap()
        .0;
    let open = remove(key, &block, &[face(PlusZ)]).unwrap().0;
    let bottom = [
        edge(MinusZ, PlusX),
        edge(MinusZ, MinusX),
        edge(MinusZ, PlusY),
        edge(MinusZ, MinusY),
    ];
    let upright = edge(PlusX, PlusY);
    let (cup, _) = primitive::cylinder(key, 0.3, 0.5, &Rigid::IDENTITY).unwrap();
    let cup = remove(key, &cup, &[face(Top)]).unwrap().0;
    let rim: Vec<Name> = cup
        .edges()
        .filter(|&e| !cup.is_laminar(e))
        .map(|e| cup.edge(e).unwrap().name)
        .collect();
    let cases: Vec<(&ryukei::topo::Body, Vec<EdgeBlend>)> = vec![
        (&l, vec![fillet(edge(PlusZ, MinusY), 0.1)]),
        (&l, vec![chamfer(edge(PlusZ, MinusY), 0.08)]),
        (&open, vec![fillet(upright, 0.05)]),
        (&open, bottom.iter().map(|&e| chamfer(e, 0.04)).collect()),
        (&cup, rim.iter().map(|&e| fillet(e, 0.05)).collect()),
    ];
    let blender = OpKey(0x7368_626d);
    for (sheet, blends) in cases {
        let (o, j) = blend(blender, sheet, &blends).unwrap();
        hash_body(&mut s, &o, &j);
    }
}

/// Fills (design 295, plan 12.G): a flat square (one plane face), a
/// quad of two quarter arcs and two lines (one Coons patch), a quad
/// tangent to a quarter cylinder sheet's side, and a bent triangle (three
/// patches meeting at a centre), each with its report's numbers.
fn fill_section(golden: &mut Golden) {
    use core::f64::consts::{FRAC_PI_2, PI};
    use ryukei::fill::{FillBoundary, FillOptions, FillSide, fill};
    use ryukei::geom::{KnotVector, NurbsCurve, UnitVector3};
    use ryukei::name::{Name, Role, SheetRole};
    use std::sync::Arc;
    let mut s = golden.section("fill");
    let p = Point3::new;
    let segment = |a: Point3, b: Point3| {
        let d = b - a;
        FillSide::Curve {
            curve: Curve::Line(Line::new(a, d).unwrap()),
            range: [0.0, d.length()],
        }
    };
    let bezier = |pts: &[Point3]| {
        let d = pts.len() - 1;
        let k = KnotVector::clamped(d, &[0.0, 1.0], &[d + 1, d + 1]).unwrap();
        FillSide::Curve {
            curve: Curve::Nurbs(Arc::new(NurbsCurve::new(k, pts.to_vec(), None).unwrap())),
            range: [0.0, 1.0],
        }
    };
    let arc = |frame: Frame, a: f64, b: f64| FillSide::Curve {
        curve: Curve::Circle(Circle::new(frame, 1.0).unwrap()),
        range: [a, b],
    };
    let options = FillOptions {
        tolerance: 1e-7,
        angle: 0.01,
    };
    let key = OpKey(0x6669_6c6c);
    let cyl = Surface::Cylinder(Cylinder::new(Frame::WORLD, 1.0).unwrap());
    let sheet_key = OpKey(0x6669_6c6d);
    let (sheet, _) =
        ryukei::sheet::from_surface(sheet_key, &cyl, [[0.0, FRAC_PI_2], [0.0, 1.0]]).unwrap();
    let face = Name::derive(sheet_key, Role::Sheet(SheetRole::Face), &[]);
    let side = Name::derive(sheet_key, Role::Sheet(SheetRole::SideU1), &[face]);
    let boundaries = vec![
        vec![
            segment(p(0.0, 0.0, 0.0), p(1.0, 0.0, 0.0)),
            segment(p(1.0, 0.0, 0.0), p(1.0, 1.0, 0.0)),
            segment(p(1.0, 1.0, 0.0), p(0.0, 1.0, 0.0)),
            segment(p(0.0, 1.0, 0.0), p(0.0, 0.0, 0.0)),
        ],
        vec![
            arc(Frame::WORLD, 0.0, FRAC_PI_2),
            arc(
                Frame::from_axes(p(0.0, 2.0, 0.0), UnitVector3::X, UnitVector3::Y).unwrap(),
                PI,
                1.5 * PI,
            ),
            segment(p(0.0, 2.0, -1.0), p(1.0, 1.0, -1.0)),
            segment(p(1.0, 1.0, -1.0), p(1.0, 0.0, 0.0)),
        ],
        vec![
            FillSide::Edge {
                body: &sheet,
                edge: side,
                tangent: true,
            },
            bezier(&[p(0.0, 1.0, 1.0), p(-0.5, 1.0, 1.0), p(-1.0, 0.5, 1.0)]),
            bezier(&[p(-1.0, 0.5, 1.0), p(-1.2, 0.1, 0.5), p(-1.0, 0.5, 0.0)]),
            bezier(&[p(-1.0, 0.5, 0.0), p(-0.5, 1.0, 0.0), p(0.0, 1.0, 0.0)]),
        ],
        vec![
            bezier(&[p(0.0, 0.0, 0.0), p(1.0, 0.0, 0.4), p(2.0, 0.0, 0.0)]),
            segment(p(2.0, 0.0, 0.0), p(0.0, 1.0, 0.0)),
            segment(p(0.0, 1.0, 0.0), p(0.0, 0.0, 0.0)),
        ],
    ];
    for sides in boundaries {
        let (b, j, report) = fill(key, &FillBoundary { sides }, &options).unwrap();
        hash_body(&mut s, &b, &j);
        for d in &report.deviations {
            s.f64(*d);
        }
        for a in report.angles.iter().chain([&report.inner]) {
            s.f64(a.unwrap_or(-1.0));
        }
    }
}

/// Booleans on tolerant bodies (design 299, plan 14.A): the probe's box
/// and cylinder with edges 1e-5 m off and kept tolerant, drilled across
/// an edge, slotted and united with a flush block.
fn tolerant_booleans_section(golden: &mut Golden) {
    use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
    use ryukei_testkit::tolerant_bytes::tolerant_with;
    let mut s = golden.section("tolerant_booleans");
    let size = 0.01;
    let dir = |k: usize| {
        let v = [
            Vector3::new(1.0, 2.0, -1.0),
            Vector3::new(-2.0, 1.0, 1.0),
            Vector3::new(1.0, -1.0, 2.0),
            Vector3::new(2.0, 1.0, 1.0),
            Vector3::new(-1.0, -2.0, 1.0),
        ][k % 5];
        v * (1.0 / v.length())
    };
    let at = |x: f64, y: f64, z: f64| Rigid::translation(Vector3::new(x, y, z));
    let bx = primitive::block(OpKey(1), size, size, size, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let cyl = primitive::cylinder(OpKey(1), size / 2.0, size, &at(size / 2.0, size / 2.0, 0.0))
        .unwrap()
        .0;
    let rod = primitive::cylinder(
        OpKey(2),
        size / 5.0,
        3.0 * size,
        &at(size, size / 2.0, -size),
    )
    .unwrap()
    .0;
    let slot = primitive::block(
        OpKey(5),
        size / 5.0,
        2.0 * size,
        size / 2.0,
        &at(0.4 * size, -size / 2.0, size / 2.0),
    )
    .unwrap()
    .0;
    let flush = primitive::block(OpKey(6), size, size, size, &at(size / 2.0, 0.0, 0.0))
        .unwrap()
        .0;
    for target in [&bx, &cyl] {
        let t = tolerant_with(OpKey(9), target, 1e-5, dir, |v| dir(v + 2)).unwrap();
        for (op, tool) in [
            (BooleanOp::Subtract, &rod),
            (BooleanOp::Subtract, &slot),
            (BooleanOp::Unite, &flush),
        ] {
            let tools = [Tool {
                key: ToolKey(1),
                body: tool,
                place: Rigid::IDENTITY,
            }];
            let (b, j) = boolean(OpKey(41), op, &t, &tools).unwrap();
            hash_body(&mut s, &b, &j);
        }
    }
}

/// Blends on tolerant bodies (design 299, plan 14.B): the box and the
/// cylinder of `tolerant_booleans` with edges 1e-5 m off and kept
/// tolerant, the box's corner balled and its front top edge chamfered at
/// an angle, the cylinder's top rim filleted and chamfered (a cone).
fn tolerant_blends_section(golden: &mut Golden) {
    use ryukei::blend::{BlendKind, Chamfer, EdgeBlend, blend};
    use ryukei_testkit::tolerant_bytes::{tolerant_with, twin_blends};
    let mut s = golden.section("tolerant_blends");
    let size = 0.01;
    let dir = |k: usize| {
        let v = [
            Vector3::new(1.0, 2.0, -1.0),
            Vector3::new(-2.0, 1.0, 1.0),
            Vector3::new(1.0, -1.0, 2.0),
            Vector3::new(2.0, 1.0, 1.0),
            Vector3::new(-1.0, -2.0, 1.0),
        ][k % 5];
        v * (1.0 / v.length())
    };
    let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
    let mid = |b: &ryukei::topo::Body, e: ryukei::topo::EdgeId| {
        let x = b.edge(e).unwrap();
        b.curve(x.curve)
            .unwrap()
            .point(0.5 * (x.interval[0] + x.interval[1]))
    };
    let bx = primitive::block(OpKey(1), size, size, size, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let cyl = primitive::cylinder(
        OpKey(1),
        size / 2.0,
        size,
        &Rigid::translation(Vector3::new(size / 2.0, size / 2.0, 0.0)),
    )
    .unwrap()
    .0;
    let corner = |p: Point3| [p.x, p.y, p.z].iter().filter(|c| near(**c, size)).count() == 2;
    let front_top = |p: Point3| near(p.y, 0.0) && near(p.z, size);
    let top = |p: Point3| near(p.z, size);
    let plane_of = |b: &ryukei::topo::Body, e: ryukei::topo::EdgeId| {
        b.edge_fins(e)
            .map(|f| b.loop_(b.fin(f).unwrap().loop_).unwrap().face)
            .find(|&f| {
                matches!(
                    b.surface(b.face(f).unwrap().surface),
                    Some(Surface::Plane(_))
                )
            })
            .map(|f| b.face(f).unwrap().name)
            .unwrap()
    };
    let fillet = BlendKind::Fillet { radius: size / 5.0 };
    let chamfer = BlendKind::Chamfer(Chamfer::Equal {
        distance: size / 5.0,
    });
    // A body, the edges to blend by where their middles lie, and how
    // (none: a chamfer at 0.6 rad to the edge's planar face).
    type Case<'a> = (
        &'a ryukei::topo::Body,
        &'a dyn Fn(Point3) -> bool,
        Option<BlendKind>,
    );
    let cases: [Case; 4] = [
        (&bx, &corner, Some(fillet)),
        (&bx, &front_top, None),
        (&cyl, &top, Some(fillet)),
        (&cyl, &top, Some(chamfer)),
    ];
    for (exact, pick, kind) in cases {
        let ours: Vec<EdgeBlend> = exact
            .edges()
            .filter(|&e| pick(mid(exact, e)))
            .map(|e| EdgeBlend {
                edge: exact.edge(e).unwrap().name,
                kind: kind.unwrap_or(BlendKind::Chamfer(Chamfer::DistanceAngle {
                    distance: size / 5.0,
                    angle: 0.6,
                    face: plane_of(exact, e),
                })),
            })
            .collect();
        let t = tolerant_with(OpKey(9), exact, 1e-5, dir, |v| dir(v + 2)).unwrap();
        let theirs = twin_blends(exact, &ours, &t).unwrap();
        let (b, j) = blend(OpKey(41), &t, &theirs).unwrap();
        hash_body(&mut s, &b, &j);
    }
}

/// Sheets (design 295, plan 12.A): a block less its top, its top alone,
/// every face of it as a closed sheet and a cylinder's side, each with
/// its journal, mesh and round trip through the codec, the block's three
/// with their areas; and the block's top killed by KFL and made again by
/// MFL.
fn sheets_section(golden: &mut Golden) {
    use ryukei::measure::{Entity, Properties, properties};
    use ryukei::name::{FaceRole, Name, Role};
    use ryukei::sheet::{extract, remove};
    let mut s = golden.section("sheets");
    let key = OpKey(0x7368_6565);
    let face = |r: FaceRole| Name::derive(key, Role::Face(r), &[]);
    let (b, _) = primitive::block(key, 1.0, 0.6, 0.4, &Rigid::IDENTITY).unwrap();
    let (c, _) = primitive::cylinder(key, 0.3, 0.5, &Rigid::IDENTITY).unwrap();
    let k = OpKey(0x7368_6566);
    let sheets = [
        remove(k, &b, &[face(FaceRole::PlusZ)]).unwrap(),
        extract(k, &b, &[face(FaceRole::PlusZ)]).unwrap(),
        remove(k, &b, &[]).unwrap(),
        remove(k, &c, &[face(FaceRole::Top), face(FaceRole::Bottom)]).unwrap(),
    ];
    for (i, (sheet, journal)) in sheets.iter().enumerate() {
        hash_body(&mut s, sheet, journal);
        let back = ryukei::codec::decode_body(&ryukei::codec::encode_body(sheet)).unwrap();
        s.str(&back.dump());
        // A curved face's certified area costs tens of seconds in a debug
        // build: the cylinder's is left to the tests.
        if i < 3 {
            let Properties::Sheet { area } = properties(sheet, Entity::Body).unwrap() else {
                panic!("a sheet's properties");
            };
            s.f64(area.value());
            s.f64(area.bound());
        }
    }
    let mut open = b.clone();
    let shell = open.shells().next().unwrap();
    ryukei::euler::mvsr(&mut open, shell).unwrap();
    let Some(ryukei::topo::EntityId::Face(top)) = open.by_name(face(FaceRole::PlusZ)) else {
        panic!("the top");
    };
    let (surface, sense) = {
        let f = open.face(top).unwrap();
        (f.surface, f.sense)
    };
    let (killed, j1) = ryukei::euler::kfl(&mut open, top).unwrap();
    s.str(&open.dump());
    let fin = open.edge(killed.laminar[0]).unwrap().fin;
    let (_, j2) = ryukei::euler::mfl(&mut open, OpKey(0x7368_6567), fin, surface, sense).unwrap();
    s.str(&open.dump());
    for j in [&j1, &j2] {
        s.u64(j.events().len() as u64);
    }
}

/// Sewing (design 295, plan 12.C): a block's faces, each a sheet moved
/// apart by a fraction of the tolerance, sewn back into the block, into a
/// closed sheet, and five of them into an open box; a cylinder's faces
/// sewn back along its closed edges. Each body with its mesh, and each
/// journal's events.
fn sewing_section(golden: &mut Golden) {
    use ryukei::heal::{SewOptions, sew};
    use ryukei::sheet::extract;
    let mut s = golden.section("sewing");
    let key = OpKey(0x7365_7769);
    let place = Rigid::rotation(Vector3::new(1.0, 2.0, 0.5).normalize().unwrap(), 0.7);
    let (b, _) = primitive::block(key, 1.0, 0.6, 0.4, &place).unwrap();
    let (c, _) = primitive::cylinder(key, 0.3, 0.5, &place).unwrap();
    let faces = |body: &ryukei::topo::Body| -> Vec<ryukei::topo::Body> {
        body.faces()
            .enumerate()
            .map(|(k, f)| {
                let sheet = extract(key, body, &[body.face(f).unwrap().name]).unwrap().0;
                let dir = Vector3::new((k * 7 % 5) as f64 - 2.0, (k * 3 % 5) as f64 - 2.0, 1.0)
                    .normalize()
                    .unwrap();
                sheet
                    .transformed(&Rigid::translation(dir.get() * 3e-7))
                    .unwrap()
            })
            .collect()
    };
    let (bf, cf) = (faces(&b), faces(&c));
    let closed = SewOptions {
        solid: false,
        ..SewOptions::default()
    };
    let cases: [(&[ryukei::topo::Body], SewOptions); 4] = [
        (&bf, SewOptions::default()),
        (&bf, closed),
        (&bf[1..], SewOptions::default()),
        (&cf, SewOptions::default()),
    ];
    for (sheets, options) in cases {
        let (bodies, journal) = sew(OpKey(0x7365_7770), sheets, &options).unwrap();
        s.u64(bodies.len() as u64);
        for body in &bodies {
            s.str(&body.dump());
            hash_mesh(
                &mut s,
                &tessellate(body, &MeshParams::new(2e-2, 0.5)).unwrap(),
            );
        }
        for e in journal.events() {
            s.str(&format!("{e:?}"));
        }
    }
}

/// Booleans on sheets (design 295, plan 12.D): a square sheet trimmed by
/// a block both ways, a sheet drilled by a cylinder, a box divided by a
/// plane sheet, and a box divided by a ball's closed skin. Each body
/// with its mesh, and each journal's events.
fn sheet_booleans_section(golden: &mut Golden) {
    use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean, divide};
    use ryukei::geom::{Frame, Plane, Surface};
    use ryukei::sheet::{from_surface, remove};
    let mut s = golden.section("sheet_booleans");
    let key = OpKey(0x7362_6f6f);
    let flat = |z: f64, [x0, x1]: [f64; 2], [y0, y1]: [f64; 2]| {
        let frame = Frame::WORLD.transformed(&Rigid::translation(Vector3::new(0.0, 0.0, z)));
        from_surface(
            key,
            &Surface::Plane(Plane::new(frame)),
            [[x0, x1], [y0, y1]],
        )
        .unwrap()
        .0
    };
    let tool = |body| Tool {
        key: ToolKey(0x7362_6f70),
        body,
        place: Rigid::IDENTITY,
    };
    let block = primitive::block(key, 2.0, 2.0, 1.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let rod = primitive::cylinder(
        key,
        0.5,
        3.0,
        &Rigid::translation(Vector3::new(1.0, 1.0, -1.0)),
    )
    .unwrap()
    .0;
    let square = flat(0.5, [-1.0, 3.0], [-1.0, 3.0]);
    let op = OpKey(0x7362_6f71);
    for (target, t, how) in [
        (&square, &block, BooleanOp::Intersect),
        (&square, &block, BooleanOp::Subtract),
        (&square, &rod, BooleanOp::Subtract),
    ] {
        let (body, journal) = boolean(op, how, target, &[tool(t)]).unwrap();
        hash_body(&mut s, &body, &journal);
    }
    let ball = primitive::sphere(key, 0.6, &Rigid::translation(Vector3::new(1.0, 1.0, 0.5)))
        .unwrap()
        .0;
    let skin = remove(key, &ball, &[]).unwrap().0;
    let cube = primitive::block(
        key,
        2.0,
        2.0,
        2.0,
        &Rigid::translation(Vector3::new(0.0, 0.0, -0.5)),
    )
    .unwrap()
    .0;
    for t in [&square, &skin] {
        let (d, journal) = divide(op, &cube, &[tool(t)]).unwrap();
        for list in [&d.front, &d.back, &d.apart] {
            s.u64(list.len() as u64);
            for body in list {
                s.str(&body.dump());
                hash_mesh(
                    &mut s,
                    &tessellate(body, &MeshParams::new(2e-2, 0.5)).unwrap(),
                );
            }
        }
        for e in journal.events() {
            s.str(&format!("{e:?}"));
        }
    }
}

/// What a fixed set of long calls spends, on one thread and four: work
/// units are counts, so every platform must give the same.
fn work_section(golden: &mut Golden) {
    use ryukei::work::Work;
    let mut s = golden.section("work");
    let calls = || {
        let mut out = Vec::new();
        let (cube, _) = primitive::block(OpKey(1), 0.01, 0.01, 0.01, &Rigid::IDENTITY).unwrap();
        let (rod, _) = primitive::cylinder(
            OpKey(2),
            0.0015,
            0.02,
            &Rigid::translation(Vector3::new(0.005, 0.005, -0.005)),
        )
        .unwrap();
        let tool = ryukei::boolean::Tool {
            key: ryukei::boolean::ToolKey(1),
            body: &rod,
            place: Rigid::IDENTITY,
        };
        let w = Work::unlimited();
        let (drilled, _) = ryukei::boolean::boolean_with(
            OpKey(3),
            ryukei::boolean::BooleanOp::Subtract,
            &cube,
            &[tool],
            &w,
        )
        .unwrap();
        out.push(w.spent());
        let w = Work::unlimited();
        ryukei::check::check_intersections_with(&drilled, &w).unwrap();
        out.push(w.spent());
        let w = Work::unlimited();
        tessellate_with(&drilled, &MeshParams::new(1e-5, 0.3), &w).unwrap();
        out.push(w.spent());
        let shape = ryukei::heal::seamed(&drilled, 1e-7).unwrap();
        let w = Work::unlimited();
        ryukei::heal::heal_with(OpKey(7), &shape, &Default::default(), &w).unwrap();
        out.push(w.spent());
        let edge = cube.edges().next().unwrap();
        let blends = [ryukei::blend::EdgeBlend {
            edge: cube.edge(edge).unwrap().name,
            kind: ryukei::blend::BlendKind::Fillet { radius: 0.002 },
        }];
        let w = Work::unlimited();
        ryukei::blend::blend_with(OpKey(5), &cube, &blends, &w).unwrap();
        out.push(w.spent());
        out
    };
    let one = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .unwrap()
        .install(calls);
    let four = rayon::ThreadPoolBuilder::new()
        .num_threads(4)
        .build()
        .unwrap()
        .install(calls);
    assert_eq!(one, four, "work units depend on the thread count");
    for x in one {
        s.u64(x);
    }
}

/// Swept and bounded sheets (design 295, plan 12.B): bounded surfaces (a
/// cylinder's strip, a sphere's lune, a cone from its apex), a planar
/// face with a hole, a zigzag chain extruded beside a square loop as a
/// surface, a chain turned whole into a dome and in part, a post carried
/// round a bend, and two lines lofted; each with its journal and mesh.
fn swept_sheets_section(golden: &mut Golden) {
    use core::f64::consts::{FRAC_PI_2, PI, TAU};
    use ryukei::sheet::from_surface;
    use ryukei::sweep::{
        AlongOptions, Chain, ChainKey, LoftOptions, Path, PathSegment, along, loft, planar,
    };
    let mut s = golden.section("swept_sheets");
    let key = OpKey(0x7377_6570);
    let line = |k: u128, a: (f64, f64), b: (f64, f64)| {
        let (a, b) = (Point2::new(a.0, a.1), Point2::new(b.0, b.1));
        Segment {
            key: SegmentKey(k),
            curve: Curve2::Line2(Line2::through(a, b).unwrap()),
            t0: 0.0,
            t1: a.distance(b),
        }
    };
    let chain = |k: u128, first: u128, pts: &[(f64, f64)]| Chain {
        key: ChainKey(k),
        segments: (0..pts.len() - 1)
            .map(|i| line(first + i as u128, pts[i], pts[i + 1]))
            .collect(),
    };
    let square = |k: u128, first: u128, (x, y): (f64, f64), w: f64| {
        let pts = [(x, y), (x + w, y), (x + w, y + w), (x, y + w)];
        Loop {
            key: LoopKey(k),
            segments: (0..4)
                .map(|i| line(first + i as u128, pts[i], pts[(i + 1) % 4]))
                .collect(),
        }
    };
    let surface = |frame: Frame, loops: Vec<Loop>, chains: Vec<Chain>| {
        ValidProfile::surface(Profile { frame, loops }, chains).unwrap()
    };
    let up = Vector3::new(0.0, 0.0, 1.0);
    let x = Vector3::new(1.0, 0.0, 0.0);
    // The profile plane holding the z axis: `x` is x, `y` is z.
    let upright = Frame::new(Point3::ORIGIN, Vector3::new(0.0, -1.0, 0.0), x).unwrap();
    let z_axis = Axis::new(Point3::ORIGIN, up).unwrap();
    let cyl = Surface::Cylinder(Cylinder::new(Frame::WORLD, 0.5).unwrap());
    let ball = Surface::Sphere(Sphere::new(Frame::WORLD, 1.0).unwrap());
    let cone = Cone::new(Frame::WORLD, 0.5, 0.4).unwrap();
    let apex = cone.apex_v();
    let f2 = Frame2::new(Point2::ORIGIN, Vector2::new(1.0, 0.0), true).unwrap();
    let quarter = Chain {
        key: ChainKey(5),
        segments: vec![Segment {
            key: SegmentKey(50),
            curve: Curve2::Circle2(Circle2::new(f2, 1.0).unwrap()),
            t0: 0.0,
            t1: FRAC_PI_2,
        }],
    };
    let holed = ValidProfile::new(Profile {
        frame: Frame::WORLD,
        loops: vec![
            square(1, 10, (0.0, 0.0), 1.0),
            square(2, 20, (0.25, 0.25), 0.5),
        ],
    })
    .unwrap();
    let zig = chain(3, 30, &[(2.0, 0.0), (3.0, 0.0), (3.0, 1.0), (4.0, 1.0)]);
    let beside = surface(
        Frame::WORLD,
        vec![square(1, 10, (0.0, 0.0), 1.0)],
        vec![zig],
    );
    let slant = surface(
        upright,
        vec![],
        vec![chain(4, 40, &[(1.0, 0.0), (0.0, 1.0)])],
    );
    let across = Frame::new(Point3::ORIGIN, x, Vector3::new(0.0, 1.0, 0.0)).unwrap();
    let post = surface(
        across,
        vec![],
        vec![chain(6, 60, &[(0.0, -0.1), (0.0, 0.1)])],
    );
    let bend = Frame::new(Point3::new(2.0, 1.0, 0.0), up, x).unwrap();
    let path = Path {
        segments: vec![
            PathSegment {
                key: SegmentKey(1),
                curve: Curve::Line(Line::new(Point3::ORIGIN, x).unwrap()),
                range: [0.0, 2.0],
            },
            PathSegment {
                key: SegmentKey(2),
                curve: Curve::Circle(Circle::new(bend, 1.0).unwrap()),
                range: [-FRAC_PI_2, 0.0],
            },
        ],
    };
    let lifted = Frame::new(Point3::new(0.0, 0.0, 1.0), up, x).unwrap();
    let sections = [
        surface(
            Frame::WORLD,
            vec![],
            vec![chain(7, 70, &[(0.0, 0.0), (1.0, 0.0)])],
        ),
        surface(
            lifted,
            vec![],
            vec![chain(7, 80, &[(0.0, 0.2), (1.0, 0.0)])],
        ),
    ];
    let sheets = [
        from_surface(key, &cyl, [[0.5, 2.0], [0.0, 1.0]]).unwrap(),
        from_surface(key, &ball, [[0.0, PI], [-FRAC_PI_2, FRAC_PI_2]]).unwrap(),
        from_surface(key, &Surface::Cone(cone), [[0.0, TAU], [apex, 1.0]]).unwrap(),
        planar(key, &holed).unwrap(),
        extrude(key, &beside, up, 0.0, 2.0).unwrap(),
        revolve(
            key,
            &surface(upright, vec![], vec![quarter]),
            z_axis,
            0.0,
            TAU,
        )
        .unwrap(),
        revolve(key, &slant, z_axis, 0.0, FRAC_PI_2).unwrap(),
        along(key, &post, &path, &AlongOptions::default()).unwrap(),
        loft(key, &sections, &LoftOptions::default()).unwrap(),
    ];
    for (sheet, journal) in &sheets {
        hash_body(&mut s, sheet, journal);
    }
}

/// ryukei 18.A's crossing certificate (#303, #698): NURBS prisms whose
/// sides cross along an isoline edge, at 90° and 10°, checked: their
/// faults and the units the check spends. Their traces settle, so this
/// guards that the certificate, which runs only where a pair was
/// `CannotCheck`, moves nothing that settled before.
fn crossing_beside_section(golden: &mut Golden) {
    use ryukei::work::Work;
    let mut s = golden.section("crossing_beside");
    for deg in [90.0f64, 10.0] {
        let b = ryukei_testkit::nurbs::isoline_wedge(deg * core::f64::consts::PI / 180.0);
        let w = Work::unlimited();
        let faults = ryukei::check::check_intersections_with(&b, &w).unwrap();
        s.u64(faults.len() as u64);
        s.u64(w.spent());
    }
}

/// ryukei 18.B's flat pieces (#585): the flat-span twin healed as one
/// solid and self-united (its self-union splits the span off) and united
/// as a boolean, each result's body, created names and mesh.
fn flat_pieces_section(golden: &mut Golden) {
    use ryukei::boolean::{BooleanOp, Tool, boolean};
    use ryukei::geom::Rigid;
    use ryukei::heal::{HealOptions, heal, seamed};
    use ryukei::name::ToolKey;
    use ryukei_testkit::crossing::{joined, one_solid};
    let mut s = golden.section("flat_pieces");
    let (prism, slab) = ryukei_testkit::nurbs::flat_span_twin();
    let shape = |b: &ryukei::topo::Body| seamed(b, 1e-7).unwrap();
    let sh = one_solid(joined(&shape(&prism), &shape(&slab)));
    let (h, _, _) = heal(OpKey(7), &sh, &HealOptions::default()).unwrap();
    let (u, j) = ryukei::repair::self_union(OpKey(9), &h).unwrap();
    hash_body(&mut s, &u, &j);
    let (u, j) = boolean(
        OpKey(51),
        BooleanOp::Unite,
        &prism,
        &[Tool {
            key: ToolKey(1),
            body: &slab,
            place: Rigid::IDENTITY,
        }],
    )
    .unwrap();
    hash_body(&mut s, &u, &j);
}

/// ryukei 18.C's known seams (#652): a block whose vertical edge is
/// rounded (0.1) and whose top edges beside the round are filleted
/// (0.01) with the round's top edge, the tangent chain they make, the
/// small fillets deleted. The delete's region holds the round
/// and the two sides it is tangent to, so its re-trim records their seams
/// and builds through the seamed table. The result's body, created names
/// and mesh, or the refusal's bytes.
fn known_seams_section(golden: &mut Golden) {
    use ryukei::blend::{BlendKind, EdgeBlend, blend};
    use ryukei::name::{FaceRole, Name, Role};
    use ryukei::topo::{Body, EntityId, FaceId};
    use ryukei::tweak::{DeleteBlends, RecogniseOptions, delete_blends};
    let mut s = golden.section("known_seams");
    let key = OpKey(0x18c9);
    let (b0, _) = primitive::block(key, 1.0, 0.6, 0.4, &Rigid::IDENTITY).unwrap();
    let face = |b: &Body, r: FaceRole| match b.by_name(Name::derive(key, Role::Face(r), &[])) {
        Some(EntityId::Face(f)) => f,
        _ => panic!("no face {r:?}"),
    };
    let shared = |b: &Body, x: FaceId, y: FaceId| {
        let e = b
            .edges()
            .find(|&e| {
                let fs: Vec<FaceId> = b
                    .edge_fins(e)
                    .map(|fin| b.loop_(b.fin(fin).unwrap().loop_).unwrap().face)
                    .collect();
                fs.contains(&x) && fs.contains(&y)
            })
            .unwrap();
        b.edge(e).unwrap().name
    };
    let fillet = |edge, radius| EdgeBlend {
        edge,
        kind: BlendKind::Fillet { radius },
    };
    let round = shared(&b0, face(&b0, FaceRole::PlusX), face(&b0, FaceRole::PlusY));
    let (b1, _) = blend(OpKey(0x18ca), &b0, &[fillet(round, 0.1)]).unwrap();
    let top = face(&b1, FaceRole::PlusZ);
    // The round carries the top edges' tangent chain round the corner, so
    // the chain is filleted whole: beside +X, along the round, beside +Y.
    let others = [
        FaceRole::PlusZ,
        FaceRole::MinusX,
        FaceRole::MinusY,
        FaceRole::MinusZ,
        FaceRole::PlusX,
        FaceRole::PlusY,
    ];
    let round_face = b1
        .faces()
        .find(|&f| others.iter().all(|&r| face(&b1, r) != f))
        .unwrap();
    let edges = [
        shared(&b1, top, face(&b1, FaceRole::PlusX)),
        shared(&b1, top, round_face),
        shared(&b1, top, face(&b1, FaceRole::PlusY)),
    ];
    let (b2, _) = blend(OpKey(0x18cb), &b1, &edges.map(|e| fillet(e, 0.01))).unwrap();
    let spec = DeleteBlends {
        max_size: Some(0.02),
        faces: Vec::new(),
        options: RecogniseOptions::default(),
    };
    match delete_blends(OpKey(0x18cc), &b2, &spec) {
        Ok((o, j)) => hash_body(&mut s, &o, &j),
        Err(e) => {
            for byte in format!("{e:?}").bytes() {
                s.u64(u64::from(byte));
            }
        }
    }
}

/// ryukei 19.A's held seams (design 642, #652): the bent rod with its
/// start rim filleted (`ryukei_testkit::held_seams`), the rim deleted.
/// The run, carried past the bend, crosses the bend's torus, which stays
/// outside the region: a frontier seam with fixed ends, met along it once
/// the run stops there (an iso stop). The result's body, created names
/// and mesh, or the refusal's bytes.
fn held_seams_section(golden: &mut Golden) {
    use ryukei::tweak::delete_blends;
    use ryukei_testkit::held_seams::{bent_rod, spec};
    let mut s = golden.section("held_seams");
    match delete_blends(OpKey(0x19a0), &bent_rod(), &spec()) {
        Ok((o, j)) => hash_body(&mut s, &o, &j),
        Err(e) => {
            for byte in format!("{e:?}").bytes() {
                s.u64(u64::from(byte));
            }
        }
    }
}

/// ryukei 20.B's near boxes (design 669): the bar drilled from both ends
/// (`ryukei_testkit::near_boxes`), both floor fillets and the channel
/// between them deleted, one set. Over rung 0's box the walls cross at the
/// bar's middle and the first build refuses `Uncertain`; the narrowed
/// build carries each over its near box and builds. The result's body,
/// created names and mesh, or the refusal's bytes.
fn near_boxes_section(golden: &mut Golden) {
    use ryukei::tweak::delete_faces;
    use ryukei_testkit::near_boxes::{drilled, spec};
    let mut s = golden.section("near_boxes");
    let d = drilled();
    match delete_faces(OpKey(0x20b5), &d, &spec(&d)) {
        Ok((o, j)) => hash_body(&mut s, &o, &j),
        Err(e) => {
            for byte in format!("{e:?}").bytes() {
                s.u64(u64::from(byte));
            }
        }
    }
}

/// ryukei 21.A's pinned faces (design 683): the rounded, slotted block
/// (`ryukei_testkit::pinned_faces`), the slot's far end deleted. The slot
/// runs out through the round and the +x side, which the ladder's rings
/// bring in touching no change; the narrowed build pins both, and they
/// are cut and never met. The result's body, created names and mesh, or
/// the refusal's bytes.
fn pinned_faces_section(golden: &mut Golden) {
    use ryukei::tweak::delete_faces;
    use ryukei_testkit::pinned_faces::{slotted, spec};
    let mut s = golden.section("pinned_faces");
    let b = slotted();
    match delete_faces(OpKey(0x21a5), &b, &spec(&b)) {
        Ok((o, j)) => hash_body(&mut s, &o, &j),
        Err(e) => {
            for byte in format!("{e:?}").bytes() {
                s.u64(u64::from(byte));
            }
        }
    }
}

/// ryukei 22.A's room for clipped faces (design 724): the near_room twin
/// (`ryukei_testkit::near_room`), the slot's far end deleted. In rung 3's
/// narrowed build the walk is clipped at the top; given room for the top
/// and walls, then for the floor, the slot runs out through the pinned
/// round and side. The result's body, created names and mesh, or the
/// refusal's bytes.
fn near_room_section(golden: &mut Golden) {
    use ryukei::tweak::delete_faces;
    use ryukei_testkit::near_room::{slotted, spec};
    let mut s = golden.section("near_room");
    let b = slotted();
    match delete_faces(OpKey(0x22a5), &b, &spec(&b)) {
        Ok((o, j)) => hash_body(&mut s, &o, &j),
        Err(e) => {
            for byte in format!("{e:?}").bytes() {
                s.u64(u64::from(byte));
            }
        }
    }
}

/// ryukei 22.C's slit seeds (design 724): the slit_seeds twin
/// (`ryukei_testkit::slit_seeds`), two of its corner's three fillets
/// deleted. The ball's one piece is its working sphere slit by its held
/// seam with the kept fillet; its shortcut seed yields in the seed retry,
/// the fillet runs out to the corner and the ball is deleted. The
/// result's body, created names and mesh, or the refusal's bytes.
fn slit_seeds_section(golden: &mut Golden) {
    use ryukei::tweak::delete_faces;
    use ryukei_testkit::slit_seeds::{rounded, spec};
    let mut s = golden.section("slit_seeds");
    let b = rounded();
    match delete_faces(OpKey(0x22c5), &b, &spec(&b)) {
        Ok((o, j)) => hash_body(&mut s, &o, &j),
        Err(e) => {
            for byte in format!("{e:?}").bytes() {
                s.u64(u64::from(byte));
            }
        }
    }
}

/// ryukei 22.D's ruled closed form (design 724): the ruled_pin twin
/// (`ryukei_testkit::ruled_pin`), the pin cut from the bore whose wall it
/// grazes. The result's body, created names and mesh, or the refusal's
/// bytes.
fn ruled_pin_section(golden: &mut Golden) {
    use ryukei_testkit::ruled_pin::{BITE, bored, cut, pin};
    let mut s = golden.section("ruled_pin");
    match cut(&bored(BITE), &pin()) {
        Ok((o, j)) => hash_body(&mut s, &o, &j),
        Err(e) => {
            for byte in format!("{e:?}").bytes() {
                s.u64(u64::from(byte));
            }
        }
    }
}

/// ryukei 23.A's released pins (design 919): the released_pin twin
/// (`ryukei_testkit::released_pin`), the slot's far end deleted. In rung
/// 3's narrowed build the walk fails at the pinned start plane; built
/// again with the plane released, its walk fails there too (census VIII,
/// #658), so the delete refuses. The result's body, created names and
/// mesh, or the refusal's bytes; then the units spent, which hold the
/// released build.
fn released_pin_section(golden: &mut Golden) {
    use ryukei::tweak::delete_faces_with;
    use ryukei::work::Work;
    use ryukei_testkit::released_pin::{slotted, spec};
    let mut s = golden.section("released_pin");
    let b = slotted();
    let w = Work::unlimited();
    match delete_faces_with(OpKey(0x23a5), &b, &spec(&b), &w) {
        Ok((o, j)) => hash_body(&mut s, &o, &j),
        Err(e) => {
            for byte in format!("{e:?}").bytes() {
                s.u64(u64::from(byte));
            }
        }
    }
    s.u64(w.spent());
}

/// ryukei 23.C's partial deletes (design 919): the partial_deletes twin
/// (`ryukei_testkit::partial_deletes`) deleted partially: the result's
/// body, created names and mesh, then each kept unit's faces and cause,
/// or the refusal's bytes; then the units spent.
fn partial_deletes_section(golden: &mut Golden) {
    use ryukei::tweak::{DeleteBlends, delete_blends_partial_with};
    use ryukei::work::Work;
    use ryukei_testkit::partial_deletes::{MAX_SIZE, body};
    let mut s = golden.section("partial_deletes");
    let b = body();
    let spec = DeleteBlends {
        max_size: Some(MAX_SIZE),
        ..Default::default()
    };
    let w = Work::unlimited();
    match delete_blends_partial_with(OpKey(0x23cb), &b, &spec, &w) {
        Ok((o, j, r)) => {
            hash_body(&mut s, &o, &j);
            for k in &r.kept {
                for f in &k.unit.faces {
                    s.u64((f.to_u128() >> 64) as u64);
                }
                for byte in format!("{:?}", k.cause).bytes() {
                    s.u64(u64::from(byte));
                }
            }
        }
        Err(e) => {
            for byte in format!("{e:?}").bytes() {
                s.u64(u64::from(byte));
            }
        }
    }
    s.u64(w.spent());
}

/// The golden file every section's line is in.
const GOLDEN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden/determinism.txt");

/// One test per section (`section::<name>`), each checking only its own
/// line of the golden file, so no one test runs long and they run in
/// parallel (issue #441); `section::listed` keeps the file to these
/// sections. `UPDATE_GOLDEN=1` rewrites each test's line in place.
macro_rules! sections {
    ($($name:ident => $section:ident),* $(,)?) => {
        mod section {
            $(
                #[test]
                fn $name() {
                    let mut golden = ryukei_testkit::Golden::new(super::GOLDEN);
                    super::$section(&mut golden);
                    golden.finish_part();
                }
            )*

            #[test]
            fn listed() {
                ryukei_testkit::Golden::check_names(super::GOLDEN, &[$(stringify!($name)),*]);
            }
        }
    };
}

sections! {
    math => math_section,
    geom => geom_section,
    predicates => predicates_section,
    interval => interval_section,
    analytic => analytic_section,
    derivatives => derivatives_section,
    ellipse => ellipse_section,
    conversion => conversion_section,
    projection => projection_section,
    pcurves => pcurves_section,
    nurbs_bodies => nurbs_bodies_section,
    primitives => primitives_section,
    euler => euler_section,
    meshes => meshes_section,
    sweeps => sweeps_section,
    text => text_section,
    sweeps_along => sweeps_along_section,
    lofts => lofts_section,
    intersections => intersections_section,
    general => general_section,
    booleans => booleans_section,
    pipes => pipes_section,
    blends => blends_section,
    fillet_fixes => fillet_fixes_section,
    fillet_runs => fillet_runs_section,
    fillet_ends => fillet_ends_section,
    fillet_trims => fillet_trims_section,
    fillet_pipe_bands => fillet_pipe_bands_section,
    fillets_at_the_arcs_radius => fillets_at_the_arcs_radius_section,
    corners => corners_section,
    blend_booleans => blend_booleans_section,
    heal => heal_section,
    reference => reference_section,
    strips => strips_section,
    mirror => mirror_section,
    codec => codec_section,
    general_booleans => general_booleans_section,
    measure => measure_section,
    extent => extent_section,
    farthest => farthest_section,
    thin => thin_section,
    curve_length => curve_length_section,
    helix => helix_section,
    path_check => path_check_section,
    offsets => offsets_section,
    spline_blends => spline_blends_section,
    sweep_offsets => sweep_offsets_section,
    offset_bodies => offset_bodies_section,
    shells => shells_section,
    work => work_section,
    tolerant_booleans => tolerant_booleans_section,
    tolerant_blends => tolerant_blends_section,
    sheets => sheets_section,
    swept_sheets => swept_sheets_section,
    sewing => sewing_section,
    sheet_booleans => sheet_booleans_section,
    thicken => thicken_section,
    sheet_blends => sheet_blends_section,
    fill => fill_section,
    nurbs_race => nurbs_race_section,
    self_union => self_union_section,
    global_offsets => global_offsets_section,
    sheet_metal => sheet_metal_section,
    bend_ends => bend_ends_section,
    forms => forms_section,
    louvres_and_collars => louvres_and_collars_section,
    beads_and_offsets => beads_and_offsets_section,
    open_ends => open_ends_section,
    bead_ends => bead_ends_section,
    flat_patterns => flat_patterns_section,
    bent => bent_section,
    silhouettes => silhouettes_section,
    hidden_lines => hidden_lines_section,
    section_views => section_views_section,
    tweaks => tweaks_section,
    drafts => drafts_section,
    retrim => retrim_section,
    delete_faces => delete_faces_section,
    blend_recognition => blend_recognition_section,
    inverted_offsets => inverted_offsets_section,
    cusp_images => cusp_images_section,
    closed_silhouettes => closed_silhouettes_section,
    crossing_beside => crossing_beside_section,
    flat_pieces => flat_pieces_section,
    known_seams => known_seams_section,
    held_seams => held_seams_section,
    near_boxes => near_boxes_section,
    pinned_faces => pinned_faces_section,
    near_room => near_room_section,
    slit_seeds => slit_seeds_section,
    ruled_pin => ruled_pin_section,
    released_pin => released_pin_section,
    partial_deletes => partial_deletes_section,
    folding_fills => folding_fills_section,
    pole_offsets => pole_offsets_section,
    fold_offsets => fold_offsets_section,
}

/// Offsets past their focal surfaces (design 484, plan 17.A): a spline
/// tube offset past its axis (turned) through `Surface::offset_through`,
/// its points and normals; and an elliptic tube with its rims filleted
/// (pipes) shrunk globally past the fillets, whose pipes invert.
fn inverted_offsets_section(golden: &mut Golden) {
    use core::f64::consts::PI;
    use ryukei::blend::{BlendKind, EdgeBlend, blend};
    use ryukei::offset::{OffsetSpec, offset_body};
    let mut s = golden.section("inverted_offsets");
    let tube = Surface::Cylinder(Cylinder::new(Frame::WORLD, 0.7).unwrap());
    let (tube, _) = tube.to_nurbs([[0.0, PI], [-0.5, 0.5]]).unwrap();
    let base = Surface::Nurbs(std::sync::Arc::new(tube));
    let Some(Ok(made)) = base.offset_through(-0.8) else {
        panic!("an offset past its axis")
    };
    let Surface::Offset(o) = &made else {
        panic!("an offset")
    };
    s.u64(u64::from(o.turned()));
    let [ru, rv] = o.domain();
    for i in 1..8 {
        for k in 1..8 {
            let u = ru[0] + (ru[1] - ru[0]) * f64::from(i) / 8.0;
            let v = rv[0] + (rv[1] - rv[0]) * f64::from(k) / 8.0;
            let p = made.point(u, v);
            let n = made.normal(u, v).unwrap().get();
            for x in [p.x, p.y, p.z, n.x, n.y, n.z] {
                s.f64(x);
            }
        }
    }
    let key = OpKey(0x696e_7631);
    let f = Frame2::new(Point2::ORIGIN, Vector2::new(1.0, 0.0), true).unwrap();
    let profile = ValidProfile::new(Profile {
        frame: Frame::WORLD,
        loops: vec![Loop {
            key: LoopKey(1),
            segments: vec![Segment {
                key: SegmentKey(1),
                curve: Curve2::Ellipse2(Ellipse2::new(f, 1.0, 0.6).unwrap()),
                t0: 0.0,
                t1: 2.0 * PI,
            }],
        }],
    })
    .unwrap();
    let (tube, _) = extrude(key, &profile, Vector3::new(0.0, 0.0, 1.0), 0.0, 1.0).unwrap();
    let rims: Vec<EdgeBlend> = tube
        .edges()
        .filter(|&e| {
            matches!(
                tube.curve(tube.edge(e).unwrap().curve),
                Some(Curve::Ellipse(_))
            )
        })
        .map(|e| EdgeBlend {
            edge: tube.edge(e).unwrap().name,
            kind: BlendKind::Fillet { radius: 0.1 },
        })
        .collect();
    let (rounded, _) = blend(OpKey(0x696e_7632), &tube, &rims).unwrap();
    let spec = OffsetSpec {
        distance: -0.15,
        faces: Vec::new(),
    };
    let (o, j) = offset_body(OpKey(0x696e_7633), &rounded, &spec).unwrap();
    hash_body(&mut s, &o, &j);
}

/// Self-union (design 299, plan 14.C): two 4 m blocks crossing as one
/// solid's shells, united and with the second turned into a cavity; two
/// blocks stacked as one solid's shells; and an octahedron with a corner
/// pushed through its far side, repaired directly.
fn self_union_section(golden: &mut Golden) {
    use ryukei::heal::{HealOptions, heal, seamed};
    use ryukei::repair::self_union;
    use ryukei_testkit::crossing::{joined, one_solid, polyhedron, turn_shell};
    let mut s = golden.section("self_union");
    let block = |key: u128, x: f64, at: [f64; 3]| {
        primitive::block(
            OpKey(key),
            x,
            x,
            x,
            &Rigid::translation(Vector3::new(at[0], at[1], at[2])),
        )
        .unwrap()
        .0
    };
    let shape = |b: &ryukei::topo::Body| seamed(b, 1e-7).unwrap();
    let a = block(1, 4.0, [0.0; 3]);
    let b = block(2, 4.0, [2.0, 1.5, 1.3]);
    for turned in [false, true] {
        let mut sh = one_solid(joined(&shape(&a), &shape(&b)));
        if turned {
            turn_shell(&mut sh, 1);
        }
        let (h, j, _) = heal(OpKey(7), &sh, &HealOptions::default()).unwrap();
        hash_body(&mut s, &h, &j);
    }
    let lower = block(3, 1.0, [0.0; 3]);
    let upper = block(4, 1.0, [0.0, 0.0, 1.0]);
    let sh = one_solid(joined(&shape(&lower), &shape(&upper)));
    let (h, j, _) = heal(OpKey(7), &sh, &HealOptions::default()).unwrap();
    hash_body(&mut s, &h, &j);
    let p = [
        Point3::new(1.0, 0.0, 0.0),
        Point3::new(0.0, 1.0, 0.0),
        Point3::new(-1.0, 0.0, 0.0),
        Point3::new(0.0, -1.0, 0.0),
        Point3::new(0.9, 0.2, -1.6),
        Point3::new(0.0, 0.0, -1.0),
    ];
    let t = [
        [0, 1, 4],
        [1, 2, 4],
        [2, 3, 4],
        [3, 0, 4],
        [1, 0, 5],
        [2, 1, 5],
        [3, 2, 5],
        [0, 3, 5],
    ];
    let (h, _, _) = heal(OpKey(7), &polyhedron(&p, &t), &HealOptions::default()).unwrap();
    let (r, j) = self_union(OpKey(9), &h).unwrap();
    hash_body(&mut s, &r, &j);
}

/// The NURBS race's bodies (design 94, plan 8.F): the lofted block and
/// pins, the block less four pins poking through, less two standing flush
/// on its bottom, and less the pin whose side's band order once failed
/// (number 695).
fn nurbs_race_section(golden: &mut Golden) {
    use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
    use ryukei_testkit::nurbs_race;
    let mut s = golden.section("nurbs_race");
    let block = nurbs_race::block();
    let places = nurbs_race::places(nurbs_race::COLS * nurbs_race::ROWS);
    for (pin, at) in [
        (nurbs_race::clear_pin(), &places[..4]),
        (nurbs_race::flush_pin(), &places[..2]),
        (nurbs_race::clear_pin(), &places[695..696]),
    ] {
        let tools: Vec<Tool> = at
            .iter()
            .enumerate()
            .map(|(i, p)| Tool {
                key: ToolKey(i as u128 + 1),
                body: &pin,
                place: *p,
            })
            .collect();
        let (cut, j) = boolean(OpKey(3), BooleanOp::Subtract, &block, &tools).unwrap();
        hash_body(&mut s, &cut, &j);
    }
}

/// Global offsets and shells (design 299, plan 14.D): a box with every
/// edge rounded shrunk past its radius, a box overhanging another grown
/// (a vertex of four edges, convex and concave in turn), and a tray with upright fillets smaller than
/// its wall shelled open at its top (spindle fills split at their poles).
fn global_offsets_section(golden: &mut Golden) {
    use ryukei::blend::{BlendKind, EdgeBlend, blend};
    use ryukei::name::{FaceRole, Name, Role};
    use ryukei::offset::{OffsetSpec, ShellSpec, offset_body, shell};
    let mut s = golden.section("global_offsets");
    let key = OpKey(0x676c_6f62);
    let face = |r: FaceRole| Name::derive(key, Role::Face(r), &[]);
    let edge = |a: FaceRole, b: FaceRole| {
        let mut f = [face(a), face(b)];
        f.sort();
        Name::derive(key, Role::Edge, &f)
    };
    let sides = [
        FaceRole::PlusX,
        FaceRole::MinusX,
        FaceRole::PlusY,
        FaceRole::MinusY,
        FaceRole::PlusZ,
        FaceRole::MinusZ,
    ];
    let (bx, _) = primitive::block(key, 1.0, 0.6, 0.4, &Rigid::IDENTITY).unwrap();
    let mut all = Vec::new();
    for (i, &a) in sides.iter().enumerate() {
        for &b in &sides[i + 1..] {
            if i % 2 == 0 && b == sides[i + 1] {
                continue;
            }
            all.push(EdgeBlend {
                edge: edge(a, b),
                kind: BlendKind::Fillet { radius: 0.1 },
            });
        }
    }
    let (rounded, _) = blend(OpKey(0x676c_6f63), &bx, &all).unwrap();
    let by = |d: f64| OffsetSpec {
        distance: d,
        faces: Vec::new(),
    };
    let (o, j) = offset_body(OpKey(0x676c_6f64), &rounded, &by(-0.15)).unwrap();
    hash_body(&mut s, &o, &j);
    let (a, _) = primitive::block(OpKey(0x676c_6f68), 2.0, 2.0, 1.0, &Rigid::IDENTITY).unwrap();
    let tool = ryukei::boolean::Tool {
        key: ryukei::boolean::ToolKey(1),
        body: &a,
        place: Rigid::translation(Vector3::new(1.0, 1.0, 1.0)),
    };
    let (saddle, _) = ryukei::boolean::boolean(
        OpKey(0x676c_6f69),
        ryukei::boolean::BooleanOp::Unite,
        &a,
        &[tool],
    )
    .unwrap();
    let (o, j) = offset_body(OpKey(0x676c_6f65), &saddle, &by(0.1)).unwrap();
    hash_body(&mut s, &o, &j);
    let upright: Vec<EdgeBlend> = [
        (FaceRole::PlusX, FaceRole::PlusY),
        (FaceRole::PlusX, FaceRole::MinusY),
        (FaceRole::MinusX, FaceRole::PlusY),
        (FaceRole::MinusX, FaceRole::MinusY),
    ]
    .iter()
    .map(|&(a, b)| EdgeBlend {
        edge: edge(a, b),
        kind: BlendKind::Fillet { radius: 0.05 },
    })
    .collect();
    let (tray, _) = blend(OpKey(0x676c_6f66), &bx, &upright).unwrap();
    let spec = ShellSpec {
        thickness: 0.08,
        outward: false,
        open: vec![face(FaceRole::PlusZ)],
        faces: Vec::new(),
    };
    let (o, j) = shell(OpKey(0x676c_6f67), &tray, &spec).unwrap();
    hash_body(&mut s, &o, &j);
}

/// Sheet metal (design 298, plans 11.A to 11.C): a jog of two bends
/// recognized and unfolded with its pattern and map (through the codec);
/// a bracket's flat cut across a bend line by a hole and a slot, refolded
/// and unfolded again; and a tray of four set-back flanges with reliefs,
/// unfolded and refolded. Each body with its journal and mesh.
fn sheet_metal_section(golden: &mut Golden) {
    use core::f64::consts::FRAC_PI_2;
    use ryukei::boolean::{BooleanOp, Tool, boolean};
    use ryukei::name::ToolKey;
    use ryukei::sheet_metal::{
        Allowance, EdgeFlange, FlangePosition, Measure, RefoldSpec, Relief, SheetOptions,
        UnfoldSpec, flange, recognize, refold, unfold,
    };
    use ryukei_testkit::sheet_metal::{Leg, strip};
    use ryukei_testkit::sheet_metal_bytes::{about_the_plate, edge_at};
    let mut s = golden.section("sheet_metal");
    let key = OpKey(0x7368_6d31);
    let (t, r) = (0.001, 0.002);
    let turn = |angle| Leg::Turn { angle, radius: r };
    let opts = SheetOptions::default();
    // A jog: one bend each way.
    let jog = strip(
        key,
        &[
            Leg::Run(0.01),
            turn(FRAC_PI_2),
            Leg::Run(0.02),
            turn(-1.0),
            Leg::Run(0.015),
        ],
        t,
        0.02,
    );
    let m = recognize(&jog, &opts).unwrap();
    s.str(&format!("{m:?}"));
    let u = unfold(key, &jog, &m, &UnfoldSpec::all(Allowance::KFactor(0.44))).unwrap();
    hash_body(&mut s, &u.body, &u.journal);
    s.str(&format!("{:?}", u.pattern));
    let bytes = ryukei::codec::encode_flat_map(&u.map);
    s.bytes(&bytes);
    assert_eq!(ryukei::codec::decode_flat_map(&bytes).unwrap(), u.map);
    // A bracket's flat cut across its bend line, refolded.
    let bracket = strip(
        key,
        &[Leg::Run(0.02), turn(FRAC_PI_2), Leg::Run(0.015)],
        t,
        0.02,
    );
    let m = recognize(&bracket, &opts).unwrap();
    let u = unfold(key, &bracket, &m, &UnfoldSpec::all(Allowance::KFactor(0.5))).unwrap();
    let st = &u.map.strips[0];
    let at = |x: f64, y: f64| {
        Rigid::from_frame(
            &Frame::new(
                st.frame.to_world(x, y, -0.0002),
                st.frame.z().get(),
                st.frame.x().get(),
            )
            .unwrap(),
        )
    };
    let hole = primitive::cylinder(key, 0.0008, t + 0.0004, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let slot = primitive::block(key, 0.004, 0.0012, t + 0.0004, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let tools = [
        Tool {
            key: ToolKey(1),
            body: &hole,
            place: at(0.0, 0.006),
        },
        Tool {
            key: ToolKey(2),
            body: &slot,
            place: at(st.length, 0.013)
                .then_after(&Rigid::translation(Vector3::new(-0.002, -0.0006, 0.0))),
        },
    ];
    let (cut, j) = boolean(key, BooleanOp::Subtract, &u.body, &tools).unwrap();
    hash_body(&mut s, &cut, &j);
    let (back, j) = refold(key, &cut, &u.map, &RefoldSpec::default()).unwrap();
    hash_body(&mut s, &back, &j);
    let m = recognize(&back, &opts).unwrap();
    let again = unfold(key, &back, &m, &UnfoldSpec::all(Allowance::KFactor(0.5))).unwrap();
    hash_body(&mut s, &again.body, &again.journal);
    // A tray: four flanges set back from a plate's corners, with reliefs.
    let (px, py) = (0.04, 0.03);
    let plate = primitive::block(key, px, py, t, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let reliefs = [
        Relief::Rectangular {
            width: 0.001,
            depth: 0.001,
        },
        Relief::Obround {
            width: 0.0012,
            depth: 0.001,
        },
        Relief::Tear { width: 0.0005 },
        Relief::Rectangular {
            width: 0.001,
            depth: 0.001,
        },
    ];
    let specs: Vec<EdgeFlange> = [
        Point3::new(px, 0.5 * py, t),
        Point3::new(0.5 * px, py, t),
        Point3::new(0.0, 0.5 * py, t),
        Point3::new(0.5 * px, 0.0, t),
    ]
    .into_iter()
    .zip(reliefs)
    .map(|(p, relief)| EdgeFlange {
        edge: edge_at(&plate, p),
        side: None,
        angle: FRAC_PI_2,
        length: 0.01,
        measured: Measure::OuterMould,
        radius: 0.0015,
        position: FlangePosition::MaterialInside,
        setbacks: [0.005; 2],
        reliefs: [relief; 2],
    })
    .collect();
    let (tray, j) = flange(key, &plate, &specs, &opts).unwrap();
    hash_body(&mut s, &tray, &j);
    let m = recognize(&tray, &opts).unwrap();
    let u = unfold(
        key,
        &tray,
        &m,
        &about_the_plate(&m, Allowance::Length(0.0035)),
    )
    .unwrap();
    hash_body(&mut s, &u.body, &u.journal);
    s.str(&format!("{:?}", u.pattern));
    let (back, j) = refold(key, &u.body, &u.map, &RefoldSpec::default()).unwrap();
    hash_body(&mut s, &back, &j);
}

/// #1465's tabs (ryucad 42.A): an L's web flanged at both ends in each
/// position, each end on the L's bend line, notching the bend; unfolded,
/// its pattern, and refolded.
fn bend_ends_section(golden: &mut Golden) {
    use core::f64::consts::FRAC_PI_2;
    use ryukei::sheet_metal::{
        Allowance, EdgeFlange, FlangePosition, Measure, RefoldSpec, Relief, SheetOptions,
        UnfoldSpec, flange, recognize, refold, unfold,
    };
    use ryukei_testkit::sheet_metal::{Leg, strip};
    use ryukei_testkit::sheet_metal_bytes::edge_at;
    let mut s = golden.section("bend_ends");
    let key = OpKey(0x6265_6e64);
    let (t, r, w) = (0.0015, 0.0015, 0.05);
    let l = strip(
        key,
        &[
            Leg::Run(0.02),
            Leg::Turn {
                angle: FRAC_PI_2,
                radius: r,
            },
            Leg::Run(0.02),
        ],
        t,
        w,
    );
    let opts = SheetOptions::default();
    for position in [
        FlangePosition::MaterialInside,
        FlangePosition::MaterialOutside,
        FlangePosition::BendOutside,
    ] {
        let specs = [0.0, w].map(|z| EdgeFlange {
            edge: edge_at(&l, Point3::new(0.01, t, z)),
            side: None,
            angle: FRAC_PI_2,
            length: 0.016,
            measured: Measure::OuterMould,
            radius: r,
            position,
            setbacks: [0.0; 2],
            reliefs: [Relief::None; 2],
        });
        let (out, j) = flange(key, &l, &specs, &opts).unwrap();
        hash_body(&mut s, &out, &j);
        let m = recognize(&out, &opts).unwrap();
        let u = unfold(key, &out, &m, &UnfoldSpec::all(Allowance::KFactor(0.44))).unwrap();
        hash_body(&mut s, &u.body, &u.journal);
        s.str(&format!("{:?}", u.pattern));
        let (back, j) = refold(key, &u.body, &u.map, &RefoldSpec::default()).unwrap();
        hash_body(&mut s, &back, &j);
    }
}

/// Forms (ryucad 42.B): a plate pressed with a holed dimple down and a
/// lanced bridge up; its model with the forms, the flat and its pattern,
/// and the refold.
fn forms_section(golden: &mut Golden) {
    use core::f64::consts::FRAC_PI_2;
    use ryukei::sheet_metal::{
        Allowance, Form, FormShape, FormSpec, RefoldSpec, SheetOptions, UnfoldSpec, form,
        recognize_with, refold, unfold,
    };
    let mut s = golden.section("forms");
    let key = OpKey(0x666f_726d);
    let t = 0.001;
    let plate = primitive::block(key, 0.06, 0.04, t, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let at = |k: u128, x: f64, up: bool, shape| FormSpec {
        key: ryukei::name::Name::from_u128(k),
        frame: Frame::new(
            Point3::new(x, 0.02, t),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        up,
        shape,
        radius: 0.0005,
        chain: Vec::new(),
        open: Vec::new(),
    };
    let specs = [
        at(
            1,
            0.015,
            false,
            FormShape::Dimple {
                diameter: 0.008,
                depth: 0.0015,
                angle: FRAC_PI_2,
                hole: Some(0.002),
            },
        ),
        at(
            2,
            0.04,
            true,
            FormShape::LancedBridge {
                length: 0.025,
                width: 0.006,
                height: 0.005,
                run: 0.005,
                kerf: 0.0001,
                open: None,
            },
        ),
    ];
    let opts = SheetOptions::default();
    let (out, j) = form(key, &plate, &specs, &opts, &[]).unwrap();
    hash_body(&mut s, &out, &j);
    let forms: Vec<Form> = specs
        .iter()
        .map(|sp| {
            let mut faces: Vec<_> = j
                .events()
                .iter()
                .filter_map(|e| match e {
                    ryukei::name::Event::Placed { tool, to, .. } if tool.0 == sp.key.to_u128() => {
                        Some(*to)
                    }
                    _ => None,
                })
                .collect();
            faces.sort();
            faces.dedup();
            Form {
                name: sp.key,
                faces,
                open: Vec::new(),
            }
        })
        .collect();
    let m = recognize_with(&out, &opts, &forms).unwrap();
    s.str(&format!("{m:?}"));
    let u = unfold(key, &out, &m, &UnfoldSpec::all(Allowance::KFactor(0.44))).unwrap();
    hash_body(&mut s, &u.body, &u.journal);
    s.str(&format!("{:?}", u.pattern));
    let (back, j) = refold(key, &u.body, &u.map, &RefoldSpec::default()).unwrap();
    hash_body(&mut s, &back, &j);
}

/// Louvres, collars and one-sided bridges (ryucad 42.C): a plate pressed
/// with a louvre open on the left, an extruded hole down and a bridge
/// open on the right; its model, flat and pattern, and refold.
fn louvres_and_collars_section(golden: &mut Golden) {
    use ryukei::sheet_metal::{
        Allowance, Form, FormShape, FormSpec, OpenSide, RefoldSpec, SheetOptions, UnfoldSpec, form,
        recognize_with, refold, unfold,
    };
    let mut s = golden.section("louvres_and_collars");
    let key = OpKey(0x6c6f_7576);
    let t = 0.001;
    let plate = primitive::block(key, 0.08, 0.04, t, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let at = |k: u128, x: f64, up: bool, shape| FormSpec {
        key: ryukei::name::Name::from_u128(k),
        frame: Frame::new(
            Point3::new(x, 0.02, t),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        up,
        shape,
        radius: 0.0005,
        chain: Vec::new(),
        open: Vec::new(),
    };
    let specs = [
        at(
            1,
            0.015,
            true,
            FormShape::Louvre {
                length: 0.012,
                width: 0.005,
                height: 0.003,
                kerf: 0.0001,
                open: OpenSide::Left,
            },
        ),
        at(
            2,
            0.04,
            false,
            FormShape::ExtrudedHole {
                diameter: 0.004,
                height: 0.003,
            },
        ),
        at(
            3,
            0.062,
            true,
            FormShape::LancedBridge {
                length: 0.012,
                width: 0.005,
                height: 0.003,
                run: 0.003,
                kerf: 0.0001,
                open: Some(OpenSide::Right),
            },
        ),
    ];
    let opts = SheetOptions::default();
    let (out, j) = form(key, &plate, &specs, &opts, &[]).unwrap();
    hash_body(&mut s, &out, &j);
    let forms: Vec<Form> = specs
        .iter()
        .map(|sp| {
            let mut faces: Vec<_> = j
                .events()
                .iter()
                .filter_map(|e| match e {
                    ryukei::name::Event::Placed { tool, to, .. } if tool.0 == sp.key.to_u128() => {
                        Some(*to)
                    }
                    _ => None,
                })
                .collect();
            faces.sort();
            faces.dedup();
            Form {
                name: sp.key,
                faces,
                open: Vec::new(),
            }
        })
        .collect();
    let m = recognize_with(&out, &opts, &forms).unwrap();
    s.str(&format!("{m:?}"));
    let u = unfold(key, &out, &m, &UnfoldSpec::all(Allowance::KFactor(0.44))).unwrap();
    hash_body(&mut s, &u.body, &u.journal);
    s.str(&format!("{:?}", u.pattern));
    let (back, j) = refold(key, &u.body, &u.map, &RefoldSpec::default()).unwrap();
    hash_body(&mut s, &back, &j);
}

/// Beads, offsets and flanged cut-outs (ryucad 42.D): a plate pressed
/// with a round bead up along a line, a turn and a line, an offset down
/// round a rounded rectangle and a flanged cut-out up round a smaller
/// one; its model, flat and pattern, and refold.
fn beads_and_offsets_section(golden: &mut Golden) {
    use core::f64::consts::{FRAC_PI_2, PI};
    use ryukei::geom::{Circle2, Curve2, Frame2, Line2, Point2, Vector2};
    use ryukei::sheet_metal::{
        Allowance, BeadEnd, BeadProfile, Form, FormShape, FormSpec, RefoldSpec, SheetOptions,
        UnfoldSpec, form, recognize_with, refold, unfold,
    };
    use ryukei::sweep::{Segment, SegmentKey};
    let mut s = golden.section("beads_and_offsets");
    let key = OpKey(0x6265_6164);
    let t = 0.001;
    let plate = primitive::block(key, 0.12, 0.08, t, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let line = |k: u128, a: (f64, f64), b: (f64, f64)| {
        let (a, b) = (Point2::new(a.0, a.1), Point2::new(b.0, b.1));
        Segment {
            key: SegmentKey(k),
            curve: Curve2::Line2(Line2::through(a, b).unwrap()),
            t0: 0.0,
            t1: a.distance(b),
        }
    };
    let arc = |k: u128, c: (f64, f64), rho: f64, a0: f64, a1: f64| {
        let (sn, cs) = ryukei::math::sin_cos(a0);
        let frame = Frame2::new(Point2::new(c.0, c.1), Vector2::new(cs, sn), true).unwrap();
        Segment {
            key: SegmentKey(k),
            curve: Curve2::Circle2(Circle2::new(frame, rho).unwrap()),
            t0: 0.0,
            t1: a1 - a0,
        }
    };
    let rounded = |w: f64, h: f64, rc: f64| {
        let (x0, x1, y0, y1) = (-0.5 * w, 0.5 * w, -0.5 * h, 0.5 * h);
        vec![
            line(10, (x0 + rc, y0), (x1 - rc, y0)),
            arc(11, (x1 - rc, y0 + rc), rc, -FRAC_PI_2, 0.0),
            line(12, (x1, y0 + rc), (x1, y1 - rc)),
            arc(13, (x1 - rc, y1 - rc), rc, 0.0, FRAC_PI_2),
            line(14, (x1 - rc, y1), (x0 + rc, y1)),
            arc(15, (x0 + rc, y1 - rc), rc, FRAC_PI_2, PI),
            line(16, (x0, y1 - rc), (x0, y0 + rc)),
            arc(17, (x0 + rc, y0 + rc), rc, PI, 1.5 * PI),
        ]
    };
    let at = |k: u128, x: f64, y: f64, up: bool, shape, chain| FormSpec {
        key: ryukei::name::Name::from_u128(k),
        frame: Frame::new(
            Point3::new(x, y, t),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        up,
        shape,
        radius: 0.0005,
        chain,
        open: Vec::new(),
    };
    let specs = [
        at(
            1,
            0.01,
            0.015,
            true,
            FormShape::Bead {
                width: 0.005,
                depth: 0.0015,
                profile: BeadProfile::Round,
                ends: [BeadEnd::Round; 2],
            },
            vec![
                line(1, (0.0, 0.0), (0.03, 0.0)),
                arc(2, (0.03, 0.02), 0.02, -FRAC_PI_2, 0.0),
                line(3, (0.05, 0.02), (0.05, 0.04)),
            ],
        ),
        at(
            2,
            0.085,
            0.055,
            false,
            FormShape::Offset {
                height: 0.002,
                run: 0.002,
            },
            rounded(0.03, 0.02, 0.005),
        ),
        at(
            3,
            0.085,
            0.02,
            true,
            FormShape::FlangedCutout { height: 0.003 },
            rounded(0.012, 0.008, 0.003),
        ),
    ];
    let opts = SheetOptions::default();
    let (out, j) = form(key, &plate, &specs, &opts, &[]).unwrap();
    hash_body(&mut s, &out, &j);
    let forms: Vec<Form> = specs
        .iter()
        .map(|sp| {
            let mut faces: Vec<_> = j
                .events()
                .iter()
                .filter_map(|e| match e {
                    ryukei::name::Event::Placed { tool, to, .. } if tool.0 == sp.key.to_u128() => {
                        Some(*to)
                    }
                    _ => None,
                })
                .collect();
            faces.sort();
            faces.dedup();
            Form {
                name: sp.key,
                faces,
                open: Vec::new(),
            }
        })
        .collect();
    let m = recognize_with(&out, &opts, &forms).unwrap();
    s.str(&format!("{m:?}"));
    let u = unfold(key, &out, &m, &UnfoldSpec::all(Allowance::KFactor(0.44))).unwrap();
    hash_body(&mut s, &u.body, &u.journal);
    s.str(&format!("{:?}", u.pattern));
    let (back, j) = refold(key, &u.body, &u.map, &RefoldSpec::default()).unwrap();
    hash_body(&mut s, &back, &j);
}

/// Open ends (ryucad 45.A): on a 120 × 80 × 1 mm plate, a round bead
/// across it open at both ends and a flat one down from its x = 0 edge
/// round a turn to its y = 80 edge, and an offset strip along its y = 0
/// edge; the body, model, flat and pattern, and refold.
fn open_ends_section(golden: &mut Golden) {
    use core::f64::consts::{FRAC_PI_2, PI};
    use ryukei::geom::{Circle2, Curve2, Frame2, Line2, Point2, Vector2};
    use ryukei::sheet_metal::{
        Allowance, BeadEnd, BeadProfile, FormShape, FormSpec, RefoldSpec, SheetOptions, UnfoldSpec,
        form, forms_made, recognize_with, refold, unfold,
    };
    use ryukei::sweep::{Segment, SegmentKey};
    let mut s = golden.section("open_ends");
    let key = OpKey(0x6f70_656e);
    let t = 0.001;
    let plate = primitive::block(key, 0.12, 0.08, t, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let line = |k: u128, a: (f64, f64), b: (f64, f64)| {
        let (a, b) = (Point2::new(a.0, a.1), Point2::new(b.0, b.1));
        Segment {
            key: SegmentKey(k),
            curve: Curve2::Line2(Line2::through(a, b).unwrap()),
            t0: 0.0,
            t1: a.distance(b),
        }
    };
    let arc = |k: u128, c: (f64, f64), rho: f64, a0: f64, a1: f64| {
        let (sn, cs) = ryukei::math::sin_cos(a0);
        let frame = Frame2::new(Point2::new(c.0, c.1), Vector2::new(cs, sn), true).unwrap();
        Segment {
            key: SegmentKey(k),
            curve: Curve2::Circle2(Circle2::new(frame, rho).unwrap()),
            t0: 0.0,
            t1: a1 - a0,
        }
    };
    let at = |k: u128,
              x: f64,
              y: f64,
              up: bool,
              shape: FormShape,
              chain: Vec<Segment>,
              open: Vec<usize>| FormSpec {
        key: ryukei::name::Name::from_u128(k),
        frame: Frame::new(
            Point3::new(x, y, t),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        up,
        shape,
        radius: 0.0005,
        chain,
        open,
    };
    let bead = |profile, width| FormShape::Bead {
        width,
        depth: 0.0015,
        profile,
        ends: [BeadEnd::Open; 2],
    };
    let (x0, x1, h, rc) = (0.04, 0.08, 0.02, 0.005);
    let cases = [
        vec![at(
            1,
            0.0,
            0.06,
            true,
            bead(BeadProfile::Round, 0.005),
            vec![line(1, (0.0, 0.0), (0.12, 0.0))],
            Vec::new(),
        )],
        vec![at(
            2,
            0.0,
            0.04,
            false,
            bead(BeadProfile::Flat, 0.010),
            vec![
                line(1, (0.0, 0.0), (0.03, 0.0)),
                arc(2, (0.03, 0.02), 0.02, -FRAC_PI_2, 0.0),
                line(3, (0.05, 0.02), (0.05, 0.04)),
            ],
            Vec::new(),
        )],
        vec![at(
            3,
            0.0,
            0.0,
            true,
            FormShape::Offset {
                height: 0.002,
                run: 0.002,
            },
            vec![
                line(10, (x0, 0.0), (x1, 0.0)),
                line(11, (x1, 0.0), (x1, h - rc)),
                arc(12, (x1 - rc, h - rc), rc, 0.0, FRAC_PI_2),
                line(13, (x1 - rc, h), (x0 + rc, h)),
                arc(14, (x0 + rc, h - rc), rc, FRAC_PI_2, PI),
                line(15, (x0, h - rc), (x0, 0.0)),
            ],
            vec![0],
        )],
    ];
    let opts = SheetOptions::default();
    for specs in cases {
        let (out, j) = form(key, &plate, &specs, &opts, &[]).unwrap();
        hash_body(&mut s, &out, &j);
        let forms = forms_made(&out, &j, &specs);
        let m = recognize_with(&out, &opts, &forms).unwrap();
        s.str(&format!("{m:?}"));
        let u = unfold(key, &out, &m, &UnfoldSpec::all(Allowance::KFactor(0.44))).unwrap();
        hash_body(&mut s, &u.body, &u.journal);
        s.str(&format!("{:?}", u.pattern));
        let (back, j) = refold(key, &u.body, &u.map, &RefoldSpec::default()).unwrap();
        hash_body(&mut s, &back, &j);
    }
}

/// Square and ramp ends (ryucad 45.B): on a 120 × 80 × 1 mm plate, a
/// round bead square at both ends, a flat one standing down ramped at
/// its start and square at its end, and a round bead from the x = 0
/// edge open there and square at its end beside an offset strip along
/// the y = 0 edge; the body, model, flat and pattern, and refold.
fn bead_ends_section(golden: &mut Golden) {
    use core::f64::consts::{FRAC_PI_2, PI};
    use ryukei::geom::{Circle2, Curve2, Frame2, Line2, Point2, Vector2};
    use ryukei::sheet_metal::{
        Allowance, BeadEnd, BeadProfile, FormShape, FormSpec, RefoldSpec, SheetOptions, UnfoldSpec,
        form, forms_made, recognize_with, refold, unfold,
    };
    use ryukei::sweep::{Segment, SegmentKey};
    let mut s = golden.section("bead_ends");
    let key = OpKey(0x6265_6164);
    let t = 0.001;
    let plate = primitive::block(key, 0.12, 0.08, t, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let line = |k: u128, a: (f64, f64), b: (f64, f64)| {
        let (a, b) = (Point2::new(a.0, a.1), Point2::new(b.0, b.1));
        Segment {
            key: SegmentKey(k),
            curve: Curve2::Line2(Line2::through(a, b).unwrap()),
            t0: 0.0,
            t1: a.distance(b),
        }
    };
    let arc = |k: u128, c: (f64, f64), rho: f64, a0: f64, a1: f64| {
        let (sn, cs) = ryukei::math::sin_cos(a0);
        let frame = Frame2::new(Point2::new(c.0, c.1), Vector2::new(cs, sn), true).unwrap();
        Segment {
            key: SegmentKey(k),
            curve: Curve2::Circle2(Circle2::new(frame, rho).unwrap()),
            t0: 0.0,
            t1: a1 - a0,
        }
    };
    let at = |k: u128,
              x: f64,
              y: f64,
              up: bool,
              shape: FormShape,
              chain: Vec<Segment>,
              open: Vec<usize>| FormSpec {
        key: ryukei::name::Name::from_u128(k),
        frame: Frame::new(
            Point3::new(x, y, t),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        up,
        shape,
        radius: 0.0005,
        chain,
        open,
    };
    let bead = |profile, width, ends| FormShape::Bead {
        width,
        depth: 0.0015,
        profile,
        ends,
    };
    let (x0, x1, h, rc) = (0.04, 0.08, 0.02, 0.005);
    let cases = [
        vec![at(
            1,
            0.0,
            0.06,
            true,
            bead(BeadProfile::Round, 0.005, [BeadEnd::Square; 2]),
            vec![line(1, (0.03, 0.0), (0.09, 0.0))],
            Vec::new(),
        )],
        vec![at(
            2,
            0.0,
            0.03,
            false,
            bead(
                BeadProfile::Flat,
                0.010,
                [BeadEnd::Ramp { run: 0.0015 }, BeadEnd::Square],
            ),
            vec![line(1, (0.03, 0.0), (0.09, 0.0))],
            Vec::new(),
        )],
        vec![
            at(
                3,
                0.0,
                0.05,
                true,
                bead(BeadProfile::Round, 0.005, [BeadEnd::Open, BeadEnd::Square]),
                vec![line(1, (0.0, 0.0), (0.05, 0.0))],
                Vec::new(),
            ),
            at(
                4,
                0.0,
                0.0,
                true,
                FormShape::Offset {
                    height: 0.002,
                    run: 0.002,
                },
                vec![
                    line(10, (x0, 0.0), (x1, 0.0)),
                    line(11, (x1, 0.0), (x1, h - rc)),
                    arc(12, (x1 - rc, h - rc), rc, 0.0, FRAC_PI_2),
                    line(13, (x1 - rc, h), (x0 + rc, h)),
                    arc(14, (x0 + rc, h - rc), rc, FRAC_PI_2, PI),
                    line(15, (x0, h - rc), (x0, 0.0)),
                ],
                vec![0],
            ),
        ],
    ];
    let opts = SheetOptions::default();
    for specs in cases {
        let (out, j) = form(key, &plate, &specs, &opts, &[]).unwrap();
        hash_body(&mut s, &out, &j);
        let forms = forms_made(&out, &j, &specs);
        let m = recognize_with(&out, &opts, &forms).unwrap();
        s.str(&format!("{m:?}"));
        let u = unfold(key, &out, &m, &UnfoldSpec::all(Allowance::KFactor(0.44))).unwrap();
        hash_body(&mut s, &u.body, &u.journal);
        s.str(&format!("{:?}", u.pattern));
        let (back, j) = refold(key, &u.body, &u.map, &RefoldSpec::default()).unwrap();
        hash_body(&mut s, &back, &j);
    }
}

/// Flat patterns kept and redrawn (ryucad plan 16.B): a jog's pattern
/// through its codec, and a bracket's flat drilled across its bend line
/// and redrawn.
fn flat_patterns_section(golden: &mut Golden) {
    use core::f64::consts::FRAC_PI_2;
    use ryukei::boolean::{BooleanOp, Tool, boolean};
    use ryukei::name::ToolKey;
    use ryukei::sheet_metal::{Allowance, SheetOptions, UnfoldSpec, recognize, redraw, unfold};
    use ryukei_testkit::sheet_metal::{Leg, strip};
    let mut s = golden.section("flat_patterns");
    let key = OpKey(0x666c_6174);
    let (t, r) = (0.001, 0.002);
    let opts = SheetOptions::default();
    let jog = strip(
        key,
        &[
            Leg::Run(0.01),
            Leg::Turn {
                angle: FRAC_PI_2,
                radius: r,
            },
            Leg::Run(0.02),
            Leg::Turn {
                angle: -1.0,
                radius: r,
            },
            Leg::Run(0.015),
        ],
        t,
        0.02,
    );
    let m = recognize(&jog, &opts).unwrap();
    let u = unfold(key, &jog, &m, &UnfoldSpec::all(Allowance::KFactor(0.44))).unwrap();
    let bytes = ryukei::codec::encode_flat_pattern(&u.pattern);
    s.bytes(&bytes);
    assert_eq!(
        ryukei::codec::decode_flat_pattern(&bytes).unwrap(),
        u.pattern
    );
    assert_eq!(redraw(&u.body, &u.pattern, &opts).unwrap(), u.pattern);
    let bracket = strip(
        key,
        &[
            Leg::Run(0.02),
            Leg::Turn {
                angle: FRAC_PI_2,
                radius: r,
            },
            Leg::Run(0.015),
        ],
        t,
        0.02,
    );
    let m = recognize(&bracket, &opts).unwrap();
    let u = unfold(key, &bracket, &m, &UnfoldSpec::all(Allowance::KFactor(0.5))).unwrap();
    let st = &u.map.strips[0];
    let place = Rigid::from_frame(
        &Frame::new(
            st.frame.to_world(0.5 * st.length, 0.01, -0.0002),
            st.frame.z().get(),
            st.frame.x().get(),
        )
        .unwrap(),
    );
    let pin = primitive::cylinder(key, 0.0008, t + 0.0004, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let tools = [Tool {
        key: ToolKey(1),
        body: &pin,
        place,
    }];
    let (cut, _) = boolean(key, BooleanOp::Subtract, &u.body, &tools).unwrap();
    let p = redraw(&cut, &u.pattern, &opts).unwrap();
    s.str(&format!("{p:?}"));
    s.bytes(&ryukei::codec::encode_flat_pattern(&p));
}

/// The bent surface (design 298, plan 11.B): a round hole's wall and a
/// slot's wall carried through a right-angled bend, each at seeded
/// points with its derivatives and projection, its derivative bound, and
/// its NURBS form within a micron.
fn bent_section(golden: &mut Golden) {
    use ryukei::geom::{Bent, UnitVector3};
    use std::sync::Arc;
    let mut s = golden.section("bent");
    let (r, t) = (0.002, 0.001);
    let ba = core::f64::consts::FRAC_PI_2 * (r + 0.5 * t);
    let axis = Frame::new(
        Point3::new(0.01, -0.02, 0.005),
        Vector3::new(0.2, 1.0, 0.3),
        Vector3::new(1.0, 0.0, -0.4),
    )
    .unwrap();
    let hole = Surface::Cylinder(
        Cylinder::new(
            Frame::new(
                Point3::new(0.0, 0.003, 0.0),
                UnitVector3::Z.get(),
                UnitVector3::X.get(),
            )
            .unwrap(),
            0.0008,
        )
        .unwrap(),
    );
    let slot = Surface::Plane(Plane::new(
        Frame::new(
            Point3::new(0.001, 0.002, 0.0),
            Vector3::new(-0.5, math::sqrt(0.75), 0.0),
            UnitVector3::Z.get(),
        )
        .unwrap(),
    ));
    let k = core::f64::consts::FRAC_PI_2 / ba;
    let cases = [
        (hole, [[0.0, core::f64::consts::TAU], [0.0, t]]),
        (slot, [[0.0, t], [-0.002, 0.002]]),
    ];
    let mut g = Lcg::new(0x6265_6e74);
    for (base, cell) in cases {
        let b = Bent::new(base, axis, r, k, cell).unwrap();
        let (nurbs, _, bound) = b.to_nurbs_within(cell, 1e-6).unwrap();
        let surface = Surface::Bent(Arc::new(b));
        for _ in 0..16 {
            let u = g.next_f64(cell[0][0], cell[0][1]);
            let v = g.next_f64(cell[1][0], cell[1][1]);
            let e = surface.eval(u, v);
            for x in [e.point.to_vector(), e.du, e.dv, e.duu, e.duv, e.dvv] {
                for c in x.to_array() {
                    s.f64(c);
                }
            }
            let n = surface.normal(u, v).unwrap().get();
            let f = surface.project(e.point + n * 0.0001);
            s.f64(f.param.0);
            s.f64(f.param.1);
            s.f64(f.distance);
        }
        let d = surface.derivative_bound(cell);
        for x in [d.duu, d.duv, d.dvv, d.turn_u, d.turn_v] {
            s.f64(x);
        }
        s.str(&format!("{nurbs:?}"));
        s.f64(bound);
    }
}

/// Silhouettes (plan 10.A): images of every curve kind and the
/// silhouettes of the closed-form surfaces, on one thread and eight.
fn silhouettes_section(golden: &mut Golden) {
    use ryukei::project::{View, project_curve, silhouettes};
    let mut s = golden.section("silhouettes");
    let views = [
        View::new(Vector3::new(1.0, -1.0, 1.0), Vector3::new(0.0, 0.0, 1.0)).unwrap(),
        View::new(Vector3::new(0.0, -1.0, 0.0), Vector3::new(0.0, 0.0, 1.0)).unwrap(),
        View::new(Vector3::new(0.3, -0.4, 0.8), Vector3::new(0.0, 0.0, 1.0)).unwrap(),
    ];
    let bodies = [
        primitive::cylinder(OpKey(0x5110), 0.01, 0.03, &Rigid::IDENTITY)
            .unwrap()
            .0,
        primitive::cone(OpKey(0x5111), 0.01, 0.02, &Rigid::IDENTITY)
            .unwrap()
            .0,
        primitive::sphere(OpKey(0x5112), 0.02, &Rigid::IDENTITY)
            .unwrap()
            .0,
        primitive::torus(OpKey(0x5113), 0.03, 0.01, &Rigid::IDENTITY)
            .unwrap()
            .0,
    ];
    for threads in [1, 8] {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        pool.install(|| {
            for v in &views {
                for b in &bodies {
                    for e in b.edges() {
                        let edge = b.edge(e).unwrap();
                        let c = b.curve(edge.curve).unwrap();
                        for piece in project_curve(c, edge.interval, v).unwrap() {
                            s.str(&format!("{piece:?}"));
                        }
                    }
                    // The torus askew is traced, which a debug build takes
                    // minutes over: its views along the axis only.
                    if matches!(
                        b.surface(b.face(b.faces().next().unwrap()).unwrap().surface),
                        Some(ryukei::geom::Surface::Torus(_))
                    ) && v
                        .towards()
                        .get()
                        .cross(Vector3::new(0.0, 0.0, 1.0))
                        .length()
                        > 1e-9
                    {
                        continue;
                    }
                    s.str(&format!("{:?}", silhouettes(b, v).unwrap()));
                }
            }
            let along =
                View::new(Vector3::new(0.0, 0.0, 1.0), Vector3::new(0.0, 1.0, 0.0)).unwrap();
            s.str(&format!("{:?}", silhouettes(&bodies[3], &along).unwrap()));
        });
    }
}

/// Hidden lines (plan 10.B): a block, a cylinder, a cone, a sphere and a
/// drilled plate, alone and placed together, from three views, on one
/// thread and eight.
fn hidden_lines_section(golden: &mut Golden) {
    use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
    use ryukei::project::{Placed, View, ViewOptions, view};
    let mut s = golden.section("hidden_lines");
    let views = [
        View::new(Vector3::new(1.0, -1.0, 1.0), Vector3::new(0.0, 0.0, 1.0)).unwrap(),
        View::new(Vector3::new(0.0, -1.0, 0.0), Vector3::new(0.0, 0.0, 1.0)).unwrap(),
        View::new(Vector3::new(0.3, -0.4, 0.8), Vector3::new(0.0, 0.0, 1.0)).unwrap(),
    ];
    let plate = primitive::block(OpKey(0x6100), 0.04, 0.03, 0.01, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let pin = primitive::cylinder(OpKey(0x6101), 0.004, 0.02, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let drilled = boolean(
        OpKey(0x6102),
        BooleanOp::Subtract,
        &plate,
        &[Tool {
            key: ToolKey(1),
            body: &pin,
            place: Rigid::translation(Vector3::new(0.02, 0.015, -0.005)),
        }],
    )
    .unwrap()
    .0;
    let bodies = [
        primitive::block(OpKey(0x6103), 0.01, 0.02, 0.03, &Rigid::IDENTITY)
            .unwrap()
            .0,
        primitive::cylinder(OpKey(0x6104), 0.01, 0.03, &Rigid::IDENTITY)
            .unwrap()
            .0,
        primitive::cone(OpKey(0x6105), 0.01, 0.02, &Rigid::IDENTITY)
            .unwrap()
            .0,
        primitive::sphere(OpKey(0x6106), 0.02, &Rigid::IDENTITY)
            .unwrap()
            .0,
        drilled,
    ];
    let place = |i: usize| Rigid::translation(Vector3::new(0.05 * i as f64, 0.01 * i as f64, 0.0));
    for threads in [1, 8] {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        pool.install(|| {
            for v in &views {
                for b in &bodies {
                    let p = view(
                        &[Placed {
                            body: b,
                            place: Rigid::IDENTITY,
                        }],
                        v,
                        &ViewOptions::default(),
                    )
                    .unwrap();
                    s.str(&format!("{:?}", p.pieces));
                }
                let all: Vec<Placed> = bodies
                    .iter()
                    .enumerate()
                    .map(|(i, b)| Placed {
                        body: b,
                        place: place(i),
                    })
                    .collect();
                s.str(&format!(
                    "{:?}",
                    view(&all, v, &ViewOptions::default()).unwrap().pieces
                ));
            }
        });
    }
}

/// Sections and section views (plan 10.C): a block, a cylinder, a ball
/// and a drilled plate cut by an axis plane and by a tilted one, each
/// cut body, journal and cap hashed, and each cut body viewed from the
/// side cut away and from a corner, on one thread and eight.
fn section_views_section(golden: &mut Golden) {
    use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
    use ryukei::geom::{Frame, Plane, Point3};
    use ryukei::project::{Placed, View, ViewOptions, section, view};
    let mut s = golden.section("section_views");
    let plate = primitive::block(OpKey(0x6200), 0.04, 0.03, 0.01, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let pin = primitive::cylinder(OpKey(0x6201), 0.004, 0.02, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let drilled = boolean(
        OpKey(0x6202),
        BooleanOp::Subtract,
        &plate,
        &[Tool {
            key: ToolKey(1),
            body: &pin,
            place: Rigid::translation(Vector3::new(0.02, 0.015, -0.005)),
        }],
    )
    .unwrap()
    .0;
    let bodies = [
        primitive::block(OpKey(0x6203), 0.02, 0.02, 0.02, &Rigid::IDENTITY)
            .unwrap()
            .0,
        primitive::cylinder(OpKey(0x6204), 0.01, 0.02, &Rigid::IDENTITY)
            .unwrap()
            .0,
        primitive::sphere(OpKey(0x6205), 0.01, &Rigid::IDENTITY)
            .unwrap()
            .0,
        drilled,
    ];
    let planes = [
        Plane::new(
            Frame::new(
                Point3::new(0.005, 0.005, 0.005),
                Vector3::new(1.0, 0.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
            )
            .unwrap(),
        ),
        Plane::new(
            Frame::new(
                Point3::new(0.004, 0.006, 0.003),
                Vector3::new(1.0, 0.3, 0.2),
                Vector3::new(0.0, 0.0, 1.0),
            )
            .unwrap(),
        ),
    ];
    let corner = View::new(Vector3::new(1.0, -1.0, 1.0), Vector3::new(0.0, 0.0, 1.0)).unwrap();
    for threads in [1, 8] {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        pool.install(|| {
            for b in &bodies {
                for (k, p) in planes.iter().enumerate() {
                    let cut = section(OpKey(0x6210 + k as u128), b, p).unwrap();
                    hash_body(&mut s, &cut.body, &cut.journal);
                    s.str(&format!("{:?}", cut.faces));
                    if cut.body.faces().next().is_none() {
                        continue;
                    }
                    let n = p.frame().z().get();
                    let up = if n.cross(Vector3::new(0.0, 0.0, 1.0)).length() > 0.1 {
                        Vector3::new(0.0, 0.0, 1.0)
                    } else {
                        Vector3::new(0.0, 1.0, 0.0)
                    };
                    for v in [View::new(n, up).unwrap(), corner] {
                        let placed = [Placed {
                            body: &cut.body,
                            place: Rigid::IDENTITY,
                        }];
                        s.str(&format!(
                            "{:?}",
                            view(&placed, &v, &ViewOptions::default()).unwrap().pieces
                        ));
                    }
                }
            }
        });
    }
}

/// Face tweaks (design 384, plan 9.A): a box's top raised and tilted, its
/// top and a side offset, a hole moved across its plate, a rounded box's
/// side offset with its tangent chain, and a top replaced by a tilted
/// plane.
fn tweaks_section(golden: &mut Golden) {
    use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
    use ryukei::geom::{Frame, Plane, Point3, Surface, Vector3};
    use ryukei::name::{FaceRole, Name, Role};
    use ryukei::tweak::{
        MoveSpec, OffsetFacesSpec, ReplaceSpec, Topology, move_faces, offset_faces, replace_faces,
    };
    let mut s = golden.section("tweaks");
    let key = OpKey(0x7477_6b00);
    let k = OpKey(0x7477_6b01);
    let face = |r: FaceRole| Name::derive(key, Role::Face(r), &[]);
    let turn = |c: Point3, axis: Vector3, angle: f64| {
        let to = Rigid::translation(c.to_vector());
        let back = Rigid::translation(-c.to_vector());
        to.then_after(&Rigid::rotation(axis.normalize().unwrap(), angle).then_after(&back))
    };
    let moved = |faces: Vec<Name>, motion: Rigid| MoveSpec {
        faces,
        motion,
        tangent: false,
        topology: Topology::Keep,
        blends: Default::default(),
    };
    let (b, _) = primitive::block(key, 1.0, 0.6, 0.4, &Rigid::IDENTITY).unwrap();
    let top = face(FaceRole::PlusZ);
    for motion in [
        Rigid::translation(Vector3::new(0.0, 0.0, 0.1)),
        turn(Point3::new(0.5, 0.3, 0.4), Vector3::new(0.0, 1.0, 0.0), 0.2),
    ] {
        let (o, j) = move_faces(k, &b, &moved(vec![top], motion)).unwrap();
        hash_body(&mut s, &o, &j);
    }
    let out = OffsetFacesSpec {
        faces: vec![(top, 0.05), (face(FaceRole::PlusX), -0.03)],
        tangent: false,
        topology: Topology::Keep,
        blends: Default::default(),
    };
    let (o, j) = offset_faces(k, &b, &out).unwrap();
    hash_body(&mut s, &o, &j);
    // A plate with a through hole, the hole moved 0.2 along x.
    let (plate, _) = primitive::block(key, 1.0, 1.0, 0.2, &Rigid::IDENTITY).unwrap();
    let (pin, _) = primitive::cylinder(OpKey(0x7477_6b02), 0.1, 0.4, &Rigid::IDENTITY).unwrap();
    let (drilled, _) = boolean(
        OpKey(0x7477_6b03),
        BooleanOp::Subtract,
        &plate,
        &[Tool {
            key: ToolKey(1),
            body: &pin,
            place: Rigid::translation(Vector3::new(0.5, 0.5, -0.1)),
        }],
    )
    .unwrap();
    let wall: Vec<Name> = drilled
        .faces()
        .filter(|&f| {
            let face = drilled.face(f).unwrap();
            matches!(drilled.surface(face.surface).unwrap(), Surface::Cylinder(_))
        })
        .map(|f| drilled.face(f).unwrap().name)
        .collect();
    let along = Rigid::translation(Vector3::new(0.2, 0.0, 0.0));
    let (o, j) = move_faces(k, &drilled, &moved(wall, along)).unwrap();
    hash_body(&mut s, &o, &j);
    // A box with every edge rounded to 0.1, one side offset 0.05 with its
    // tangent chain (every face).
    let sides = [
        FaceRole::PlusX,
        FaceRole::MinusX,
        FaceRole::PlusY,
        FaceRole::MinusY,
        FaceRole::PlusZ,
        FaceRole::MinusZ,
    ];
    let opposite = |a: FaceRole, c: FaceRole| {
        matches!(
            (a, c),
            (FaceRole::PlusX, FaceRole::MinusX)
                | (FaceRole::PlusY, FaceRole::MinusY)
                | (FaceRole::PlusZ, FaceRole::MinusZ)
        )
    };
    let mut blends = Vec::new();
    for (i, &a) in sides.iter().enumerate() {
        for &c in &sides[i + 1..] {
            if !opposite(a, c) {
                let mut f = [face(a), face(c)];
                f.sort();
                blends.push(ryukei::blend::EdgeBlend {
                    edge: Name::derive(key, Role::Edge, &f),
                    kind: ryukei::blend::BlendKind::Fillet { radius: 0.1 },
                });
            }
        }
    }
    let (rounded, _) = ryukei::blend::blend(OpKey(0x7477_6b04), &b, &blends).unwrap();
    let chain = OffsetFacesSpec {
        faces: vec![(face(FaceRole::PlusX), 0.05)],
        tangent: true,
        topology: Topology::Keep,
        blends: Default::default(),
    };
    let (o, j) = offset_faces(k, &rounded, &chain).unwrap();
    hash_body(&mut s, &o, &j);
    // The box's top replaced by a plane tilted 0.15 about its middle.
    let tilt = turn(
        Point3::new(0.5, 0.3, 0.4),
        Vector3::new(0.0, 1.0, 0.0),
        -0.15,
    );
    let tilted = Surface::Plane(Plane::new(Frame::WORLD))
        .transformed(&tilt.then_after(&Rigid::translation(Vector3::new(0.0, 0.0, 0.4))));
    let (o, j) = replace_faces(
        k,
        &b,
        &ReplaceSpec {
            faces: vec![(top, tilted)],
            topology: Topology::Keep,
            blends: Default::default(),
        },
    )
    .unwrap();
    hash_body(&mut s, &o, &j);
}

/// Drafts (design 384, plan 9.B): a box's walls about its bottom and its
/// middle, a boss about its foot, a hole about the plate's bottom, and a
/// ledged box's eight walls about its parting line; each body with its
/// report's angles.
fn drafts_section(golden: &mut Golden) {
    use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
    use ryukei::geom::{Point3, Surface, UnitVector3, Vector3};
    use ryukei::name::{FaceRole, Name, Role};
    use ryukei::topo::Body;
    use ryukei::tweak::{DraftFace, DraftSpec, Hinge, Topology, draft};
    let mut s = golden.section("drafts");
    let key = OpKey(0x6466_7400);
    let k = OpKey(0x6466_7401);
    let face = |r: FaceRole| Name::derive(key, Role::Face(r), &[]);
    let spec = |faces: &[Name], angle: f64, hinge: Hinge| DraftSpec {
        pull: UnitVector3::exact(Vector3::new(0.0, 0.0, 1.0)).unwrap(),
        angle,
        hinge,
        faces: faces
            .iter()
            .map(|&face| DraftFace {
                face,
                angle: None,
                flip: false,
            })
            .collect(),
        tangent: false,
        topology: Topology::Keep,
        blends: Default::default(),
    };
    let about = |z: f64| Hinge::Neutral {
        origin: Point3::new(0.0, 0.0, z),
    };
    let faces_where = |b: &Body, pick: &dyn Fn(&Surface) -> bool| -> Vec<Name> {
        let mut out: Vec<Name> = b
            .faces()
            .filter(|&f| pick(b.surface(b.face(f).unwrap().surface).unwrap()))
            .map(|f| b.face(f).unwrap().name)
            .collect();
        out.sort();
        out
    };
    let cylinders = |s: &Surface| matches!(s, Surface::Cylinder(_));
    let vertical = |s: &Surface| match s {
        Surface::Plane(p) => p.frame().z().get().z.abs() < 1e-12,
        _ => false,
    };
    let walls = [
        FaceRole::PlusX,
        FaceRole::MinusX,
        FaceRole::PlusY,
        FaceRole::MinusY,
    ]
    .map(face)
    .to_vec();
    let at = |x: f64, y: f64, z: f64| Rigid::translation(Vector3::new(x, y, z));
    let combine = |op: BooleanOp, a: &Body, t: &Body, place: Rigid| {
        let tool = Tool {
            key: ToolKey(1),
            body: t,
            place,
        };
        boolean(OpKey(0x6466_7403), op, a, &[tool]).unwrap().0
    };
    let (b, _) = primitive::block(key, 1.0, 0.6, 0.4, &Rigid::IDENTITY).unwrap();
    let (plate, _) = primitive::block(key, 1.0, 1.0, 0.2, &Rigid::IDENTITY).unwrap();
    let (boss, _) = primitive::cylinder(OpKey(0x6466_7402), 0.1, 0.15, &Rigid::IDENTITY).unwrap();
    let (pin, _) = primitive::cylinder(OpKey(0x6466_7402), 0.1, 0.4, &Rigid::IDENTITY).unwrap();
    let bossed = combine(BooleanOp::Unite, &plate, &boss, at(0.5, 0.5, 0.15));
    let drilled = combine(BooleanOp::Subtract, &plate, &pin, at(0.5, 0.5, -0.1));
    let (low, _) = primitive::block(key, 1.0, 0.6, 0.2, &Rigid::IDENTITY).unwrap();
    let (high, _) = primitive::block(OpKey(0x6466_7404), 0.8, 0.4, 0.2, &Rigid::IDENTITY).unwrap();
    let ledged = combine(BooleanOp::Unite, &low, &high, at(0.1, 0.1, 0.2));
    let parting: Vec<Name> = ledged
        .edges()
        .filter(|&e| {
            let edge = ledged.edge(e).unwrap();
            let c = ledged.curve(edge.curve).unwrap();
            let [t0, t1] = edge.interval;
            (c.point(t0).z - 0.2).abs() < 1e-12 && (c.point(t1).z - 0.2).abs() < 1e-12
        })
        .map(|e| ledged.edge(e).unwrap().name)
        .collect();
    let cases = [
        (&b, spec(&walls, 0.05, about(0.0))),
        (&b, spec(&walls, 0.05, about(0.2))),
        (
            &bossed,
            spec(&faces_where(&bossed, &cylinders), 0.1, about(0.2)),
        ),
        (
            &drilled,
            spec(&faces_where(&drilled, &cylinders), 0.1, about(0.0)),
        ),
        (
            &ledged,
            spec(
                &faces_where(&ledged, &vertical),
                0.05,
                Hinge::PartingLine(parting),
            ),
        ),
    ];
    for (body, sp) in &cases {
        let (o, j, report) = draft(k, body, sp).unwrap();
        hash_body(&mut s, &o, &j);
        for a in &report.faces {
            s.u64(a.face.to_u128() as u64);
            s.f64(a.least);
            s.f64(a.greatest);
        }
    }
}

/// The local re-trim (design 399, plan 13.D): tweaks with
/// `Topology::Change` that change a body's topology: a block's wall
/// drafted past its neighbour (a wedge), a groove's end walls offset to
/// run it through (the top split), and a boss slid half off its plate's
/// edge.
fn retrim_section(golden: &mut Golden) {
    use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
    use ryukei::geom::{Point3, Surface, UnitVector3, Vector3};
    use ryukei::name::{FaceRole, Name, Role};
    use ryukei::tweak::{
        DraftFace, DraftSpec, Hinge, MoveSpec, OffsetFacesSpec, Topology, draft, move_faces,
        offset_faces,
    };
    let mut s = golden.section("retrim");
    let key = OpKey(0x7274_7200);
    let k = OpKey(0x7274_7201);
    let face = |r: FaceRole| Name::derive(key, Role::Face(r), &[]);
    let (b, _) = primitive::block(key, 1.0, 0.6, 0.4, &Rigid::IDENTITY).unwrap();
    let wedge = DraftSpec {
        pull: UnitVector3::exact(Vector3::new(0.0, 0.0, 1.0)).unwrap(),
        angle: 1.3,
        hinge: Hinge::Neutral {
            origin: Point3::ORIGIN,
        },
        faces: vec![DraftFace {
            face: face(FaceRole::MinusX),
            angle: None,
            flip: false,
        }],
        tangent: false,
        topology: Topology::Change,
        blends: Default::default(),
    };
    let (o, j, _) = draft(k, &b, &wedge).unwrap();
    hash_body(&mut s, &o, &j);
    let cut = |target: &ryukei::topo::Body,
               tool: &ryukei::topo::Body,
               op: BooleanOp,
               at: Vector3,
               key: u128| {
        boolean(
            OpKey(key),
            op,
            target,
            &[Tool {
                key: ToolKey(1),
                body: tool,
                place: Rigid::translation(at),
            }],
        )
        .unwrap()
        .0
    };
    let (plate, _) = primitive::block(key, 1.0, 1.0, 0.2, &Rigid::IDENTITY).unwrap();
    let (slot, _) = primitive::block(OpKey(0x7274_7202), 0.1, 0.6, 0.2, &Rigid::IDENTITY).unwrap();
    let grooved = cut(
        &plate,
        &slot,
        BooleanOp::Subtract,
        Vector3::new(0.45, 0.2, 0.1),
        0x7274_7203,
    );
    let ends: Vec<Name> = grooved
        .faces()
        .filter(
            |&f| match grooved.surface(grooved.face(f).unwrap().surface).unwrap() {
                Surface::Plane(p) => {
                    let y = p.frame().origin().y;
                    p.frame().z().get().y.abs() > 0.9
                        && ((y - 0.2).abs() < 1e-12 || (y - 0.8).abs() < 1e-12)
                }
                _ => false,
            },
        )
        .map(|f| grooved.face(f).unwrap().name)
        .collect();
    let through = OffsetFacesSpec {
        faces: ends.iter().map(|&n| (n, -0.3)).collect(),
        tangent: false,
        topology: Topology::Change,
        blends: Default::default(),
    };
    let (o, j) = offset_faces(k, &grooved, &through).unwrap();
    hash_body(&mut s, &o, &j);
    let (boss, _) = primitive::cylinder(OpKey(0x7274_7204), 0.1, 0.15, &Rigid::IDENTITY).unwrap();
    let bossed = cut(
        &plate,
        &boss,
        BooleanOp::Unite,
        Vector3::new(0.5, 0.5, 0.2),
        0x7274_7205,
    );
    let boss_faces: Vec<Name> = bossed
        .faces()
        .filter(
            |&f| match bossed.surface(bossed.face(f).unwrap().surface).unwrap() {
                Surface::Cylinder(_) => true,
                Surface::Plane(p) => (p.frame().origin().z - 0.35).abs() < 1e-12,
                _ => false,
            },
        )
        .map(|f| bossed.face(f).unwrap().name)
        .collect();
    let slide = MoveSpec {
        faces: boss_faces,
        motion: Rigid::translation(Vector3::new(-0.45, 0.0, 0.0)),
        tangent: false,
        topology: Topology::Change,
        blends: Default::default(),
    };
    let (o, j) = move_faces(k, &bossed, &slide).unwrap();
    hash_body(&mut s, &o, &j);
}

/// Deleting faces (design 399, plan 13.D): a plate's through hole capped,
/// a block's edge fillet grown back to the block, and every blend of a
/// box rounded at 0.1 grown back (its corners first); `feature_faces` of
/// the hole's wall.
fn delete_faces_section(golden: &mut Golden) {
    use ryukei::blend::{BlendKind, EdgeBlend, blend};
    use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
    use ryukei::geom::Surface;
    use ryukei::name::{FaceRole, Name, Role};
    use ryukei::topo::Body;
    use ryukei::tweak::{DeleteSpec, Heal, delete_faces, feature_faces};
    let mut s = golden.section("delete_faces");
    let key = OpKey(0x646c_6600);
    let k = OpKey(0x646c_6601);
    let face = |r: FaceRole| Name::derive(key, Role::Face(r), &[]);
    let curved = |b: &Body| -> Vec<Name> {
        b.faces()
            .filter(|&f| {
                !matches!(
                    b.surface(b.face(f).unwrap().surface).unwrap(),
                    Surface::Plane(_)
                )
            })
            .map(|f| b.face(f).unwrap().name)
            .collect()
    };
    let auto = |faces: Vec<Name>| DeleteSpec {
        faces,
        heal: Heal::Auto,
    };
    let (plate, _) = primitive::block(key, 1.0, 1.0, 0.2, &Rigid::IDENTITY).unwrap();
    let (pin, _) = primitive::cylinder(OpKey(0x646c_6602), 0.1, 0.4, &Rigid::IDENTITY).unwrap();
    let (drilled, _) = boolean(
        OpKey(0x646c_6603),
        BooleanOp::Subtract,
        &plate,
        &[Tool {
            key: ToolKey(1),
            body: &pin,
            place: Rigid::translation(Vector3::new(0.5, 0.5, -0.1)),
        }],
    )
    .unwrap();
    let wall = curved(&drilled);
    for n in feature_faces(&drilled, wall[0]).unwrap() {
        s.u64(n.to_u128() as u64);
        s.u64((n.to_u128() >> 64) as u64);
    }
    let (o, j) = delete_faces(k, &drilled, &auto(wall)).unwrap();
    hash_body(&mut s, &o, &j);
    let (b, _) = primitive::block(key, 1.0, 0.6, 0.4, &Rigid::IDENTITY).unwrap();
    let edge_of = |a: FaceRole, c: FaceRole| {
        let mut f = [face(a), face(c)];
        f.sort();
        Name::derive(key, Role::Edge, &f)
    };
    let fillet = BlendKind::Fillet { radius: 0.1 };
    let (one, _) = blend(
        OpKey(0x646c_6604),
        &b,
        &[EdgeBlend {
            edge: edge_of(FaceRole::PlusZ, FaceRole::MinusY),
            kind: fillet,
        }],
    )
    .unwrap();
    let (o, j) = delete_faces(k, &one, &auto(curved(&one))).unwrap();
    hash_body(&mut s, &o, &j);
    let all: Vec<EdgeBlend> = b
        .edges()
        .map(|e| EdgeBlend {
            edge: b.edge(e).unwrap().name,
            kind: fillet,
        })
        .collect();
    let (rounded, _) = blend(OpKey(0x646c_6605), &b, &all).unwrap();
    let (o, j) = delete_faces(k, &rounded, &auto(curved(&rounded))).unwrap();
    hash_body(&mut s, &o, &j);
}

/// Blend recognition and edits (design 399, plan 13.D): a box rounded at
/// 0.1 and one chamfered at 0.05 recognised (every blend's faces, kind,
/// size, supports and chain, and the corners), the rounded box's
/// fillets under 0.15 deleted, and one fillet of a block resized to 0.15
/// keeping its names.
fn blend_recognition_section(golden: &mut Golden) {
    use ryukei::blend::{BlendKind, Chamfer, EdgeBlend, blend};
    use ryukei::name::{FaceRole, Name, Role};
    use ryukei::tweak::{
        DeleteBlends, RecogniseOptions, delete_blends, recognise_blends, resize_blends,
    };
    let mut s = golden.section("blend_recognition");
    let key = OpKey(0x6272_6300);
    let k = OpKey(0x6272_6301);
    let face = |r: FaceRole| Name::derive(key, Role::Face(r), &[]);
    let (b, _) = primitive::block(key, 1.0, 0.6, 0.4, &Rigid::IDENTITY).unwrap();
    let every = |kind: BlendKind, key: u128| {
        let all: Vec<EdgeBlend> = b
            .edges()
            .map(|e| EdgeBlend {
                edge: b.edge(e).unwrap().name,
                kind,
            })
            .collect();
        blend(OpKey(key), &b, &all).unwrap().0
    };
    let rounded = every(BlendKind::Fillet { radius: 0.1 }, 0x6272_6302);
    let chamfered = every(
        BlendKind::Chamfer(Chamfer::Equal { distance: 0.05 }),
        0x6272_6303,
    );
    let opts = RecogniseOptions::default();
    for body in [&rounded, &chamfered] {
        let r = recognise_blends(body, &opts).unwrap();
        s.str(&format!("{r:?}"));
    }
    let small = DeleteBlends {
        max_size: Some(0.15),
        faces: Vec::new(),
        options: opts,
    };
    let (o, j) = delete_blends(k, &rounded, &small).unwrap();
    hash_body(&mut s, &o, &j);
    let mut f = [face(FaceRole::PlusZ), face(FaceRole::MinusY)];
    f.sort();
    let (one, _) = blend(
        OpKey(0x6272_6304),
        &b,
        &[EdgeBlend {
            edge: Name::derive(key, Role::Edge, &f),
            kind: BlendKind::Fillet { radius: 0.1 },
        }],
    )
    .unwrap();
    let r = recognise_blends(&one, &opts).unwrap();
    let (o, j) = resize_blends(
        k,
        &one,
        &[(r.blends[0].faces[0], BlendKind::Fillet { radius: 0.15 })],
    )
    .unwrap();
    hash_body(&mut s, &o, &j);
}

/// Images near cusps (design 484, plan 17.B): a cubic seen along its
/// tangent at its middle and tilted off it, cut into one-to-one pieces
/// and points.
fn cusp_images_section(golden: &mut Golden) {
    use ryukei::geom::{KnotVector, NurbsCurve};
    use ryukei::project::{View, project_curve};
    let mut s = golden.section("cusp_images");
    let kv = KnotVector::clamped(3, &[0.0, 1.0], &[4, 4]).unwrap();
    let pts = vec![
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(0.01, 0.02, 0.005),
        Point3::new(0.02, 0.01, 0.02),
        Point3::new(0.03, 0.04, 0.01),
    ];
    let c = Curve::Nurbs(std::sync::Arc::new(NurbsCurve::new(kv, pts, None).unwrap()));
    let tangent = c.tangent(0.5).unwrap().get();
    let side = tangent
        .cross(Vector3::new(0.0, 0.0, 1.0))
        .normalize()
        .unwrap()
        .get();
    for tilt in [0.0, 1e-12, 1e-9, 1e-7, 1e-6, 1e-5, 1e-3] {
        let v = View::new(tangent + side * tilt, Vector3::new(0.0, 0.0, 1.0)).unwrap();
        for piece in project_curve(&c, [0.0, 1.0], &v).unwrap() {
            s.str(&format!("{piece:?}"));
        }
    }
}

/// Closed forms new in plan 17.B: a torus seen square to its axis, and a
/// revolution of a spline seen askew, on one thread and eight.
fn closed_silhouettes_section(golden: &mut Golden) {
    use core::f64::consts::TAU;
    use ryukei::geom::{KnotVector, NurbsCurve, Revolution};
    use ryukei::project::{View, silhouettes};
    use std::sync::Arc;
    let mut s = golden.section("closed_silhouettes");
    let torus = primitive::torus(OpKey(0x5114), 0.03, 0.01, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let kv = KnotVector::clamped(3, &[0.0, 1.0], &[4, 4]).unwrap();
    let profile = Curve::Nurbs(Arc::new(
        NurbsCurve::new(
            kv,
            vec![
                Point3::new(0.02, 0.0, 0.0),
                Point3::new(0.03, 0.0, 0.01),
                Point3::new(0.012, 0.0, 0.025),
                Point3::new(0.025, 0.0, 0.04),
            ],
            None,
        )
        .unwrap(),
    ));
    let rev = Surface::Revolution(Arc::new(Revolution::new(Frame::WORLD, profile).unwrap()));
    let rev = ryukei::sheet::from_surface(OpKey(0x5115), &rev, [[0.0, TAU], [0.0, 1.0]])
        .unwrap()
        .0;
    for threads in [1, 8] {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        pool.install(|| {
            for t in [Vector3::new(0.0, -1.0, 0.0), Vector3::new(1.0, 1.0, 0.0)] {
                let v = View::new(t, Vector3::new(0.0, 0.0, 1.0)).unwrap();
                s.str(&format!("{:?}", silhouettes(&torus, &v).unwrap()));
            }
            let v = View::new(Vector3::new(0.3, -1.0, 0.4), Vector3::new(0.0, 0.0, 1.0)).unwrap();
            s.str(&format!("{:?}", silhouettes(&rev, &v).unwrap()));
        });
    }
}

/// Fills past their edges' curvature (design 1448, plan 29.A): a prism
/// whose corners are spline arcs shrunk past them (folding fills,
/// dropped), a thin analytic pin grown past its radius (a spindle
/// band), and a thin spline-circle pin grown past it (banded pipes).
fn folding_fills_section(golden: &mut Golden) {
    use ryukei::offset::{OffsetSpec, offset_body};
    use ryukei_testkit::prisms::{rounded_prism, spline_cylinder};
    let mut s = golden.section("folding_fills");
    let by = |d: f64| OffsetSpec {
        distance: d,
        faces: Vec::new(),
    };
    let prism = rounded_prism(OpKey(0x666f_6c64), 1.0, 0.6, 0.5, 0.05, true).unwrap();
    let (o, j) = offset_body(OpKey(0x666f_6c65), &prism, &by(-0.08)).unwrap();
    hash_body(&mut s, &o, &j);
    let (pin, _) =
        ryukei::primitive::cylinder(OpKey(0x666f_6c66), 0.04, 0.5, &Rigid::IDENTITY).unwrap();
    let (o, j) = offset_body(OpKey(0x666f_6c67), &pin, &by(0.05)).unwrap();
    hash_body(&mut s, &o, &j);
    let spin = spline_cylinder(OpKey(0x666f_6c68), 0.04, 0.5).unwrap();
    let (o, j) = offset_body(OpKey(0x666f_6c69), &spin, &by(0.05)).unwrap();
    hash_body(&mut s, &o, &j);
}

/// Offsets at poles and near the focal surface (design 1448, plan
/// 29.B): a spline sphere grown through its poles, a spline dome shrunk,
/// the spline torus shell grown past its cavity, and a NURBS sphere's
/// offset inverted past its centre, its points and normals on and
/// beside its poles.
fn pole_offsets_section(golden: &mut Golden) {
    use ryukei::offset::{OffsetSpec, offset_body};
    use ryukei_testkit::domes::{dome, sphere, torus_shell};
    let mut s = golden.section("pole_offsets");
    let by = |d: f64| OffsetSpec {
        distance: d,
        faces: Vec::new(),
    };
    let b = sphere(OpKey(0x706f_6c31), 0.3, true).unwrap();
    let (o, j) = offset_body(OpKey(0x706f_6c32), &b, &by(0.1)).unwrap();
    hash_body(&mut s, &o, &j);
    let b = dome(OpKey(0x706f_6c33), 0.3, true).unwrap();
    let (o, j) = offset_body(OpKey(0x706f_6c34), &b, &by(-0.1)).unwrap();
    hash_body(&mut s, &o, &j);
    let b = torus_shell(OpKey(0x706f_6c35), 3.0, 1.0, 0.7, true).unwrap();
    let (o, j) = offset_body(OpKey(0x706f_6c36), &b, &by(0.75)).unwrap();
    hash_body(&mut s, &o, &j);
    let ball = Surface::Sphere(Sphere::new(Frame::WORLD, 1.0).unwrap());
    let (n, _) = ball.to_nurbs([[0.0; 2]; 2]).unwrap();
    let base = Surface::Nurbs(std::sync::Arc::new(n));
    let Some(Ok(made)) = base.offset_through(-1.4) else {
        panic!("an offset past its centre")
    };
    let [ru, rv] = base.domain();
    for i in 0..8 {
        for v in [rv[0], rv[0] + 1e-3, 0.1, rv[1] - 1e-3, rv[1]] {
            let u = ru[0] + (ru[1] - ru[0]) * f64::from(i) / 8.0;
            let p = made.point(u, v);
            let n = made.normal(u, v).unwrap().get();
            for x in [p.x, p.y, p.z, n.x, n.y, n.z] {
                s.f64(x);
            }
        }
    }
}

/// Offsets through a fold (ryukei 31.D, #1720): the elliptic prism
/// (`1 × 0.6`, 1 tall) shrunk past its ends' radius of curvature (0.36)
/// by 0.42 and 0.45, its side split beside its folds and the parts past
/// them dropped; each result's body and journal, and its volume at a
/// fixed chord.
fn fold_offsets_section(golden: &mut Golden) {
    use ryukei::offset::{OffsetSpec, offset_body};
    let mut s = golden.section("fold_offsets");
    let p = ryukei_testkit::folds::elliptic_prism(OpKey(0x31d1), 1.0, 0.6, 1.0).unwrap();
    for d in [0.42, 0.45] {
        let spec = OffsetSpec {
            distance: -d,
            faces: Vec::new(),
        };
        let (o, j) = offset_body(OpKey(0x31d2), &p, &spec).unwrap();
        hash_body(&mut s, &o, &j);
        let m = ryukei::mesh::tessellate(&o, &ryukei::mesh::MeshParams::new(1e-3, 0.2)).unwrap();
        s.f64(mesh::volume_and_area(&m).0);
    }
}
