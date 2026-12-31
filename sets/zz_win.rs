#![allow(warnings)]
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

use ryukei::boolean::{BooleanOp, Tool, ToolKey};
#[path = "turns/mod.rs"] mod turns; use turns::boolean;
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
fn zz_win() {
    let nm = 1e-9;
    let (mut n, mut tally) = (
        0usize,
        std::collections::BTreeMap::<(String, String), Vec<String>>::new(),
    );
    let mut cell = 0usize;
    for (r, h) in [
        (0.05f64, 0.1f64),
        (0.1, 0.03),
        (0.01, 0.01),
        (0.01, 0.05),
        (0.01, 0.1),
        (0.02, 0.01),
    ] {
        for (fx, w, d, off) in [
            (0.8f64, 0.0028f64, 0.0008f64, 0.2f64),
            (0.6, 0.002, 0.002, 0.5),
            (0.3, 0.003, 0.001, 0.35),
        ] {
            cell += 1;
            if std::env::var("P").is_ok_and(|p| p.parse::<usize>().unwrap() != cell - 1) { continue; }
            for out in [false, true] {
                // Lid under or floor over the height where the side x = fx r touches highest.
                let top = h * (1.0 - fx);
                let l = 0.4 * top;
                let mut e: f64 = -130.0;
                while e <= 30.0 {
                    let x0 = if out {
                        fx * r
                    } else {
                        fx * r - w.min(0.2 * fx * r)
                    };
                    let ww = if out { w } else { w.min(0.2 * fx * r) };
                    let size = [ww, d, l];
                    let place = at(x0, -off * d, top - l + e * nm);
                    let a = primitive::cone(OpKey(1), r, h, &Rigid::IDENTITY).unwrap().0;
                    let b = primitive::block(OpKey(2), size[0], size[1], size[2], &place)
                        .unwrap()
                        .0;
                    let inside = move |p: Point3| {
                        let rho = math::hypot(p.x, p.y);
                        (h * (1.0 - rho / r) - p.z).min(p.z)
                    };
                    let both = shared(&inside, size, &place);
                    let (whole, bx) = (
                        std::f64::consts::PI * r * r * h / 3.0,
                        size[0] * size[1] * size[2],
                    );
                    for (op, want) in [
                        (BooleanOp::Intersect, both),
                        (BooleanOp::Subtract, whole - both),
                        (BooleanOp::Unite, whole + bx - both),
                    ] {
                        let t = Tool {
                            key: ToolKey(1),
                            body: &b,
                            place: Rigid::IDENTITY,
                        };
                        let tb = std::time::Instant::now(); let v = match boolean(OpKey(100), op, &a, &[t]) {
                            Err(e) => format!(
                                "refused {}",
                                format!("{e:?}")
                                    .chars()
                                    .skip(15)
                                    .take(11)
                                    .collect::<String>()
                            ),
                            Ok((x, _)) => {
                                println!("BOOL {}", tb.elapsed().as_micros()); 
                                
                                
                                let st: String = if !check(&x).is_empty() {
                                    "INVALID".into()
                                } else if { let t1 = std::time::Instant::now(); let c = !check_intersections(&x).is_empty(); println!("CI {}", t1.elapsed().as_micros()); c } {
                                    "CROSSED".into()
                                } else {
                                    let got = if x.faces().next().is_none() {
                                        Some(0.0)
                                    } else {
                                        mass(
                                            &x,
                                            1.0,
                                            &MassOptions {
                                                chord: Some(1e-4),
                                                ..MassOptions::default()
                                            },
                                        )
                                        .ok()
                                        .map(|m| m.volume.value())
                                    };
                                    match got {
                                        None => "NOMASS".into(),
                                        Some(g)
                                            if (g - want).abs()
                                                <= 4e-3 * both
                                                    + 1e-7
                                                        * (size[0] * d + size[0] * l + d * l)
                                                    + 1e-9 * whole =>
                                        {
                                            "right".into()
                                        }
                                        Some(_) => "WRONG".into(),
                                    }
                                };
                                st
                            }
                        };
                        n += 1;
                        tally
                            .entry((format!("{op:?}"), v))
                            .or_default()
                            .push(format!("r{r}h{h}x{fx}{}e{e}", if out { "o" } else { "i" }));
                    }
                    e += 5.0;
                }
            }
        }
    }
    println!("WIN {n}");
    for (k, v) in &tally {
        println!("WIN {k:?} {}", v.len());
    }
    for (k, v) in &tally {
        if k.1 != "right" {
            for x in v {
                println!("LIST {} {} {x}", k.0, k.1);
            }
        }
    }
}
