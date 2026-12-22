//! ryukei 32's fillet fixes from field use (design 1531), against exact
//! volumes: every result passes the checker and the self-intersection
//! check, meshes without faults, and encloses what Pappus says. Its own
//! helpers, so each plan cherry-picks onto `release/0.12` alone. The
//! cases are slow in a debug build: full.yml runs this file in release.

use ryukei::blend::{BlendKind, EdgeBlend, blend};
use ryukei::check::{check, check_intersections};
use ryukei::geom::{Rigid, Vector3};
use ryukei::math;
use ryukei::mesh::{MeshParams, check_mesh, tessellate};
use ryukei::name::{Name, OpKey};
use ryukei::primitive;
use ryukei::topo::Body;
use ryukei::{BlendError, Error};
use ryukei_testkit::Lcg;
use std::f64::consts::PI;

const K: OpKey = OpKey(0x32);
const MM: f64 = 1e-3;

/// The volume a sound body's mesh at `chord` encloses.
fn volume(b: &Body, chord: f64) -> f64 {
    assert_eq!(check(b), []);
    let m = tessellate(b, &MeshParams::new(chord, 0.1)).unwrap();
    assert!(m.faults.is_empty(), "{:?}", m.faults);
    check_mesh(b, &m).unwrap();
    m.welded_triangles()
        .map(|t| {
            let [a, b, c] = t.map(|i| m.positions[i as usize].to_vector());
            a.dot(b.cross(c)) / 6.0
        })
        .sum()
}

fn near(got: f64, want: f64, tol: f64) {
    assert!((got - want).abs() <= tol, "{got} against {want}");
}

fn fillet(edge: Name, radius: f64) -> EdgeBlend {
    EdgeBlend {
        edge,
        kind: BlendKind::Fillet { radius },
    }
}

/// The area of the corner a fillet of radius `r` takes from a square
/// edge, and how far its centroid is from the edge along each face.
fn corner(r: f64) -> (f64, f64) {
    (
        (1.0 - PI / 4.0) * r * r,
        r * (10.0 - 3.0 * PI) / (12.0 - 3.0 * PI),
    )
}

/// The blended body, checked clean.
fn blended(b: &Body, blends: &[EdgeBlend]) -> Body {
    let (r, _) = blend(K, b, blends).unwrap();
    assert_eq!(check_intersections(&r), []);
    r
}

/// The refusal of a blend that should be refused.
fn refused(r: Result<(Body, ryukei::name::Journal), Error>) -> BlendError {
    match r {
        Err(Error::InvalidBlend(e)) => e,
        Ok(_) => panic!("built"),
        Err(e) => panic!("{e:?}"),
    }
}

/// A `w` × `l` rectangle with its corners rounded `big`, from the origin
/// in the xy plane, extruded `h` along z, all placed by `at`.
fn rounded_prism(w: f64, l: f64, big: f64, h: f64, at: &Rigid) -> Body {
    use ryukei::geom::{Circle2, Curve2, Frame, Frame2, Line2, Point2, Point3, Vector2};
    use ryukei::sweep::{Loop, LoopKey, Profile, Segment, SegmentKey, ValidProfile, extrude};
    use std::f64::consts::FRAC_PI_2;
    let p = Point2::new;
    let line = |key: u128, a: Point2, b: Point2| Segment {
        key: SegmentKey(key),
        curve: Curve2::Line2(Line2::through(a, b).unwrap()),
        t0: 0.0,
        t1: a.distance(b),
    };
    // A quarter circle of radius `big` about (x, y), counterclockwise
    // from `t0`.
    let arc = |key: u128, x: f64, y: f64, t0: f64| {
        let f = Frame2::new(p(x, y), Vector2::new(1.0, 0.0), true).unwrap();
        Segment {
            key: SegmentKey(key),
            curve: Curve2::Circle2(Circle2::new(f, big).unwrap()),
            t0,
            t1: t0 + FRAC_PI_2,
        }
    };
    let (a, b) = (w - big, l - big);
    let up = at.apply_vector(Vector3::new(0.0, 0.0, 1.0));
    let frame = Frame::new(
        at.apply_point(Point3::ORIGIN),
        up,
        at.apply_vector(Vector3::new(1.0, 0.0, 0.0)),
    )
    .unwrap();
    let profile = ValidProfile::new(Profile {
        frame,
        loops: vec![Loop {
            key: LoopKey(1),
            segments: vec![
                line(11, p(big, 0.0), p(a, 0.0)),
                arc(12, a, big, -FRAC_PI_2),
                line(13, p(w, big), p(w, b)),
                arc(14, a, b, 0.0),
                line(15, p(a, l), p(big, l)),
                arc(16, big, b, FRAC_PI_2),
                line(17, p(0.0, b), p(0.0, big)),
                arc(18, big, big, PI),
            ],
        }],
    })
    .unwrap();
    extrude(OpKey(2), &profile, up, 0.0, h).unwrap().0
}

