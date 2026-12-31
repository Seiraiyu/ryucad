use super::*;
use crate::geom::Vector3;
#[test]
fn zz_fifty() {
    let mm = 1e-3;
    for y in [-0.001, -0.01, -0.03, -0.05, -0.07, -0.1, -0.2, -0.5] {
        let cone = crate::primitive::cone(OpKey(1), 100.0 * mm, 30.0 * mm, &Rigid::IDENTITY).unwrap().0;
        let b = crate::primitive::block(OpKey(2), 20.0 * mm, 50.0 * mm, 29.0 * mm, &Rigid::translation(Vector3::new(60.0 * mm, y * mm, 6.0 * mm))).unwrap().0;
        let tools = [Tool { key: ToolKey(1), body: &cone, place: Rigid::IDENTITY }];
        let m = &Meter::free();
        let ops = place::operands(&b, &tools).unwrap();
        let mut table = table::build_capped(&ops, table::Scope::Operands, None, None, None, m).unwrap();
        let pieces = crate::split::split_all(&ops, &table, m).unwrap();
        let sides = classify::classify(&ops, &table, &pieces, m).map(|_| ());
        let suspect = std::mem::take(&mut table.suspect);
        let classes = classify::classify(&ops, &table, &pieces, m).unwrap();
        let kept = select::select(BooleanOp::Subtract, &pieces, &classes);
        let kept = build::enclosing_something(&ops, &table, kept);
        let built = build::build(&ops, &table, &kept, OpKey(100), m).unwrap();
        let r = merged(OpKey(100), &ops, &table, &kept, built, m);
        println!("=== y {y} mm, sides_differ {sides:?} suspect {suspect:?}");
        let (body, sources) = match r { Ok(x) => x, Err(e) => { println!("  merged {e:?}"); continue } };
        table.suspect = suspect;
        let edges = edges_from(&sources, |g| table.watched(g, m));
        println!("  check {:?} ci {:?} fault {:?} outline {:?}", crate::check::check(&body), crate::check::check_intersections(&body), crate::check::first_fault_beside(&body, &edges, m), crate::check::first_outline_fault(&body, &edges, m));
        for ch in [1e-3, 1e-4, 1e-5, 1e-6] {
            let p = crate::mesh::MeshParams::new(ch, 0.5);
            print!("  mesh {ch:e} {:?}", crate::mesh::tessellate_in(&body, &p, m).map(|x| x.faults.len()));
        }
        println!();
        if let Some((f, _)) = crate::check::first_fault_beside(&body, &edges, m) {
            for l in body.face_loops(f) { for fin in body.loop_fins(l) { let e = &body.edges[body.fins[fin].edge]; let (s, t) = (&body.vertices[e.start], &body.vertices[e.end]); println!("   {:?} {:?} tol {:.1e} {:?} t{:.1e} -> {:?} t{:.1e}", body.fins[fin].edge, format!("{:?}", body.curves[e.curve]).chars().take(12).collect::<String>(), e.tolerance.get(), s.point, s.tolerance.get(), t.point, t.tolerance.get()); } }
        }
    }
}
