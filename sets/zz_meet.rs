//! Boxes with an edge down a cone's axis, through its tip (#2354), whose
//! floor's corner stands within nanometres of the cone's side (#2351).
//! Judged by points beside the box's corners, by shells and by volume.
#[path = "turns/pm.rs"] mod pm; use pm::Pm as _;
use ryukei::boolean::{BooleanOp, Tool, ToolKey};
#[path = "turns/mod.rs"] mod turns; use turns::boolean;
use ryukei::geom::{Point3, Rigid, UnitVector3, Vector3};
use ryukei::intersect::{Inclusion, point_in_body};
use ryukei::measure::{MassOptions, mass};
use ryukei::name::OpKey;
use ryukei::primitive;
use ryukei::topo::Body;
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

/// The part of the quarter wedge box [0,w]x[0,d], from z0 up, in the cone.
fn shared(r: f64, h: f64, w: f64, d: f64, z0: f64) -> f64 {
    let (up, k) = (h - z0, h / r);
    let r0 = up / k;
    let corner = d.patan2(w);
    let mut cuts = vec![0.0, corner, std::f64::consts::FRAC_PI_2];
    if r0 > w { cuts.push((w / r0).pacos()); }
    if r0 > d { cuts.push((d / r0).pasin()); }
    cuts.sort_by(f64::total_cmp);
    let f = |t: f64| {
        let q = if t < corner { w / t.pcos() } else { d / t.psin() }.min(r0);
        up * q * q / 2.0 - k * q * q * q / 3.0
    };
    cuts.windows(2).map(|c| {
        let n = 400;
        let s = (c[1] - c[0]) / n as f64;
        if s <= 0.0 { return 0.0; }
        // Midpoints: no angle falls on a corner.
        (0..n).map(|i| { let a = c[0] + s * i as f64; let g = 0.5 / 3f64.sqrt(); (f(a + s * (0.5 - g)) + f(a + s * (0.5 + g))) * s / 2.0 }).sum::<f64>()
    }).sum()
}
fn out(r: f64, h: f64, p: Point3) -> f64 {
    let rho = (p.x * p.x + p.y * p.y).sqrt();
    (p.z - h * (1.0 - rho / r)) / (1.0 + (h / r) * (h / r)).sqrt()
}
#[test]
fn zz_meet() {
    let part = std::env::var("PART").unwrap_or("0/1".into());
    let (p, n) = part.split_once('/').unwrap();
    let (p, n): (usize, usize) = (p.parse().unwrap(), n.parse().unwrap());
    let mut i = 0;
    for (r, h) in [(0.0025, 0.1), (0.0064, 0.3045), (0.01, 0.05), (0.01, 0.01), (0.1, 0.03)] {
    for fw in [0.15, 0.45, 0.8] { for fd in [0.4, 1.0, 3.0] {
    for long in [0.2 * h, 1.0, 3.0] { for off in [0.0, 3e-9, 1e-6] { for turn in [0.0f64, 1.1] {
    for e in [-1000.0, -100.0, -50.0, -25.0, -10.0, 0.0, 10.0, 25.0, 50.0, 100.0, 1000.0] {
        i += 1;
        if i % n != p { continue; }
        one(&format!("r{r}h{h}w{fw}d{fd}l{long}o{off:e}t{turn}e{e}"), r, h, [fw * r, fd * fw * r], long, off, turn, e * 1e-9);
    }}}}}}}
}
fn one(name: &str, r: f64, h: f64, [w, d]: [f64; 2], long: f64, off: f64, turn: f64, e: f64) {
    let z0 = h * (1.0 - w / r) + e;
    let l = h + long - z0;
    let cone = primitive::cone(OpKey(1), r, h, &Rigid::IDENTITY).unwrap().0;
    let block = primitive::block(OpKey(2), w, d, l, &Rigid::IDENTITY).unwrap().0;
    let place = Rigid::rotation(UnitVector3::Z, turn).then_after(&Rigid::translation(Vector3::new(off, off, z0)));
    let mut points: Vec<(Point3, bool)> = Vec::new();
    let mut proud = f64::MIN;
    for k in 0..8 {
        let [i, j, m] = [k & 1, k >> 1 & 1, k >> 2].map(|b| b as f64);
        let v = Point3::new(off + i * w, off + j * d, z0 + m * l);
        let away = out(r, h, v);
        proud = proud.max(away);
        if away.abs() < 5e-8 { continue; }
        let s = (away.abs() / 4.0).min(w.min(d).min(l) / 4.0);
        let p = v + Vector3::new(s * (1.0 - 2.0 * i), s * (1.0 - 2.0 * j), s * (1.0 - 2.0 * m));
        if out(r, h, p) * away > 0.0 && out(r, h, p).abs() > 2e-8 {
            points.push((Rigid::rotation(UnitVector3::Z, turn).apply_point(p), away < 0.0));
        }
    }
    let both = shared(r, h, w, d, z0);
    let (vc, vb) = (std::f64::consts::PI * r * r * h / 3.0, w * d * l);
    for op in [BooleanOp::Intersect, BooleanOp::Subtract, BooleanOp::Unite] {
        let state = match boolean(OpKey(100), op, &cone, &[Tool { key: ToolKey(1), body: &block, place }]) {
            Err(e) => format!("refused_{}", format!("{e:?}").chars().skip(15).take(9).collect::<String>().trim()),
            Ok((x, _)) => {
                let empty = x.faces().next().is_none();
                let (mut wrong, mut unsure) = (0, 0);
                for &(p, in_cone) in &points {
                    let want = match op { BooleanOp::Intersect => in_cone, BooleanOp::Subtract => false, BooleanOp::Unite => true };
                    match if empty { Ok(Inclusion::Outside) } else { point_in_body(&x, p) } {
                        Ok(Inclusion::Inside) => wrong += usize::from(!want),
                        Ok(Inclusion::Outside) => wrong += usize::from(want),
                        _ => unsure += 1,
                    }
                }
                let closed = op == BooleanOp::Subtract && x.shells().count() > 1;
                let want = match op { BooleanOp::Intersect => both, BooleanOp::Subtract => vc - both, BooleanOp::Unite => vc + vb - both };
                let v = if empty { 0.0 } else { volume(&x) };
                // An edge moved by `off`, and 20 nm on the faces it cuts.
                let slack = (off + 2e-8) * 4.0 * (w + d) * (h - z0) + 1e-9 * want + 2e-6 * both;
                let s = if wrong > 0 || closed { "DROPPED" } else if (v - want).abs() > slack { "WRONGVOL" } else if unsure > 0 { "unsure" } else { "holds" };
                format!("{s} {:016x} {v:.9e} {want:.9e}", v.to_bits())
            }
        };
        println!("CASE {op:?} {name} {proud:.3e} {state}");
    }
}
