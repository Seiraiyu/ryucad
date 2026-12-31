//! Random tools passing a cone's tip near and far; answers judged by formula.
use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
use ryukei::check::check;
use ryukei::geom::{Frame, Point3, Rigid, Vector3};
use ryukei::intersect::{Inclusion, point_in_body};
use ryukei::name::OpKey;
use ryukei::primitive;
use ryukei_testkit::Lcg;
fn in_cone(r: f64, h: f64, p: Point3) -> f64 {
    let s = (r * r + h * h).sqrt();
    (((h - p.z) * r - (p.x * p.x + p.y * p.y).sqrt() * h) / s).min(p.z)
}
#[test]
fn survey() {
    let env = |k: &str, d: u64| std::env::var(k).ok().and_then(|x| x.parse().ok()).unwrap_or(d);
    let (n, shard) = (env("N", 100), env("SHARD", 0));
    let next = std::sync::atomic::AtomicU64::new(0);
    std::thread::scope(|sc| { for _ in 0..4 { sc.spawn(|| loop {
        let i = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if i >= n { break }
        let seed = shard * 1_000_000 + i;
        let mut g = Lcg::new((0x2723 + seed).wrapping_mul(0x9E3779B97F4A7C15));
        let mut f = |lo: f64, hi: f64| lo + (hi - lo) * g.next_f64(0., 1.);
        let (r, h) = (f(0.004, 0.04), f(0.005, 0.08));
        let kind = (f(0., 0.999) * 3.) as u32;
        let tr = r * f(0.05, 1.2);
        let miss = match (f(0., 0.999) * 6.) as u32 {
            0 => 0., 1 | 2 => f(-1.2e-8, 1.2e-8), 3 => f(-1e-6, 1e-6), 4 => f(-1e-3, 1e-3), _ => f(-1., 1.) * r };
        // direction out of the tip to the tool's surface
        let (a, e, w) = (f(-3.14, 3.14), f(-1.57, 1.57), f(-3.14, 3.14));
        let sc = ryukei::math::sin_cos;
        let ((sa, ca), (se, ce), (sw, cw)) = (sc(a), sc(e), sc(w));
        let out = Vector3::new(ce * ca, ce * sa, se);
        let side = Vector3::new(-sa, ca, 0.);
        let axis = side * cw + out.cross(side) * sw;
        let o = Point3::new(0., 0., h) + out * (tr + miss);
        let place = Rigid::from_frame(&Frame::new(o, axis, out).unwrap());
        let len = 0.4;
        let slope = f(0.02, 0.4);
        let (tool, inside): (_, Box<dyn Fn(Point3) -> f64>) = match kind {
            0 => (primitive::cylinder(OpKey(2), tr, len, &Rigid::translation(Vector3::new(0., 0., -len / 2.))).unwrap().0,
                Box::new(move |q: Point3| (tr - (q.x * q.x + q.y * q.y).sqrt()).min(len / 2. - q.z.abs()))),
            1 => (primitive::sphere(OpKey(2), tr, &Rigid::IDENTITY).unwrap().0,
                Box::new(move |q: Point3| tr - (q.x * q.x + q.y * q.y + q.z * q.z).sqrt())),
            _ => { let ht = 2. * tr / slope; // a cone, radius tr at its middle, there its side passes the tip
                (primitive::cone(OpKey(2), 2. * tr, ht, &Rigid::translation(Vector3::new(0., 0., -ht / 2.))).unwrap().0,
                Box::new(move |q: Point3| in_cone(2. * tr, ht, q + Vector3::new(0., 0., ht / 2.)))) }
        };
        let cone = primitive::cone(OpKey(1), r, h, &Rigid::IDENTITY).unwrap().0;
        let inv = place.inverse();
        let pts: Vec<Point3> = (0..400).map(|k| {
            let z = if k % 2 == 0 { h - 0.4 * h * f(0., 1.) * f(0., 1.) } else { f(-0.05, 1.05) * h };
            let q = 1.2 * (h - z).max(0.02 * h) * r / h;
            Point3::new(f(-q, q), f(-q, q), z) }).collect();
        let swap = f(0., 1.) < 0.3;
        for op in [BooleanOp::Subtract, BooleanOp::Intersect, BooleanOp::Unite] {
            let res = if swap { boolean(OpKey(9), op, &tool, &[Tool { key: ToolKey(1), body: &cone, place: inv }]) }
                else { boolean(OpKey(9), op, &cone, &[Tool { key: ToolKey(1), body: &tool, place }]) };
            let said = match res {
                Err(e) => format!("ERR {}", format!("{e:?}").chars().take(70).collect::<String>()),
                Ok((b, _)) => {
                    let mut wrong = 0; let mut unknown = 0;
                    for &p in &pts {
                        let (x, y) = (in_cone(r, h, p), inside(inv.apply_point(p)));
                        if x.abs() < 1e-6 || y.abs() < 1e-6 { continue }
                        let (x, y) = (x > 0., y > 0.);
                        let want = match op { BooleanOp::Subtract => if swap { y && !x } else { x && !y }, BooleanOp::Intersect => x && y, BooleanOp::Unite => x || y };
                        let at = if swap { inv.apply_point(p) } else { p };
                        match point_in_body(&b, at) { Ok(i) => if (i == Inclusion::Inside) != want { wrong += 1 }, Err(_) => unknown += 1 }
                    }
                    let c = check(&b).len();
                    if wrong > 0 { format!("WRONG {wrong}/{unknown}/{c}") } else if c > 0 { format!("INVALID {c}") } else { format!("OK f{} e{} u{unknown}", b.faces().count(), b.edges().count()) }
                }
            };
            println!("CASE {seed} {op:?} kind{kind} swap{swap} miss {miss:.3e} | {said}");
        }
    }); } });
}
