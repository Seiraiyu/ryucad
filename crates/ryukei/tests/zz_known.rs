#![allow(warnings)]
//! The direction test on known answers.
#[path = "turns/mod.rs"] mod turns;
use ryukei::geom::*;
use std::sync::Arc;
/// A closed curve of 60 spans round the unit circle in z = 0, whose control
/// points step back by `kink` of a step at the 30th; begun at point `from`.
fn ring(kink: f64, from: usize) -> NurbsCurve {
    let n = 60; let step = core::f64::consts::TAU / n as f64;
    let at = |i: usize| { let i = i % n; let a = step * (i as f64 + if i == 30 { 1.0 + kink } else { 0.0 } - if i == 31 { 1.0 + kink } else { 0.0 }); Point3::new(a.cos(), a.sin(), 0.0) };
    let knots: Vec<f64> = (0..=n).map(|i| i as f64).collect();
    NurbsCurve::new(KnotVector::periodic(3, &knots, &vec![1; n + 1]).unwrap(), (0..n).map(|i| at(i + from)).collect(), None).unwrap()
}
/// The truth without surfaces: does the angle round the circle go both ways?
fn truth(c: &NurbsCurve, lo: f64, hi: f64) -> bool {
    let (mut up, mut down, mut last) = (false, false, None::<f64>);
    for m in 0..=200_000 { let p = c.point(lo + (hi - lo) * m as f64 / 200_000.0); let a = p.y.atan2(p.x);
        if let Some(l) = last { let mut d: f64 = a - l; if d > 3.0 { d -= core::f64::consts::TAU } if d < -3.0 { d += core::f64::consts::TAU } if d > 1e-12 { up = true } if d < -1e-12 { down = true } } last = Some(a); }
    up && down
}
#[test] fn known() {
    let x = Vector3::new(1.0, 0.0, 0.0); let z = Vector3::new(0.0, 0.0, 1.0);
    let f = Frame::new(Point3::ORIGIN, z, x).unwrap();
    let s = [Surface::Plane(Plane::new(f)), Surface::Cylinder(Cylinder::new(f, 1.0).unwrap())];
    let mut bad = 0;
    for kink in [-1.0, 0.0, 0.3] { for from in [0, 29, 30, 31, 45] { for rev in [false, true] {
        let c = ring(kink, from); let c = if rev { c.reversed() } else { c }; let [a, b] = c.domain(); let per = b - a;
        // where the angle goes back, over the whole curve
        let mut out = vec![];
        for (name, lo, hi) in [("whole", a, b), ("first half", a, a + per / 2.0), ("second half", a + per / 2.0, b), ("over the seam", b - 6.0, b + 6.0), ("over the seam, long", b - 25.0, b + 25.0), ("a fifth", a + 10.0, a + 22.0), ("just past half", a + 24.0, a + 36.0)] {
            let (t, g) = (truth(&c, lo, hi), turns::back_over(&c, &s, lo, hi)); if t != g.0 { bad += 1 }
            out.push(format!("{name}: {}{}", if t { "back" } else { "clean" }, if t == g.0 { "" } else { " WRONG" })); }
        println!("KN kink {kink} from {from} reversed {rev} | {}", out.join(", "));
    } } }
    println!("KN wrong {bad}"); assert_eq!(bad, 0);
}
/// The real fault: the half-millimetre hole, on the kernel that makes it.
#[test] fn real() {
    use ryukei::{boolean::*, name::OpKey, primitive};
    let big = 0.09006326212744839; let down = Rigid::translation(Vector3::new(0.0, 0.0, -big * 1.5));
    let cone = primitive::cone(OpKey(1), big * 3.0, big * 2.25, &down).unwrap().0; let len = 0.032112133161889767;
    let rod = primitive::cylinder(OpKey(5), 0.0005352022193648295, len, &Rigid::translation(Vector3::new(0.0, 0.0, -len / 2.0))).unwrap().0;
    let place = Rigid::from_frame(&Frame::new(Point3::new(big, 0.0, 0.0), Vector3::new(0.6825887919798312, 0.34569932193116754, -0.6438668494959542), Vector3::new(0.7056926141121208, -0.5407641652604627, 0.4577904017754811)).unwrap());
    let b = boolean(OpKey(100), BooleanOp::Subtract, &cone, &[Tool { key: ToolKey(1), body: &rod, place }]).unwrap().0;
    println!("RL body {:?}", turns::measured(&b));
    for e in b.edges() { let ed = b.edge(e).unwrap(); let Some(Curve::Nurbs(c)) = b.curve(ed.curve) else { continue };
        let s: Vec<Surface> = b.edge_fins(e).map(|f| b.surface(b.face(b.loop_(b.fin(f).unwrap().loop_).unwrap().face).unwrap().surface).unwrap().clone()).collect();
        let [a, z] = ed.interval; let n = 64; let g = |c: &NurbsCurve, a: f64, z: f64| (0..n).map(|k| if turns::back_over(c, &s, a + (z - a) * k as f64 / n as f64, a + (z - a) * (k + 1) as f64 / n as f64).0 { 'x' } else { '.' }).collect::<String>();
        let [d0, d1] = c.domain(); let r = c.reversed(); let [q0, q1] = r.domain();
        let back: String = g(&r, q0 + (d1 - z), q0 + (d1 - a)).chars().rev().collect(); let fw = g(c, a, z);
        println!("RL {e:?} interval {:?} domain {:?} period {:?}\nRL   {fw}\nRL   {back} reversed, same {}", ed.interval, c.domain(), c.period(), fw == back); }
}
