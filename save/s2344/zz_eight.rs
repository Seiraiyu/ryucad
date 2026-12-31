
use proptest::prelude::*;
use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
use ryukei::check::{check, check_intersections};
use ryukei::geom::{Frame, Point3, Rigid, UnitVector3, Vector3};
use ryukei::math;
use ryukei::measure::{MassOptions, mass};
use ryukei::name::OpKey;
use ryukei::primitive;
use ryukei::topo::Body;

/// A solid by formula: positive inside.
type Inside<'a> = &'a (dyn Fn(Point3) -> f64 + Sync);

/// A body's volume by quadrature over its faces, to about 1e-9 of it.
fn volume(b: &Body) -> f64 {
    if b.faces().next().is_none() {
        return 0.0;
    }
    // The chord is the bound's, not the value's: coarse, to be quick.
    let opts = MassOptions {
        chord: Some(1e-2),
        ..MassOptions::default()
    };
    mass(b, 1.0, &opts).unwrap().volume.value()
}

fn run(op: BooleanOp, a: &Body, b: &Body) -> Result<Body, ryukei::Error> {
    let tool = Tool {
        key: ToolKey(1),
        body: b,
        place: Rigid::IDENTITY,
    };
    let (body, _) = boolean(OpKey(100), op, a, &[tool])?;
    assert_eq!(check(&body), []);
    assert_eq!(check_intersections(&body), []);
    Ok(body)
}

/// What of the `w x d x h` box placed by `place` lies in the solid: over
/// lines along the box's height, each cut where `inside` changes sign.
fn shared(inside: Inside, [w, d, h]: [f64; 3], place: &Rigid) -> f64 {
    const N: usize = 48;
    const STEPS: usize = 64;
    let mut sum = 0.0;
    for i in 0..N {
        for j in 0..N {
            let at = |z: f64| {
                let mid = |k: usize| (k as f64 + 0.5) / N as f64;
                inside(place.apply_point(Point3::new(mid(i) * w, mid(j) * d, z)))
            };
            for k in 0..STEPS {
                let (mut lo, mut hi) = (
                    h * k as f64 / STEPS as f64,
                    h * (k + 1) as f64 / STEPS as f64,
                );
                let (a, b) = (at(lo) > 0.0, at(hi) > 0.0);
                if a == b {
                    sum += if a { hi - lo } else { 0.0 };
                    continue;
                }
                let (from, to) = (lo, hi);
                for _ in 0..40 {
                    let m = (lo + hi) / 2.0;
                    if (at(m) > 0.0) == a { lo = m } else { hi = m }
                }
                sum += if a { lo - from } else { to - lo };
            }
        }
    }
    sum * w * d / (N * N) as f64
}

/// Cuts, keeps and joins the box, and holds each to `shared`'s volume.
/// The refusals, if any.
fn held(what: &str, solid: &Body, inside: Inside, size: [f64; 3], place: &Rigid) -> Vec<String> {
    let [w, d, h] = size;
    let tool = primitive::block(OpKey(2), w, d, h, place).unwrap().0;
    let both = shared(inside, size, place);
    let (whole, box_) = (volume(solid), w * d * h);
    // The estimate's own error, the tolerances of the cut's edges, and
    // the quadrature's of the whole solid.
    let slack = 2e-3 * both + 2e-8 * w * d + 1e-9 * whole;
    let mut refused = Vec::new();
    for (op, want) in [
        (BooleanOp::Intersect, both),
        (BooleanOp::Subtract, whole - both),
        (BooleanOp::Unite, whole + box_ - both),
    ] {
        match run(op, solid, &tool) {
            Ok(b) => {
                let got = volume(&b);
                assert!(
                    (got - want).abs() <= slack,
                    "{what}, {op:?}: {got:e} against {want:e}, off {:e} of a shared {both:e}",
                    got - want
                );
            }
            Err(e) => refused.push(format!("{what}, {op:?}: {e:?}")),
        }
    }
    refused
}

fn at(x: f64, y: f64, z: f64) -> Rigid {
    Rigid::translation(Vector3::new(x, y, z))
}

