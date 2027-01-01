#![allow(warnings)]
// Round-number cases of parts under a micrometre: what each boolean gives, against the exact shape.
use ryukei::boolean::{BooleanOp::*, Tool, ToolKey, boolean}; use ryukei::geom::*; use ryukei::name::OpKey; use ryukei::topo::Body; use ryukei::primitive; use ryukei::intersect::{Inclusion, point_in_body}; use ryukei_testkit::Lcg;
fn run(what: &str, solid: &Body, sd: &dyn Fn(Point3) -> f64, size: [f64; 3], place: Rigid) {
    let b = primitive::block(OpKey(2), size[0], size[1], size[2], &Rigid::IDENTITY).unwrap().0; let inv = place.inverse();
    let bd = |p: Point3| { let q = inv.apply_point(p); (0..3).map(|i| { let c = [q.x, q.y, q.z][i]; c.min(size[i] - c) }).fold(f64::MAX, f64::min) };
    let mut out = String::new();
    for (n, op) in [("intersect", Intersect), ("unite", Unite), ("subtract", Subtract)] {
        let got = match boolean(OpKey(9), op, solid, &[Tool { key: ToolKey(1), body: &b, place }]) { Ok((x, _)) => x, Err(e) => { out += &format!(" {n}: refused;"); continue } };
        let mut g = Lcg::new(5); let (mut asked, mut bad, mut deep, mut eg) = (0, 0, 0f64, Point3::ORIGIN);
        for _ in 0..1500 { let mut u = || g.next_f64(-0.1, 1.1); let p = place.apply_point(Point3::new(size[0] * u(), size[1] * u(), size[2] * u()));
            let (a, c) = (sd(p), bd(p)); let near = a.abs().min(c.abs()); if near < 2e-8 { continue } let (a, c) = (a > 0.0, c > 0.0);
            let want = match op { Intersect => a && c, Unite => a || c, _ => a && !c };
            let is = if got.faces().next().is_none() { false } else { match point_in_body(&got, p) { Ok(Inclusion::Inside) => true, Ok(Inclusion::Outside) => false, _ => continue } };
            asked += 1; if is != want { bad += 1; if near > deep { deep = near; eg = p } } }
        out += &format!(" {n}: f{} {bad}/{asked} wrong, by up to {:.0} nm at {eg:?};", got.faces().count(), deep * 1e9);
    }
    println!("TOUCH {what} |{out}");
}
#[test] fn touch() {
    let r = 0.005; let t = |x, y, z| Rigid::translation(Vector3::new(x, y, z)); let u = 1e-6;
    let ball = primitive::sphere(OpKey(1), r, &Rigid::IDENTITY).unwrap().0; let rod = primitive::cylinder(OpKey(1), r, 0.02, &t(0.0, 0.0, -0.01)).unwrap().0; let ring = primitive::torus(OpKey(1), r, 0.0015, &Rigid::IDENTITY).unwrap().0;
    let h = |x: f64, y: f64| x.hypot(y);
    let solids: [(&str, &Body, &dyn Fn(Point3) -> f64, f64); 3] = [("sphere", &ball, &|p| r - (p - Point3::ORIGIN).length(), r), ("cylinder", &rod, &|p| r - h(p.x, p.y), r), ("torus", &ring, &|p| 0.0015 - h(h(p.x, p.y) - r, p.z), r + 0.0015)];
    for (n, b, sd, top) in solids {
        // the box stands on the surface at (top, 0, 0), x outward
        for (w, l) in [(4.0, 1.0), (4.0, 1.6), (20.0, 1.0), (100.0, 1.0), (4.0, 0.4)] { run(&format!("{n}: {w} x {w} um across, {l} um tall, half in"), b, sd, [l * u, w * u, w * u], t(top - 0.5 * l * u, -0.5 * w * u, -0.5 * w * u)); }
        // a large block whose flat side dips in
        for d in [0.2, 0.5, 0.9, 1.5] { run(&format!("{n}: 1 mm block dipping {d} um"), b, sd, [1e-3, 1e-3, 1e-3], t(top - d * u, -5e-4, -5e-4)); }
        // a small box leaning half a radian
        for l in [1.6, 6.0] { run(&format!("{n}: 1 x 1 x {l} um leaning, in the middle"), b, sd, [l * u, u, u], t(top, 0.0, 0.0).then_after(&Rigid::rotation(UnitVector3::Y, 0.5)).then_after(&t(-0.5 * l * u, -0.5 * u, -0.5 * u))); }
    }
}
