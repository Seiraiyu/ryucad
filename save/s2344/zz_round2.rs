use super::*;
use crate::geom::Vector3;
#[test]
fn zz_round() {
    let mm = 1e-3;
    for (r, h, s, o) in [
        (10.0, 10.0, [1.0, 3.0, 2.0], [1.0, -1.5, 6.0]),
        (10.0, 10.0, [1.0, 3.0, 2.0], [2.0, -1.5, 6.0]),
        (10.0, 10.0, [2.0, 2.0, 4.0], [0.0, -1.0, 4.0]),
        (10.0, 100.0, [3.0, 1.0, 28.0], [3.0, -0.35, 42.0 - 50e-6]),
        (10.0, 100.0, [3.0, 1.0, 28.0], [3.0, -0.35, 42.0 - 25e-6]),
        (10.0, 50.0, [2.8, 0.8, 4.0], [8.0, -0.16, 6.0 - 30e-6]),
    ] {
        let cone = crate::primitive::cone(OpKey(1), r * mm, h * mm, &Rigid::IDENTITY).unwrap().0;
        let b = crate::primitive::block(OpKey(2), s[0] * mm, s[1] * mm, s[2] * mm, &Rigid::translation(Vector3::new(o[0] * mm, o[1] * mm, o[2] * mm))).unwrap().0;
        let tools = [Tool { key: ToolKey(1), body: &b, place: Rigid::IDENTITY }];
        let m = &Meter::free();
        let (body, _) = boolean_look_in(OpKey(100), BooleanOp::Unite, &cone, &tools, None, &[], m).unwrap();
        let all: Vec<EdgeId> = body.edges().collect();
        println!("=== {r} {h} {s:?} {o:?} check {:?} ci {} outline {:?}", crate::check::check(&body), crate::check::check_intersections(&body).len(), crate::check::first_outline_fault(&body, &all, m));
        println!();
        if let Some((f, _)) = crate::check::first_outline_fault(&body, &all, m) {
            for l in body.face_loops(f) { println!("  loop"); for fin in body.loop_fins(l) { let e = &body.edges[body.fins[fin].edge]; let (s, t) = (&body.vertices[e.start], &body.vertices[e.end]); println!("   {:?} {} tol {:.1e} v{:?} {:?} t{:.1e} -> v{:?} {:?} t{:.1e}", body.fins[fin].edge, format!("{:?}", body.curves[e.curve]).chars().take(8).collect::<String>(), e.tolerance.get(), e.start, s.point, s.tolerance.get(), e.end, t.point, t.tolerance.get()); } }
        }
    }
}
