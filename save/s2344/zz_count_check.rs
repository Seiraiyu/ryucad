//! Small flat-sided tools in curved sides (#2344). A plane and a cone meet
//! in a hyperbola whose stretch inside a small box was looked for at fixed
//! samples, and fell between two of them: subtracting the box returned the
//! whole cone, intersecting returned nothing or the whole box, and uniting
//! dropped the post, all as successes.
//!
//! `vol(A - B) + vol(A and B) = vol(A)` holds of a cut that was missed
//! altogether, so every volume here is also held to one found without the
//! kernel: lines through the tool, cut where the solid's formula changes
//! sign.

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
fn a_small_box_is_cut_into_a_cones_side() {
    all_held(0.010, 0.003, [1e-4, 1e-4, 2e-3], [3e-3, -5e-5, 1.5e-3]);
}

#[test]
fn a_two_millimetre_box_is_cut_into_a_large_cones_side() {
    all_held(0.1, 0.1, [2e-3, 2e-3, 0.03], [0.08, -1e-3, 0.01]);
}

/// The reviewer's post: uniting returned the bare cone, intersecting the
/// whole block.
#[test]
fn a_post_joined_to_a_cone_is_not_dropped() {
    all_held(0.1, 0.1, [2e-3, 2e-3, 0.2], [0.04, -3e-3, 5e-3]);
}

/// One side 0 to 0.2 mm past the plane through the axis: refused, or the
/// whole block for an intersection, on both sides of 0.1 mm.
#[test]
fn a_large_block_nearly_on_the_axis_plane_is_cut() {
    let all = [0.0, 9e-5, 1.1e-4, 1e-5, 5e-5, 1e-4, 2e-4];
    for &past in &all[..if cfg!(debug_assertions) { 3 } else { 7 }] {
        all_held(0.1, 0.1, [0.02, 0.05, 0.2], [0.04, -past, 5e-3]);
    }
}

/// A row of the issue's table: boxes of `widths` standing `rho` from the
/// axis, square to the radius and turned about their own axis. In a debug
/// build the first two widths, square.
fn row(r: f64, h: f64, rho: f64, widths: &[f64]) {
    let (body, inside) = cone(r, h);
    let some = if cfg!(debug_assertions) { 1 } else { 2 };
    for &w in &widths[..some + 1] {
        for turn in &[0.0, 30.0_f64][..some] {
            let (s, c) = math::sin_cos(turn.to_radians());
            let (x, y) = (Vector3::new(c, s, 0.0), Vector3::new(-s, c, 0.0));
            let (up, top) = (3.0 * w * (1.0 + h / r), h * (1.0 - rho / r));
            let floor = (top - up).max(top / 2.0);
            let o = Point3::new(rho, 0.0, floor) - (x + y) * (w / 2.0);
            let place = Rigid::from_frame(&Frame::new(o, Vector3::new(0.0, 0.0, 1.0), x).unwrap());
            let what = format!("cone {r} x {h}, {w} box at {rho}, turned {turn}");
            let refused = held(&what, &body, &inside, [w, w, top + up - floor], &place);
            assert_eq!(refused, Vec::<String>::new());
        }
    }
}

#[test]
fn boxes_near_a_flat_cones_axis() {
    row(0.010, 0.003, 1e-3, &[2e-5, 5e-5, 1e-4]);
}

#[test]
fn boxes_a_third_out_on_a_steep_cone() {
    row(0.010, 0.020, 3e-3, &[1e-5, 1e-4, 2e-4]);
}

#[test]
fn boxes_near_a_steep_cones_rim() {
    row(0.010, 0.020, 8e-3, &[1e-4, 3e-4, 5e-4]);
}

#[test]
fn boxes_near_a_large_cones_axis() {
    row(0.100, 0.100, 0.010, &[1e-4, 7e-4, 1e-3]);
}

#[test]
fn boxes_a_third_out_on_a_large_cone() {
    row(0.100, 0.100, 0.030, &[1e-4, 1e-3, 2e-3]);
}

#[test]
fn boxes_near_a_large_cones_rim() {
    row(0.100, 0.100, 0.080, &[1e-4, 2e-3, 5e-3]);
}

