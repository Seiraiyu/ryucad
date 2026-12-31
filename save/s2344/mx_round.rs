#![allow(warnings)]
// Small flat-sided tools in curved sides (#2344). A plane and a cone meet
// in a hyperbola whose stretch inside a small box was looked for at fixed
// samples, and fell between two of them: subtracting the box returned the
// whole cone, intersecting returned nothing or the whole box, and uniting
// dropped the post, all as successes.
//
// `vol(A - B) + vol(A and B) = vol(A)` holds of a cut that was missed
// altogether, so every volume here is also held to one found without the
// kernel: lines through the tool, cut where the solid's formula changes
// sign.

use proptest::prelude::*;
use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
use ryukei::check::{check, check_intersections};
use ryukei::geom::{Frame, Point3, Rigid, Vector3};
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
        chord: Some(1e-4),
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
    (body, move |p: Point3| {
        let rho = math::hypot(p.x, p.y);
        (h * (1.0 - rho / r) - p.z).min(p.z)
    })
}

fn all_held(r: f64, h: f64, size: [f64; 3], o: [f64; 3]) {
    let (body, inside) = cone(r, h);
    let refused = held("cone", &body, &inside, size, &at(o[0], o[1], o[2]));
    assert_eq!(refused, Vec::<String>::new());
}

#[test]
fn zz_round() {
    let mm = |x: f64| x / 1000.0;
    let rd = |v: f64| (v * 1e6).round() / 1e6;
    let p: usize = std::env::var("P").unwrap().parse().unwrap();
    let cones = [(100.0f64, 30.0f64), (100., 100.), (50., 100.), (20., 10.), (10., 10.), (50., 20.), (30., 40.)];
    let (r, h) = cones[p / 5]; let f = [0.2f64, 0.4, 0.5, 0.6, 0.8][p % 5];
    for (w, d, y) in [(2.8f64, 0.8f64, -0.16f64), (2., 2., -1.), (5., 4., -1.), (1., 3., -1.5)] { for l in [0.4f64, 0.25, 0.5] {
        let top: f64 = h * (1.0 - f); let x1: f64 = f * r; let ll = rd(top * l); if x1 < w { continue; }
        let c = primitive::cone(OpKey(1), mm(r), mm(h), &Rigid::IDENTITY).unwrap().0;
        for (side, x0) in [("in", rd(x1 - w)), ("out", rd(x1))] {
            let z0 = rd(top - ll);
            let place = at(mm(x0), mm(y), mm(z0)); let size = [mm(w), mm(d), mm(ll)];
            let b = primitive::block(OpKey(2), size[0], size[1], size[2], &place).unwrap().0;
            let (rr, hh) = (mm(r), mm(h));
            let inside = move |p: Point3| { let rho = math::hypot(p.x, p.y); (hh * (1.0 - rho / rr) - p.z).min(p.z) };
            let both = shared(&inside, size, &place); let bx = size[0] * size[1] * size[2]; let whole = std::f64::consts::PI * rr * rr * hh / 3.0;
            for (op, want) in [(BooleanOp::Subtract, whole - both), (BooleanOp::Intersect, both), (BooleanOp::Unite, whole + bx - both)] {
                let v: String = match boolean(OpKey(100), op, &c, &[Tool { key: ToolKey(1), body: &b, place: Rigid::IDENTITY }]) {
                    Err(e) => format!("refused{}", format!("{e:?}").chars().skip(15).take(9).collect::<String>().trim_end_matches(' ')),
                    Ok((x, _)) => { meshx(&format!("{side}_{op:?}_r{r}h{h}_{w}x{d}x{ll}_at({x0},{y},{z0})"), &x); if !check(&x).is_empty() || !check_intersections(&x).is_empty() { "BAD".into() } else { match if x.faces().next().is_none() { Some(0.0) } else { mass(&x, 1.0, &MassOptions { chord: Some(1e-4), ..MassOptions::default() }).ok().map(|m| m.volume.value()) } { None => "NOMASS".into(), Some(g) if (g - want).abs() <= 4e-3 * both + 1e-7 * (size[0] * size[1] + size[0] * size[2] + size[1] * size[2]) + 1e-9 * whole => "right".into(), _ => "WRONG".into() } } } };
                println!("RND {side}_{op:?}_r{r}h{h}_{w}x{d}x{ll}_at({x0},{y},{z0}) {v}");
            }
        }
    } }
}

#[allow(dead_code)]
fn meshx(key: &str, x: &ryukei::topo::Body) { let l = std::fs::read_to_string("/tmp/s2344/newlist").unwrap(); if !l.lines().any(|k| k == key) { return; }
 use ryukei::mesh::*; let f: Vec<_> = [1e-4, 1e-5, 2e-6].iter().map(|&c| tessellate(x, &MeshParams::new(c, 0.5)).map_or_else(|e| format!("{e:?}"), |m| if m.faults.is_empty() { "ok".into() } else { format!("{:?}", m.faults) })).collect();
 println!("MESHX {} {key} check {} cross {}", f.join(" "), ryukei::check::check(x).len(), ryukei::check::check_intersections(x).len()); }
