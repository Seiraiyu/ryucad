//! Scratch: holes leaning over in cones, each at many turns about its own
//! axis, every result judged at points by the solids' own formulas.
//! HOLES (default 40), TURNS (24), SEED, POINTS (150), RAYON_NUM_THREADS.
#[path = "turns/mod.rs"] mod turns;
use rayon::prelude::*;
use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
use ryukei::check::{check, check_intersections};
use ryukei::geom::{Curve, Frame, Point3, Rigid, Vector3};
use ryukei::intersect::{Inclusion, point_in_body};
use ryukei::name::OpKey;
use ryukei::primitive;
use ryukei_testkit::Lcg;
/// Whether a spline edge turns back on itself.
fn back(b: &ryukei::topo::Body) -> bool {
    b.edges().any(|e| {
        let Some(Curve::Nurbs(c)) = b.curve(b.edge(e).unwrap().curve) else { return false };
        let mut last: Option<Vector3> = None;
        let mut bad = false;
        for w in c.knots().flat().windows(2).filter(|w| w[1] > w[0]) {
            for k in 0..8 {
                let d = c.eval(w[0] + (w[1] - w[0]) * f64::from(k) / 8.0).d1;
                bad |= last.is_some_and(|l| l.dot(d) <= 0.0);
                last = Some(d);
            }
        }
        bad
    })
}
fn env(k: &str, d: u64) -> u64 {
    std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(d)
}
#[test]
fn leaning() {
    let (holes, turns, n) = (env("HOLES", 40), env("TURNS", 24), env("POINTS", 150));
    let seed = env("SEED", 1);
    let rows: Vec<String> = (0..holes * turns)
        .into_par_iter()
        .map(|k| {
            let (i, turn) = (k / turns, k % turns);
            let mut g = Lcg::new(seed * 1_000_003 + i);
            for _ in 0..8 {
                g.next_f64(0.0, 1.0);
            }
            // Base radius 5 mm to 200 mm; height 0.5 to 3 of it.
            let base = 0.005 * ryukei::math::exp(g.next_f64(0.0, 1.0) * 3.688_879_454);
            let tall = base * g.next_f64(0.5, 3.0);
            let r = base * 0.004 * ryukei::math::exp(g.next_f64(0.0, 1.0) * 2.7);
            // Leaving through the side at a shallow angle: at a point on it,
            // 0.3 to 5 degrees off the tangent plane, up to 40 degrees round
            // from straight up.
            let zc = tall * g.next_f64(0.1, 0.8);
            let slant = (base * base + tall * tall).sqrt();
            let up = Vector3::new(-base / slant, 0.0, tall / slant);
            let inward = Vector3::new(-tall / slant, 0.0, -base / slant);
            let off = g.next_f64(0.3, 5.0);
            let (so, co) = ryukei::math::sin_cos(off.to_radians());
            let (sr, cr) = ryukei::math::sin_cos(g.next_f64(-40.0, 40.0).to_radians());
            let z = (up * cr + Vector3::new(0.0, 1.0, 0.0) * sr) * co + inward * so;
            let lean = off;
            let o = Point3::new(base * (1.0 - zc / tall), 0.0, zc);
            let x0 = z.cross(Vector3::new(0.0, 0.0, 1.0));
            let x0 = x0 / x0.length();
            let y0 = z.cross(x0);
            let a = (turn as f64) * core::f64::consts::TAU / (turns as f64) + 0.01;
            let (s, c) = ryukei::math::sin_cos(a);
            let len = 6.0 * (base + tall);
            let cone = primitive::cone(OpKey(1), base, tall, &Rigid::IDENTITY).unwrap().0;
            let mid = Rigid::translation(Vector3::new(0.0, 0.0, -len / 2.0));
            let rod = primitive::cylinder(OpKey(5), r, len, &mid).unwrap().0;
            let place = Rigid::from_frame(&Frame::new(o, z, x0 * c + y0 * s).unwrap());
            let dc = |p: Point3| {
                let q = (p.x * p.x + p.y * p.y).sqrt();
                (((tall - p.z) * base - q * tall) / slant).min(p.z)
            };
            // Points about the rod's axis, by formula, along the cone's reach.
            let reach = base + tall;
            let mut h = Lcg::new(77 + i);
            let mut pts = Vec::new();
            for _ in 0..n * 20 {
                let t = h.next_f64(-reach, reach);
                let (u, v): (f64, f64) = (h.next_f64(-1.4, 1.4) * r, h.next_f64(-1.4, 1.4) * r);
                let p = o + z * t + x0 * u + y0 * v;
                let dr = r - (u * u + v * v).sqrt();
                let d = dc(p);
                if d.abs() > 1e-6 && dr.abs() > 1e-6_f64.min(0.01 * r) && d > -3.0 * r {
                    pts.push((p, d > 0.0, dr > 0.0));
                }
                if pts.len() as u64 == n {
                    break;
                }
            }
            let both = pts.iter().filter(|p| p.1 && p.2).count();
            let mut line = format!(
                "L {i} {turn} base{:.1}mm h/r{:.2} bore{:.3}mm off{:.2} pts{}/{both}",
                base * 1e3, tall / base, r * 2e3, lean, pts.len()
            );
            for op in [BooleanOp::Subtract, BooleanOp::Intersect, BooleanOp::Unite] {
                let t = Tool { key: ToolKey(1), body: &rod, place };
                line += &match boolean(OpKey(100), op, &cone, &[t]) {
                    Err(_) => " refused".to_string(),
                    Ok((b, _)) => {
                        let mut wrong = 0;
                        for &(p, ic, ir) in &pts {
                            let want = match op {
                                BooleanOp::Subtract => ic && !ir,
                                BooleanOp::Intersect => ic && ir,
                                BooleanOp::Unite => ic || ir,
                            };
                            match point_in_body(&b, p) {
                                Ok(got) if (got == Inclusion::Inside) == want => {}
                                _ => wrong += 1,
                            }
                        }
                        let f = b.faces().count();
                        let lost = match op {
                            BooleanOp::Subtract => f == cone.faces().count(),
                            BooleanOp::Intersect => f == 0,
                            BooleanOp::Unite => f <= 3,
                        };
                        if wrong > 0 && lost { format!(" LOST:{wrong}") }
                        else if wrong > 0 { format!(" WRONG:{wrong}") }
                        else if !check(&b).is_empty() { " INVALID".into() }
                        else {
                            if env("MEASURE", 0) == 1 { let q = turns::measured(&b); line += &format!(" M:{},{},{},{:e}", q.0, q.1, q.2, q.3); continue; }
let (k, m) = (back(&b), !check_intersections(&b).is_empty());
                            match (k, m) {
                                (false, false) => " right".into(),
                                _ => format!(" BACK:{}{}", if k { "turns" } else { "" }, if m { "+meets" } else { "" }),
                            }
                        }
                    }
                };
            }
            line
        })
        .collect();
    for l in rows {
        println!("{l}");
    }
}