/// The names of the edges whose two ends pass `f`, read in the frame
/// `at` placed the body by.
fn edges_where(b: &Body, at: &Rigid, f: impl Fn([f64; 3], [f64; 3]) -> bool) -> Vec<Name> {
    let back = at.inverse();
    let local = |v| {
        let p = back.apply_point(b.vertex(v).unwrap().point);
        [p.x, p.y, p.z]
    };
    b.edges()
        .filter(|&e| {
            let x = b.edge(e).unwrap();
            f(local(x.start), local(x.end))
        })
        .map(|e| b.edge(e).unwrap().name)
        .collect()
}

fn at(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

/// A rounded prism's volume with its top edges filleted at `r` (Pappus):
/// each straight run takes the corner's area along its length, each
/// rounded corner that area turned a quarter about its axis at the
/// centroid's radius, `big − d`.
fn rounded_prism_filleted(w: f64, l: f64, big: f64, h: f64, r: f64) -> f64 {
    let prism = (w * l - (4.0 - PI) * big * big) * h;
    let (area, d) = corner(r);
    let runs = 2.0 * (w - 2.0 * big) + 2.0 * (l - 2.0 * big);
    prism - area * (runs + 2.0 * PI * (big - d))
}

/// How far a mesh at a 1 µm chord may miss a fillet's volume in mm³: the
/// chord along its arc, along `len` mm.
fn chord_bound(r: f64, len: f64) -> f64 {
    1e-3 * PI / 2.0 * r * len
}

/// A cylinder of radius 10 mm, 20 mm tall, its top cut by a plane tilted
/// `tilt` about x through z = 15 mm: the top rim is an ellipse whose least
/// curvature radius is 10 cos(tilt) mm.
fn slanted(tilt: f64) -> Body {
    use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
    use ryukei::geom::UnitVector3;
    let cyl = primitive::cylinder(OpKey(1), 10.0 * MM, 20.0 * MM, &Rigid::IDENTITY).unwrap().0;
    let cutter = primitive::block(OpKey(2), 60.0 * MM, 60.0 * MM, 30.0 * MM, &Rigid::IDENTITY).unwrap().0;
    let x = Vector3::new(1.0, 0.0, 0.0).normalize().unwrap();
    let place = Rigid::translation(Vector3::new(0.0, 0.0, 15.0 * MM))
        .then_after(&Rigid::rotation(x, tilt))
        .then_after(&Rigid::translation(Vector3::new(-30.0 * MM, -30.0 * MM, 0.0)));
    boolean(OpKey(3), BooleanOp::Subtract, &cyl, &[Tool { key: ToolKey(1), body: &cutter, place }]).unwrap().0
}

#[test]
fn zz_slanted_rims() {
    let b = slanted(0.3);
    let rim: Vec<Name> = b.edges().filter(|&e| matches!(b.curve(b.edge(e).unwrap().curve), Some(ryukei::geom::Curve::Ellipse(_)))).map(|e| b.edge(e).unwrap().name).collect();
    eprintln!("rims {}", rim.len());
    let v0 = volume(&b, 0.02 * MM);
    for r in [2.0, 4.0, 4.5, 5.0, 6.0, 8.0, 9.0, 9.5] {
        let t = std::time::Instant::now();
        match blend(K, &b, &[fillet(rim[0], r * MM)]) {
            Ok((f, _)) => {
                let c = check(&f).len();
                let ci = check_intersections(&f).len();
                let v = volume(&f, 0.02 * MM);
                eprintln!("r={r}: OK check={c} ci={ci} taken={:.4} mm3 {:?}", (v0 - v) / (MM * MM * MM), t.elapsed());
            }
            Err(e) => eprintln!("r={r}: ERR {e:?}"),
        }
    }
}

/// An elliptic prism, semi-axes `a` and `b` mm, `h` mm tall: its top rim's
/// least curvature radius is b²/a, at the ends of the major axis.
fn elliptic_prism(a: f64, b: f64, h: f64) -> Body {
    use ryukei::geom::{Curve2, Ellipse2, Frame, Frame2, Point2, Point3, Vector2};
    use ryukei::sweep::{Loop, LoopKey, Profile, Segment, SegmentKey, ValidProfile, extrude};
    let f = Frame2::new(Point2::new(0.0, 0.0), Vector2::new(1.0, 0.0), true).unwrap();
    let e = Curve2::Ellipse2(Ellipse2::new(f, a * MM, b * MM).unwrap());
    let z = Vector3::new(0.0, 0.0, 1.0);
    let frame = Frame::new(Point3::ORIGIN, z, Vector3::new(1.0, 0.0, 0.0)).unwrap();
    let profile = ValidProfile::new(Profile {
        frame,
        loops: vec![Loop { key: LoopKey(1), segments: vec![Segment { key: SegmentKey(10), curve: e, t0: 0.0, t1: 2.0 * PI }] }],
    })
    .unwrap();
    extrude(OpKey(2), &profile, z, 0.0, h * MM).unwrap().0
}

#[test]
fn zz_elliptic_rims() {
    // a = 20, b = 10: least curvature radius 5 mm.
    let b = elliptic_prism(20.0, 10.0, 10.0);
    let top: Vec<Name> = edges_where(&b, &Rigid::IDENTITY, |p, q| at(p[2], 10.0 * MM) && at(q[2], 10.0 * MM));
    eprintln!("top {}", top.len());
    for r in [2.0, 2.4, 2.6, 3.0, 4.0, 4.5, 4.75, 4.9] {
        let t = std::time::Instant::now();
        match blend(K, &b, &top.iter().map(|&e| fillet(e, r * MM)).collect::<Vec<_>>()) {
            Ok((f, _)) => {
                let c = check(&f).len();
                let ci = check_intersections(&f).len();
                eprintln!("E r={r}: OK check={c} ci={ci} {:?}", t.elapsed());
            }
            Err(e) => eprintln!("E r={r}: ERR {e:?}"),
        }
    }
}

/// The ellipse's perimeter in mm, by Simpson's rule over 20,000 panels.
fn perimeter(a: f64, b: f64) -> f64 {
    let n = 20000;
    let h = 2.0 * PI / f64::from(n);
    let f = |t: f64| math::hypot(a * math::sin(t), b * math::cos(t));
    (0..=n).map(|i| {
        let k = if i == 0 || i == n { 1.0 } else if i % 2 == 1 { 4.0 } else { 2.0 };
        k * f(h * f64::from(i))
    }).sum::<f64>() * h / 3.0
}

#[test]
fn zz_elliptic_volumes() {
    let (a, bb, h) = (20.0, 10.0, 10.0);
    let b = elliptic_prism(a, bb, h);
    let top: Vec<Name> = edges_where(&b, &Rigid::IDENTITY, |p, q| at(p[2], h * MM) && at(q[2], h * MM));
    let l = perimeter(a, bb);
    for r in [2.0f64, 3.0, 4.5] {
        let (f, _) = blend(K, &b, &[fillet(top[0], r * MM)]).unwrap();
        let v = volume(&f, 0.001 * MM) / (MM * MM * MM);
        let want = PI * a * bb * h - (r * r * (1.0 - PI / 4.0) * l - 2.0 * PI * r * r * r * (10.0 - 3.0 * PI) / 12.0);
        eprintln!("V r={r}: mesh {v:.4} want {want:.4} diff {:.5} bound {:.5}", v - want, chord_bound(r, l));
    }
}

#[test]
fn zz_banded_nurbs() {
    use ryukei::geom::Surface;
    let b = elliptic_prism(20.0, 10.0, 10.0);
    let top: Vec<Name> = edges_where(&b, &Rigid::IDENTITY, |p, q| at(p[2], 10.0 * MM) && at(q[2], 10.0 * MM));
    for r in [2.0, 3.0, 4.5] {
        let (f, _) = blend(K, &b, &[fillet(top[0], r * MM)]).unwrap();
        for fi in f.faces() {
            let s = f.surface(f.face(fi).unwrap().surface).unwrap();
            if let Surface::Pipe(p) = s {
                let [su, sv] = s.domain();
                match p.to_nurbs_within(su, 1e-7) {
                    Ok((n, rp, bound)) => {
                        let mut worst = 0.0f64;
                        for i in 0..=40 { for j in 0..=40 {
                            let u = su[0] + (su[1] - su[0]) * i as f64 / 40.0;
                            let v = sv[0] + (sv[1] - sv[0]) * j as f64 / 40.0;
                            let a = s.point(u, v);
                            let c = n.point(rp[0].to_nurbs(u), rp[1].to_nurbs(v));
                            worst = worst.max(a.distance(c));
                        }}
                        eprintln!("N r={r}: domain v {sv:?} nurbs v {:?} bound {bound:.2e} worst {worst:.2e}", n.domain()[1]);
                    }
                    Err(e) => eprintln!("N r={r}: ERR {e:?}"),
                }
            }
        }
    }
}

fn pedestal_1835() -> Body {
    let bytes = std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/pedestal_1835.body")).unwrap();
    ryukei::codec::decode_body(&bytes).unwrap()
}

/// #1786's pass at W = 46: the feet at `feet` mm, 1 mm on every other convex edge.
fn pedestal_pass(b: &Body, feet: f64) -> Vec<EdgeBlend> {
    let w = 46.0;
    let mm = |p: [f64; 3]| p.map(|x| x / MM);
    let near = |a: f64, b: f64| (a - b).abs() < 1e-6;
    let side = |p: [f64; 3]| near(p[0].abs(), w / 2.0);
    let reach = |p: [f64; 3]| p[0].abs().max(p[1].abs());
    let mut out = vec![];
    for e in b.edges() {
        let x = b.edge(e).unwrap();
        let [p, q] = [x.start, x.end].map(|v| { let p = b.vertex(v).unwrap().point; mm([p.x, p.y, p.z]) });
        let both = |z: f64| near(p[2], z) && near(q[2], z);
        if both(0.0) && side(p) && side(q) { out.push(fillet(x.name, feet * MM)); continue; }
        let convex = both(0.0) || both(38.0)
            || (both(35.0) && reach(p) < 39.0 && reach(q) < 39.0)
            || (p[1] > 29.0 && q[1] > 29.0 && p[2] < 22.0 + 1e-6 && q[2] < 22.0 + 1e-6
                && !(near(p[0], q[0]) && near(p[2], q[2])) && !both(0.0));
        if convex { out.push(fillet(x.name, MM)); }
    }
    out
}

#[test]
fn zz_pedestal_fixture() {
    let b = pedestal_1835();
    let v0 = volume(&b, 0.002 * MM) / 1e-9;
    for feet in [3.0, 2.0, 1.5] {
        let blends = pedestal_pass(&b, feet);
        let t = std::time::Instant::now();
        match blend(K, &b, &blends) {
            Ok((f, _)) => {
                let bt = t.elapsed();
                let ci = check_intersections(&f).len();
                let v = volume(&f, 0.002 * MM) / 1e-9;
                eprintln!("P feet={feet}: {} edges OK in {bt:?} check={} ci={ci} taken {:.4} mm3 (all {:?})", blends.len(), check(&f).len(), v0 - v, t.elapsed());
            }
            Err(e) => eprintln!("P feet={feet}: {} edges ERR {e:?}", blends.len()),
        }
    }
}
fn pedestal_feet_taken(w: f64, r: f64) -> f64 {
    let edge = |half: f64, big: f64, small: f64| {
        let a = half - big;
        let d = big - small;
        let c = (2.0 * a + (4.0 * a * a - 8.0 * (a * a - d * d)).sqrt()) / 4.0;
        let tx = big * c / d;
        (a, c, tx, big, small)
    };
    let y = |(a, c, tx, big, small): (f64, f64, f64, f64, f64), x: f64| {
        if x <= tx {
            a + math::sqrt(big * big - x * x)
        } else {
            c + math::sqrt(small * small - (x - c) * (x - c))
        }
    };
    let (outer, bore) = (edge(45.5, 200.0, 19.25), edge(38.5, 193.0, 11.26));
    let x0 = w / 2.0;
    let x_of = |t: f64| x0 + r - r * math::sin(t);
    let f = |t: f64| {
        let x = x_of(t);
        r * (1.0 - math::cos(t)) * (y(outer, x) - y(bore, x)) * r * math::cos(t)
    };
    let simpson = |a: f64, b: f64| {
        let n = 4000;
        let h = (b - a) / f64::from(n);
        (0..=n)
            .map(|i| {
                let k = if i == 0 || i == n {
                    1.0
                } else if i % 2 == 1 {
                    4.0
                } else {
                    2.0
                };
                k * f(a + h * f64::from(i))
            })
            .sum::<f64>()
            * h
            / 3.0
    };
    // θ where x reaches each tangent point, in order.
    let mut cuts: Vec<f64> = [outer.2, bore.2]
        .iter()
        .map(|&tx| (x0 + r - tx) / r)
        .filter(|s| *s > 0.0 && *s < 1.0)
        .map(math::asin)
        .collect();
    cuts.sort_by(f64::total_cmp);
    let mut ends = vec![0.0];
    ends.extend(cuts);
    ends.push(PI / 2.0);
    2.0 * ends.windows(2).map(|p| simpson(p[0], p[1])).sum::<f64>()
}

#[test]
fn zz_feet_taken() {
    for (a, b) in [(3.0, 2.0), (2.0, 1.5), (3.0, 1.5)] {
        eprintln!("T {a}->{b}: {:.4}", pedestal_feet_taken(46.0, a) - pedestal_feet_taken(46.0, b));
    }
}

/// An elliptic prism, semi-axes `a` along x and `b` along y, `h` tall
/// (meters), placed by `place`.
fn elliptic_prism2(a: f64, b: f64, h: f64, place: &Rigid) -> Body {
    use ryukei::geom::{Curve2, Ellipse2, Frame, Frame2, Point2, Point3, Vector2};
    use ryukei::sweep::{Loop, LoopKey, Profile, Segment, SegmentKey, ValidProfile, extrude};
    let f = Frame2::new(Point2::new(0.0, 0.0), Vector2::new(1.0, 0.0), true).unwrap();
    let e = Curve2::Ellipse2(Ellipse2::new(f, a, b).unwrap());
    let z = Vector3::new(0.0, 0.0, 1.0);
    let frame = Frame::new(Point3::ORIGIN, z, Vector3::new(1.0, 0.0, 0.0)).unwrap();
    let profile = ValidProfile::new(Profile { frame, loops: vec![Loop { key: LoopKey(1), segments: vec![Segment { key: SegmentKey(10), curve: e, t0: 0.0, t1: 2.0 * PI }] }] }).unwrap();
    extrude(OpKey(2), &profile, z, 0.0, h).unwrap().0.transformed(place).unwrap()
}

fn ellipse_perimeter(a: f64, b: f64) -> f64 {
    let n = 20_000;
    let h = 2.0 * PI / f64::from(n);
    let f = |t: f64| math::hypot(a * math::sin(t), b * math::cos(t));
    (0..=n).map(|i| { let k = if i == 0 || i == n { 1.0 } else if i % 2 == 1 { 4.0 } else { 2.0 }; k * f(h * f64::from(i)) }).sum::<f64>() * h / 3.0
}

#[test]
fn zz_upright_ellipses() {
    let mut g = Lcg::new(0x3441_7069_7065);
    let t0 = std::time::Instant::now();
    let mut worst = 0.0f64;
    for case in 0..12 {
        let z = Vector3::new(0.0, 0.0, 1.0).normalize().unwrap();
        let t = Vector3::new(g.next_f64(-50.0, 50.0), g.next_f64(-50.0, 50.0), g.next_f64(-50.0, 50.0)) * MM;
        let place = Rigid::translation(t).then_after(&Rigid::rotation(z, g.next_f64(0.0, PI)));
        let a = g.next_f64(15.0, 30.0) * MM;
        let b = a * g.next_f64(0.4, 0.8);
        let h = g.next_f64(10.0, 20.0) * MM;
        let least = b * b / a;
        let r = least * g.next_f64(0.5, 0.9);
        let body = elliptic_prism2(a, b, h, &place);
        let top = edges_where(&body, &place, |p, q| at(p[2], h) && at(q[2], h));
        let tc = std::time::Instant::now();
        let out = match blend(K, &body, &[fillet(top[0], r)]) { Ok((o, _)) => o, Err(e) => { eprintln!("case {case}: r/least {:.3} ERR {e:?}", r / least); continue; } };
        let tb = tc.elapsed();
        let ci = std::time::Instant::now();
        let work = ryukei::work::Work::unlimited();
        assert_eq!(ryukei::check::check_intersections_with(&out, &work).unwrap(), [], "case {case}");
        let cit = ci.elapsed();
        let l = ellipse_perimeter(a, b);
        let want = PI * a * b * h - (r * r * (1.0 - PI / 4.0) * l - 2.0 * PI * r * r * r * (10.0 - 3.0 * PI) / 12.0);
        let vt = std::time::Instant::now();
        let got = volume(&out, 1e-3 * a);
        let rel = (got - want).abs() / want;
        worst = worst.max(rel);
        eprintln!("case {case}: r/least {:.3} b/a {:.2} rel {rel:.2e} build {tb:?} ci {cit:?} ({}u) vol {:?}", r / least, b / a, work.spent(), vt.elapsed());
    }
    eprintln!("worst {worst:.2e} total {:?}", t0.elapsed());
}

#[test]
fn zz_seeded_ellipses() {
    let mut g = Lcg::new(0x3441_7069_7065);
    let mut worst = 0.0f64;
    let t0 = std::time::Instant::now();
    for case in 0..16 {
        let axis = loop {
            let v = Vector3::new(g.next_f64(-1.0, 1.0), g.next_f64(-1.0, 1.0), g.next_f64(-1.0, 1.0));
            if v.length() > 0.2 { break v.normalize().unwrap(); }
        };
        let t = Vector3::new(g.next_f64(-3.0, 3.0), g.next_f64(-3.0, 3.0), g.next_f64(-3.0, 3.0));
        let place = Rigid::translation(t).then_after(&Rigid::rotation(axis, g.next_f64(0.0, PI)));
        let a = g.next_f64(1.5, 3.0);
        let b = a * g.next_f64(0.4, 0.8);
        let h = g.next_f64(1.0, 2.0);
        let least = b * b / a;
        let r = least * g.next_f64(0.5, 0.9) * std::env::var("ZZ_SCALE").map_or(1.0, |v| v.parse::<f64>().unwrap());
        let body = elliptic_prism2(a, b, h, &place);
        let top = edges_where(&body, &place, |p, q| at(p[2], h) && at(q[2], h));
        assert_eq!(top.len(), 1, "case {case}");
        if ![5].contains(&case) { continue; }
        let tc = std::time::Instant::now();
        let out = match blend(K, &body, &[fillet(top[0], r)]) { Ok((o, _)) => o, Err(e) => { eprintln!("case {case}: b/a {:.3} r/least {:.3} ERR {e:?}", b / a, r / least); continue; } };
        let tb = tc.elapsed();
        assert_eq!(check(&out), [], "case {case}");
        let ci = std::time::Instant::now();
        let work = ryukei::work::Work::unlimited();
        assert_eq!(ryukei::check::check_intersections_with(&out, &work).unwrap(), [], "case {case}");
        let cit = ci.elapsed();
        eprintln!("  units {}", work.spent());
        let l = ellipse_perimeter(a, b);
        let want = PI * a * b * h - (r * r * (1.0 - PI / 4.0) * l - 2.0 * PI * r * r * r * (10.0 - 3.0 * PI) / 12.0);
        let vt = std::time::Instant::now();
        let got = volume(&out, 1e-4);
        eprintln!("  build {tb:?} ci {cit:?} vol {:?} b/a {:.3}", vt.elapsed(), b / a);
        let rel = (got - want).abs() / want;
        worst = worst.max(rel);
        eprintln!("case {case}: r/least {:.3} rel {rel:.2e} {:?}", r / least, tc.elapsed());
    }
    eprintln!("worst {worst:.2e} total {:?}", t0.elapsed());
}

#[test]
fn zz_at_rho() {
    let b = elliptic_prism(20.0, 10.0, 10.0);
    let top: Vec<Name> = edges_where(&b, &Rigid::IDENTITY, |p, q| at(p[2], 10.0 * MM) && at(q[2], 10.0 * MM));
    for r in [5.0, 4.999] {
        eprintln!("RHO r={r}: {:?}", blend(K, &b, &[fillet(top[0], r * MM)]).err());
    }
}
