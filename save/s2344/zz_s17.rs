use proptest::prelude::*;
use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
use ryukei::check::{check, check_intersections};
use ryukei::geom::{Frame, Point3, Rigid, UnitVector3, Vector3};
use ryukei::math;
use ryukei::measure::{MassOptions, mass};
use ryukei::name::OpKey;
use ryukei::primitive;
use ryukei::topo::Body;
use ryukei::intersect::{Inclusion, point_in_body};
#[test]
fn zz_s17() {
    let cone = primitive::cone(OpKey(1), 0.1, 0.5, &Rigid::IDENTITY).unwrap().0;
    let (w, d, l) = (0.014361430637559276, 0.0020479731007766815, 0.08999999999999998);
    let o = Vector3::new(0.06563856936244074, -0.0007167905852718385, 0.009999979679029918);
    let b = primitive::block(OpKey(2), w, d, l, &Rigid::translation(o)).unwrap().0;
    let run = |op| boolean(OpKey(100), op, &cone, &[Tool { key: ToolKey(1), body: &b, place: Rigid::IDENTITY }]).unwrap().0;
    let (u, i) = (run(BooleanOp::Unite), run(BooleanOp::Intersect));
    let h = |p: Point3| (p.z - 0.5 * (1.0 - p.x.hypot(p.y) / 0.1)) / 26f64.sqrt();
    let inb = |p: Point3| p.x > o.x && p.x < o.x + w && p.y > o.y && p.y < o.y + d && p.z > o.z && p.z < o.z + l;
    for v in u.vertices() { let v = u.vertex(v).unwrap(); println!("UV {:?} tol {:.2e} cone {:.2e}", v.point, v.tolerance.get(), h(v.point)); }
    for v in b.vertices() {
        let p0 = b.vertex(v).unwrap().point; let away = h(p0).max(-p0.z);
        let mut dirs = Vec::new();
        for e in b.edges() { let e = b.edge(e).unwrap(); let o = if e.start == v { e.end } else if e.end == v { e.start } else { continue }; dirs.push(b.vertex(o).unwrap().point - p0); }
        let s = dirs.iter().map(|d| d.length() / 4.0).fold(away.abs() / 4.0, f64::min);
        if away > 1.05e-5 && away < 1.15e-5 && p0.z > 0.09999 {
            let p = p0 + dirs.iter().fold(Vector3::new(0.0, 0.0, 0.0), |a, d| a + *d * (s / d.length()));
            println!("BAND p {:.17e} {:.17e} {:.17e}", p.x, p.y, p.z);
            for (n, ax) in [("x", Vector3::new(1.0, 0.0, 0.0)), ("y", Vector3::new(0.0, 1.0, 0.0)), ("z", Vector3::new(0.0, 0.0, 1.0))] {
                for e in [1e-15, 1e-13, 1e-12, 1e-11, 1e-10, 1e-9, 3e-9, 1e-8, 3e-8, 1e-7] { for sg in [-1.0, 1.0] {
                    println!("BAND {n} {:+.0e} {:?}", sg * e, point_in_body(&u, p + ax * (sg * e)));
                } }
            }
        }
        for f in [0.25, 0.5, 0.9, 1.0, 1.1, 1.5, 2.0] {
            let mut p = p0; for d in &dirs { p = p + *d * (s * f / d.length()); }
            println!("CORNER {p0:?} away {away:.2e} f {f} s {:.2e} out {:.2e} unite {:?} intersect {:?}", s * f, h(p), point_in_body(&u, p), point_in_body(&i, p));
        }
    }
    // Points across the block and about it, by the unite and the intersect, against the formula.
    let (mut n, mut bad_u, mut bad_i) = (0, 0, 0);
    let mut q = 1u64;
    let mut r = || { q = q.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); (q >> 11) as f64 / (1u64 << 53) as f64 };
    for k in 0..6000 {
        let c = [r(), r(), r()].map(|t| if k % 2 == 0 { t * 1.2 - 0.1 } else { let e = t.powi(4); if r() < 0.5 { e } else { 1.0 - e } });
        let p = Point3::new(o.x + c[0] * w, o.y + c[1] * d, o.z + c[2] * l);
        let near = h(p).abs() < 5e-8 || [c[0] * w, w - c[0] * w, c[1] * d, d - c[1] * d, c[2] * l, l - c[2] * l].iter().any(|x| x.abs() < 5e-8);
        if near { continue; }
        n += 1;
        let (c, b) = (h(p) < 0.0 && p.z > 0.0, inb(p));
        let ask = |body: &Body| matches!(point_in_body(body, p), Ok(Inclusion::Inside));
        if ask(&u) != (c || b) { bad_u += 1; if bad_u < 12 { println!("BADU {p:?} cone {c} {:.2e} block {b} says {:?}", h(p), point_in_body(&u, p)); } }
        if ask(&i) != (c && b) { bad_i += 1; if bad_i < 5 { println!("BADI {p:?} cone {c} block {b} says {:?}", point_in_body(&i, p)); } }
    }
    println!("S17 points {n} bad unite {bad_u} bad intersect {bad_i}");
    for ch in [1e-3, 1e-4, 1e-5] { println!("S17 mass {ch:e} {:?}", mass(&u, 1.0, &MassOptions { chord: Some(ch), ..MassOptions::default() }).map(|m| m.volume.value())); }
}