fn cone(r: f64, h: f64) -> (Body, impl Fn(Point3) -> f64 + Sync) {
    let body = primitive::cone(OpKey(1), r, h, &Rigid::IDENTITY).unwrap().0;
    (body, move |p: Point3| { let rho = math::hypot(p.x, p.y); (h * (1.0 - rho / r) - p.z).min(p.z) })
}
// Points beside each corner of the block, inside it, that must be in or out of the result: how many are wrong.
#[allow(dead_code)]
fn dropped(n: &str, a: &Body, b: &Body, c: &Body) -> usize {
    use ryukei::intersect::{Inclusion, point_in_body};
    let h: f64 = a.vertices().map(|v| a.vertex(v).unwrap().point.z).fold(f64::MIN, f64::max);
    let r: f64 = a.vertices().map(|v| a.vertex(v).unwrap().point).map(|p| p.x.hypot(p.y)).fold(0.0, f64::max);
    let out = |p: Point3| ((p.z - h * (1.0 - p.x.hypot(p.y) / r)) / (1.0 + (h / r) * (h / r)).sqrt()).max(-p.z);
    let mut wrong = 0;
    for v in b.vertices() {
        let p0 = b.vertex(v).unwrap().point; let away = out(p0); if away.abs() < 5e-8 { continue; }
        let mut dirs = Vec::new();
        for e in b.edges() { let e = b.edge(e).unwrap(); let o = if e.start == v { e.end } else if e.end == v { e.start } else { continue }; dirs.push(b.vertex(o).unwrap().point - p0); }
        let s = dirs.iter().map(|d| d.length() / 4.0).fold(away.abs() / 4.0, f64::min);
        let mut p = p0; for d in &dirs { p = p + *d * (s / d.length()); }
        if !(out(p) * away > 0.0 && out(p).abs() > 2e-8) { continue; }
        let want = match n { "int" => away < 0.0, "sub" => false, _ => true };
        let is = if c.faces().next().is_none() { Ok(Inclusion::Outside) } else { point_in_body(c, p) };
        match is { Ok(Inclusion::Inside) if !want => wrong += 1, Ok(Inclusion::Outside) if want => wrong += 1, _ => {} }
    }
    wrong
}
#[test]
fn zz_eight() {
    let mm = 1e-3;
    // cone r h, block, low corner (mm), offset (nm)
    let all: Vec<(f64, f64, [f64; 3], [f64; 3], Vec<f64>)> = vec![
        (100., 100., [46.4, 60.7, 45.], [-36.4, -60.7, 45.], vec![-100., -40., -20., -10., 0., 10., 25., 30., 40., 50., 100., 120., 150., 200., 1000.]),
        (10., 10., [0.1, 1.2, 4.], [1.9, 0., 4.], vec![40.]),
        (100., 50., [3.9, 8.1, 3.], [66.1, -8.1, 15.], vec![10.]),
        (100., 50., [13.4, 10.2, 23.8], [-8.4, -10.2, 23.7], vec![15.]),
        (100., 50., [9.7, 94.4, 3.], [60.3, 0., 12.], vec![15.]),
        (10., 10., [0.9, 7.2, 4.], [1.1, -7.2, 4.], vec![40.]),
        (20., 10., [0.3, 9., 1.6], [3.7, 0., 6.4], vec![15.]),
        (100., 100., [26.1, 27.7, 20.], [33.9, 0., 20.], vec![40.]),
    ];
    for (i, (r, h, s, o, es)) in all.into_iter().enumerate() {
        let (c, inside) = cone(r * mm, h * mm);
        let s = s.map(|v| v * mm);
        for e in es {
            let place = at(o[0] * mm, o[1] * mm, o[2] * mm + e * 1e-9);
            let b = primitive::block(OpKey(2), s[0], s[1], s[2], &place).unwrap().0;
            let both = shared(&inside, s, &place);
            let (va, vb) = (volume(&c), s[0] * s[1] * s[2]);
            let mut line = format!("L{i} e{e}:");
            for (n, op, want) in [("sub", BooleanOp::Subtract, va - both), ("int", BooleanOp::Intersect, both), ("uni", BooleanOp::Unite, va + vb - both)] {
                let tool = Tool { key: ToolKey(1), body: &b, place: Rigid::IDENTITY };
                line += &match boolean(OpKey(100), op, &c, &[tool]) {
                    Err(x) => format!(" {n} refused {}", format!("{x:?}").chars().filter(|c| c.is_alphanumeric()).collect::<String>().replace("InvalidBoolean", "").chars().take(11).collect::<String>()),
                    Ok((x, _)) => {
                        let v = if x.faces().next().is_none() { Ok(0.0) } else { mass(&x, 1.0, &MassOptions { chord: Some(1e-4), ..MassOptions::default() }).map(|m| m.volume.value()) };
                        let d = dropped(n, &c, &b, &x);
                        match v { Err(_) => format!(" {n} NOMASS"), Ok(v) => format!(" {n} {}{}", if (v - want).abs() <= 5e-3 * both + 1e-9 * va { "right" } else { "WRONG" }, if d > 0 { format!("/corner{d}") } else { String::new() }) }
                    }
                };
            }
            println!("{line}");
        }
    }
}