/// A solid, a point on its side and the outward normal there.
fn curved(
    kind: usize,
    k: f64,
    t: f64,
) -> (Body, Box<dyn Fn(Point3) -> f64 + Sync>, Point3, Vector3) {
    let r = 0.02;
    let id = Rigid::IDENTITY;
    match kind {
        // Cones, from flat to steep.
        0 => {
            let h = r * k;
            let (body, inside) = cone(r, h);
            let p = Point3::new(r * t, 0.0, h * (1.0 - t));
            (body, Box::new(inside), p, Vector3::new(k, 0.0, 1.0))
        }
        // Frustums.
        1 => {
            let (h, r1) = (r * k, 0.4 * r);
            let body = primitive::frustum(OpKey(1), r, r1, h, &id).unwrap().0;
            let at = move |z: f64| r + (r1 - r) * z / h;
            let inside = move |p: Point3| (at(p.z) - math::hypot(p.x, p.y)).min(p.z).min(h - p.z);
            let p = Point3::new(at(h * t), 0.0, h * t);
            (body, Box::new(inside), p, Vector3::new(h, 0.0, r - r1))
        }
        2 => {
            let h = r * k;
            let body = primitive::cylinder(OpKey(1), r, h, &id).unwrap().0;
            let inside = move |p: Point3| (r - math::hypot(p.x, p.y)).min(p.z).min(h - p.z);
            (
                body,
                Box::new(inside),
                Point3::new(r, 0.0, h * t),
                Vector3::new(1.0, 0.0, 0.0),
            )
        }
        3 => {
            let body = primitive::sphere(OpKey(1), r, &id).unwrap().0;
            let inside = move |p: Point3| r - p.to_vector().length();
            let (s, c) = math::sin_cos(1.4 * t);
            let n = Vector3::new(c, 0.0, s);
            (body, Box::new(inside), Point3::ORIGIN + n * r, n)
        }
        _ => {
            let q = 0.3 * r;
            let body = primitive::torus(OpKey(1), r, q, &id).unwrap().0;
            let inside = move |p: Point3| {
                let d = math::hypot(p.x, p.y) - r;
                q - math::hypot(d, p.z)
            };
            let (s, c) = math::sin_cos(3.0 * t);
            let n = Vector3::new(c, 0.0, s);
            (body, Box::new(inside), Point3::new(r, 0.0, 0.0) + n * q, n)
        }
    }
}


#[test]
fn zz_count() {
    use rayon::prelude::*;
    let rows: Vec<String> = (0u64..1500).into_par_iter().map(|case| {
        let mut seed = case.wrapping_mul(0x2545_f491_4f6c_dd1d) + 7;
        let mut next = || { seed = seed.wrapping_add(0x9e37_79b9_7f4a_7c15); let mut z = seed; z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9); z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb); ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64 };
        let mut b = |lo: f64, hi: f64| lo + (hi - lo) * next();
        let kind = (case % 5) as usize;
        let (steep, t, size, slim, turn) = (b(-1.2, 1.2), b(0.1, 0.9), b(-3.5, -1.0), b(0.3, 1.0), b(0.0, 6.3));
        let (tilt, off) = ((b(-0.4, 0.4), b(-0.4, 0.4)), (b(0.0, 1.0), b(0.0, 1.0)));
        let square = b(0.0, 1.0) < 0.5;
        let (body, inside, p, n) = curved(kind, math::exp(steep), t);
        let w = 0.02 * math::exp(size * core::f64::consts::LN_10);
        let (d, h) = (w * slim, 6.0 * w);
        let up = if square && n.z > 0.2 { Vector3::new(0.0, 0.0, 1.0) } else { n * (1.0 / n.length()) + Vector3::new(0.0, tilt.0, tilt.1) };
        let f = Frame::new(p, up, Vector3::new(0.0, 1.0, 0.0)).unwrap();
        let a = if square { 0.0 } else { turn };
        let x = f.x().get() * math::cos(a) + f.y().get() * math::sin(a);
        let o = p - f.z().get() * (h / 2.0);
        let g = Frame::new(o, up, x).unwrap();
        let o = o - g.x().get() * (w * off.0) - g.y().get() * (d * off.1);
        let place = Rigid::from_frame(&Frame::new(o, up, x).unwrap());
        let tool = primitive::block(OpKey(2), w, d, h, &place).unwrap().0;
        let both = shared(&*inside, [w, d, h], &place);
        let (whole, bx) = (volume(&body), w * d * h);
        let slack = 2e-3 * both + 2e-8 * w * d + 1e-9 * whole;
        let mut l = format!("CASE {case} k{kind}");
        for (op, want) in [(BooleanOp::Intersect, both), (BooleanOp::Subtract, whole - both), (BooleanOp::Unite, whole + bx - both)] {
            l += match boolean(OpKey(100), op, &body, &[Tool { key: ToolKey(1), body: &tool, place: Rigid::IDENTITY }]) {
                Err(e) => { let e = format!("{e:?}"); if e.contains("Uncertain") { " refU" } else if e.contains("NonManifold") { " refN" } else { " ref?" } }
                Ok((b, _)) => if (volume(&b) - want).abs() <= slack { " right" } else { " WRONG" },
            };
        }
        l
    }).collect();
    println!("{}", rows.join("\n"));
}
